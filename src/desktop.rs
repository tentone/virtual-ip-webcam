use adw::{glib, gtk::gio, prelude::*};
use ksni::{blocking::TrayMethods, menu::StandardItem};
use std::{fs, io, path::Path};

pub const ID: &str = "io.github.tentone.VirtualIPWebcam";

fn startup_path() -> std::path::PathBuf {
    glib::user_config_dir()
        .join("autostart")
        .join(format!("{ID}.desktop"))
}

fn login_entry(exe: &Path) -> String {
    let path = exe
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
        .replace('%', "%%");
    let file = glib::KeyFile::new();
    for (key, value) in [
        ("Type", "Application"),
        ("Name", "Virtual IP Webcam"),
        ("Exec", &format!("\"{path}\" --background")),
    ] {
        file.set_string("Desktop Entry", key, value);
    }
    file.to_data().to_string()
}

fn startup(enable: bool) -> io::Result<()> {
    let path = startup_path();
    if enable {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, login_entry(&std::env::current_exe()?))
    } else {
        match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

pub fn login_switch(overlay: &adw::ToastOverlay) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title("Start webcam at login")
        .subtitle("Keep the webcam ready until an app uses it")
        .active(startup_path().exists())
        .build();
    let toast = overlay.downgrade();
    row.connect_active_notify(move |row| {
        if row.is_active() == startup_path().exists() {
            return;
        }
        if let Err(error) = startup(row.is_active()) {
            row.set_active(startup_path().exists());
            if let Some(toast) = toast.upgrade() {
                toast.add_toast(adw::Toast::new(&format!(
                    "Cannot change startup settings. {error}"
                )));
            }
        }
    });
    row
}

#[derive(Default)]
struct Tray {
    status: String,
    running: bool,
    busy: bool,
}

// Tray callbacks run on a D-Bus worker. GTK actions belong to the main loop.
fn dispatch(name: &'static str) {
    glib::idle_add_once(move || {
        if let Some(app) = gio::Application::default() {
            app.activate_action(name, None);
        }
    });
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        ID.into()
    }
    fn title(&self) -> String {
        "Virtual IP Webcam".into()
    }
    fn icon_name(&self) -> String {
        if self.running {
            "camera-video-symbolic"
        } else {
            "camera-web-symbolic"
        }
        .into()
    }
    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        dispatch("show");
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        dispatch("show");
        true
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            StandardItem {
                label: self.status.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Show Virtual IP Webcam".into(),
                activate: Box::new(|_, _| dispatch("show")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.running { "Stop" } else { "Start webcam" }.into(),
                enabled: !self.busy,
                activate: Box::new(|tray: &mut Self, _| {
                    dispatch(if tray.running { "stop" } else { "start" })
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_, _| dispatch("quit")),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn attach(
    app: &adw::Application,
    win: &adw::ApplicationWindow,
    camera: &std::rc::Rc<super::Camera>,
) -> bool {
    let tray = Tray {
        status: camera.status.text().into(),
        ..Default::default()
    };
    let handle = match tray.spawn() {
        Ok(handle) => handle,
        Err(e) => {
            eprintln!("Tray unavailable: {e}");
            return false;
        }
    };
    for name in ["show", "start", "stop", "quit"] {
        let action = gio::SimpleAction::new(name, None);
        let window = win.downgrade();
        let weak = std::rc::Rc::downgrade(camera);
        action.connect_activate(move |_, _| {
            let (Some(win), Some(camera)) = (window.upgrade(), weak.upgrade()) else {
                return;
            };
            match name {
                "show" => win.present(),
                "start" if camera.start.is_sensitive() => camera.start.emit_clicked(),
                "stop" if camera.stop.is_sensitive() => camera.stop.emit_clicked(),
                "quit" => {
                    camera.stop("Stopped");
                    win.application().unwrap().quit();
                }
                _ => {}
            }
        });
        app.add_action(&action);
    }
    let weak = std::rc::Rc::downgrade(camera);
    let window = win.downgrade();
    camera.status.connect_label_notify(move |label| {
        if let Some(camera) = weak.upgrade() {
            let running = camera.stop.is_sensitive();
            let busy = !running && !camera.start.is_sensitive();
            handle.update(|tray| {
                tray.status = label.text().into();
                tray.running = running;
                tray.busy = busy;
            });
            if !running
                && !busy
                && label.text() != "Stopped"
                && let Some(win) = window.upgrade()
            {
                win.present();
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray as _;

    #[test]
    fn login_command_quotes_the_executable() {
        let path = Path::new("/home/test/My Apps/virtual-ip-webcam");
        let entry = login_entry(path);
        assert!(entry.contains("Exec=\"/home/test/My Apps/virtual-ip-webcam\" --background\n"));
        assert!(entry.contains("Type=Application\n"));
    }

    #[test]
    fn tray_action_tracks_webcam_state() {
        let mut tray = Tray::default();
        for (running, busy, label) in [
            (false, false, "Start webcam"),
            (false, true, "Start webcam"),
            (true, false, "Stop"),
        ] {
            tray.running = running;
            tray.busy = busy;
            let menu = tray.menu();
            let ksni::MenuItem::Standard(item) = &menu[2] else {
                panic!("Missing webcam action")
            };
            assert_eq!(item.label, label);
            assert_eq!(item.enabled, !busy);
        }
    }
}
