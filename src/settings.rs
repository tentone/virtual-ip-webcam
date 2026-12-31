use std::{fs, io, net::Ipv4Addr, num::NonZeroU16, path::Path};

pub const SIZES: [&str; 6] = [
    "640x480",
    "854x480",
    "1280x720",
    "1920x1080",
    "2560x1440",
    "3840x2160",
];
const DEFAULTS: &str = "192.168.0.20\n8080\n/video\n1280x720\n30\n0\noff\n/dev/video10";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub host: Ipv4Addr,
    pub port: NonZeroU16,
    pub path: String,
    pub size: usize,
    pub fps: u8,
    pub rotation: usize,
    pub mirror: bool,
    pub device: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self::parse(&DEFAULTS.lines().collect::<Vec<_>>()).unwrap()
    }
}

impl Settings {
    // Keep the existing eight-line settings format for saved cameras.
    pub fn parse(fields: &[&str]) -> Result<Self, &'static str> {
        let &[host, port, path, size, fps, rotation, mirror, device] = fields else {
            return Err("Missing camera settings.");
        };
        let host = host
            .parse()
            .map_err(|_| "Enter an IPv4 address such as 192.168.0.20.")?;
        let port = port
            .parse()
            .map_err(|_| "Port must be between 1 and 65535.")?;
        if !path.starts_with('/')
            || !path.bytes().all(|c| c.is_ascii_graphic())
            || path.contains('#')
        {
            return Err("Start the stream path with / and encode spaces as %20.");
        }
        let size = SIZES
            .iter()
            .position(|&s| s == size)
            .ok_or("Unknown resolution.")?;
        let fps = fps
            .parse::<u8>()
            .ok()
            .filter(|n| (1..=60).contains(n))
            .ok_or("Frame rate must be between 1 and 60.")?;
        let rotation = ["0", "90", "180", "270"]
            .iter()
            .position(|&s| s == rotation)
            .ok_or("Invalid rotation.")?;
        let mirror = match mirror {
            "on" => true,
            "off" => false,
            _ => return Err("Invalid mirror setting."),
        };
        if !device
            .strip_prefix("/dev/video")
            .is_some_and(|id| id.parse::<u8>().is_ok() && id.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("Use a device name such as /dev/video10.");
        }
        Ok(Self {
            host,
            port,
            path: path.into(),
            size,
            fps,
            rotation,
            mirror,
            device: device.into(),
        })
    }

    pub fn load(file: &Path) -> Self {
        let saved = fs::read_to_string(file).unwrap_or_default();
        Self::parse(&saved.lines().collect::<Vec<_>>()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.host,
            self.port,
            self.path,
            SIZES[self.size],
            self.fps,
            self.rotation * 90,
            if self.mirror { "on" } else { "off" },
            self.device
        );
        let tmp = file.with_extension("tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, file)
    }

    pub fn url(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_fields() {
        for (i, bad) in [
            "256.1.1.2",
            "65536",
            "/stream ! sink",
            "0x0",
            "0",
            "91",
            "yes",
            "/dev/null",
        ]
        .into_iter()
        .enumerate()
        {
            let mut fields: Vec<_> = DEFAULTS.lines().collect();
            fields[i] = bad;
            assert!(Settings::parse(&fields).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_existing_settings_and_recovers_from_invalid_files() {
        let dir = std::env::temp_dir().join(adw::glib::uuid_string_random().as_str());
        let file = dir.join("settings");
        let defaults = Settings::load(&file);
        assert_eq!(defaults.url(), "http://192.168.0.20:8080/video");
        let saved = "10.0.0.1\n80\n/stream?cam=1\n640x480\n15\n90\non\n/dev/video4";
        let settings = Settings::parse(&saved.lines().collect::<Vec<_>>()).unwrap();
        settings.save(&file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);
        assert_eq!(Settings::load(&file), settings);
        fs::write(&file, "broken").unwrap();
        assert_eq!(Settings::load(&file), defaults);
        fs::remove_dir_all(dir).unwrap();
    }
}
