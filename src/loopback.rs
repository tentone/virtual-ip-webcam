use std::{path::Path, process::Command, thread, time::Duration};

const MODPROBE: &str = "/usr/sbin/modprobe";

fn load(
    number: u8,
    mut run: impl FnMut(&mut Command) -> std::io::Result<std::process::Output>,
) -> Result<(), String> {
    let args = [
        "v4l2loopback",
        &format!("video_nr={number}"),
        "card_label=IP-Webcam",
        "exclusive_caps=1",
    ];
    let result = run(Command::new(MODPROBE).args(args).env("LC_ALL", "C"))
        .map_err(|e| format!("Cannot run modprobe. Install kmod. {e}"))?;
    if result.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&result.stderr);
    if error.contains("not found") {
        return Err(
            "The v4l2loopback module is missing. Install v4l2loopback-dkms for your kernel.".into(),
        );
    }
    if !error.contains("Operation not permitted") && !error.contains("Permission denied") {
        return Err(format!("Cannot load v4l2loopback. {}", error.trim()));
    }

    // Only the fixed module operation runs with elevated privileges.
    let result = run(Command::new("/usr/bin/pkexec")
        .args(["--disable-internal-agent", MODPROBE])
        .args(args))
    .map_err(|e| format!("Cannot request desktop authorization. Install pkexec. {e}"))?;
    match result.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("Authorization cancelled. Webcam not started.".into()),
        Some(127) => {
            Err("Authorization denied or unavailable. Check your desktop’s polkit agent.".into())
        }
        _ => Err(format!(
            "Cannot load v4l2loopback. {}",
            String::from_utf8_lossy(&result.stderr).trim()
        )),
    }
}

fn ready(device: &Path, sys: &Path) -> bool {
    device.exists() && sys.join("format").exists() && sys.join("max_openers").exists()
}

pub fn ensure(device: &str) -> Result<(), String> {
    let number = device
        .strip_prefix("/dev/video")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| device == format!("/dev/video{n}"))
        .ok_or("Choose a device such as /dev/video10.")?;
    let sys = Path::new("/sys/devices/virtual/video4linux").join(format!("video{number}"));
    prepare(
        Path::new(device),
        &sys,
        Path::new("/sys/module/v4l2loopback").exists(),
        || load(number, Command::output),
    )
}

fn prepare(
    device: &Path,
    sys: &Path,
    loaded: bool,
    load: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if ready(device, sys) {
        return Ok(());
    }
    if device.exists() {
        return Err(format!(
            "{} is already in use by another device. Choose a loopback device.",
            device.display()
        ));
    }
    if loaded {
        return Err(format!(
            "v4l2loopback is already loaded. Select an existing loopback device instead of {}.",
            device.display()
        ));
    }
    load()?;
    // udev may publish the device node after modprobe exits.
    for _ in 0..40 {
        if ready(device, sys) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(format!(
        "v4l2loopback loaded but {} did not appear. Check the device number.",
        device.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::process::ExitStatusExt,
        process::{ExitStatus, Output},
    };

    fn output(code: i32, error: &str) -> Output {
        Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: vec![],
            stderr: error.as_bytes().to_vec(),
        }
    }

    #[test]
    fn only_permission_failures_prompt() {
        for (code, error) in [
            (0, ""),
            (1, "Module v4l2loopback not found"),
            (1, "Invalid argument"),
        ] {
            let result = load(10, |cmd| {
                assert_eq!(cmd.get_program(), MODPROBE);
                Ok(output(code, error))
            });
            assert_eq!(result.is_ok(), code == 0);
        }
    }

    #[test]
    fn requests_only_modprobe_and_handles_dialog_result() {
        for (code, message) in [(0, ""), (126, "cancelled"), (127, "denied")] {
            let mut calls = 0;
            let result = load(17, |cmd| {
                calls += 1;
                if calls == 1 {
                    assert_eq!(cmd.get_program(), MODPROBE);
                    return Ok(output(1, "Operation not permitted"));
                }
                assert_eq!(cmd.get_program(), "/usr/bin/pkexec");
                assert!(cmd.get_args().eq([
                    "--disable-internal-agent",
                    MODPROBE,
                    "v4l2loopback",
                    "video_nr=17",
                    "card_label=IP-Webcam",
                    "exclusive_caps=1"
                ]));
                Ok(output(code, ""))
            });
            assert_eq!(calls, 2);
            if code == 0 {
                result.unwrap()
            } else {
                assert!(result.unwrap_err().contains(message));
            }
        }
    }

    #[test]
    fn checks_device_before_and_after_loading() {
        let root = std::env::temp_dir().join(adw::glib::uuid_string_random().as_str());
        fs::create_dir(&root).unwrap();
        let device = root.join("video10");
        let never = || panic!("unexpected load");
        assert!(prepare(&device, &root, true, never).is_err());
        prepare(&device, &root, false, || {
            for file in ["video10", "format", "max_openers"] {
                fs::write(root.join(file), "").unwrap();
            }
            Ok(())
        })
        .unwrap();
        prepare(&device, &root, true, never).unwrap();
        fs::remove_file(root.join("format")).unwrap();
        assert!(prepare(&device, &root, false, never).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
