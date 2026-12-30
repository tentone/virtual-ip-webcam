mod stream;

use adw::{
    glib,
    gtk::{self, gdk},
    prelude::*,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};
use stream::Stream;

fn controller(config: &Path, action: &str, fields: &[String]) -> Result<Vec<String>, String> {
    #[cfg(test)]
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("build/camera");
    #[cfg(not(test))]
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("camera");
    let reply = Command::new(path)
        .arg(action)
        .arg(config)
        .args(fields)
        .output()
        .map_err(|e| format!("Cannot run Rattle controller: {e}"))?;
    if !reply.status.success() {
        return Err(String::from_utf8_lossy(&reply.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&reply.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

fn entry(title: &str, value: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(title).text(value).build()
}

fn combo(title: &str, values: &[&str], selected: usize) -> adw::ComboRow {
    adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(values))
        .selected(selected as u32)
        .build()
}

struct Form {
    panel: gtk::Box,
    host: adw::EntryRow,
    port: adw::EntryRow,
    path: adw::EntryRow,
    size: adw::ComboRow,
    rate: adw::SpinRow,
    rotation: adw::ComboRow,
    mirror: adw::SwitchRow,
    device: adw::EntryRow,
}

impl Form {
    fn load(config: &Path) -> Result<Self, String> {
        let settings = controller(config, "load", &[])?;
        let [sizes, host, port, path, size, fps, rotation, mirror, device] = settings.as_slice()
        else {
            return Err("Invalid settings response".into());
        };
        let choices: Vec<_> = sizes.split_whitespace().collect();
        let index = choices
            .iter()
            .position(|v| v == size)
            .ok_or("Unknown resolution")?;
        let form = Self {
            panel: gtk::Box::new(gtk::Orientation::Vertical, 20),
            host: entry("IP address", host),
            port: entry("Port", port),
            path: entry("MJPEG stream path", path),
            size: combo("Resolution", &choices, index),
            rate: adw::SpinRow::with_range(1., 60., 1.),
            rotation: combo(
                "Rotate clockwise",
                &["0°", "90°", "180°", "270°"],
                rotation.parse::<usize>().map_err(|_| "Invalid rotation")? / 90,
            ),
            mirror: adw::SwitchRow::builder()
                .title("Mirror horizontally")
                .active(mirror == "on")
                .build(),
            device: entry("Loopback device", device),
        };
        form.rate.set_title("Frames per second");
        form.rate
            .set_value(fps.parse().map_err(|_| "Invalid frame rate")?);
        form.panel.set_width_request(330);
        let source = adw::PreferencesGroup::builder()
            .title("HTTP camera")
            .build();
        source.add(&form.host);
        source.add(&form.port);
        source.add(&form.path);
        form.panel.append(&source);
        let output = adw::PreferencesGroup::builder()
            .title("Webcam output")
            .build();
        output.add(&form.device);
        output.add(&form.size);
        output.add(&form.rate);
        output.add(&form.rotation);
        output.add(&form.mirror);
        form.panel.append(&output);
        Ok(form)
    }

    fn fields(&self) -> Vec<String> {
        let size = self
            .size
            .selected_item()
            .and_downcast::<gtk::StringObject>()
            .unwrap();
        vec![
            self.host.text().trim().into(),
            self.port.text().trim().into(),
            self.path.text().trim().into(),
            size.string().into(),
            self.rate.value().round().to_string(),
            (self.rotation.selected() * 90).to_string(),
            if self.mirror.is_active() { "on" } else { "off" }.into(),
            self.device.text().trim().into(),
        ]
    }
}

struct Camera {
    config: PathBuf,
    form: Form,
    screen: gtk::Stack,
    picture: gtk::Picture,
    status: gtk::Label,
    preview: gtk::Button,
    start: gtk::Button,
    stop: gtk::Button,
    stream: RefCell<Option<Stream>>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Camera {
    fn save(&self) -> Result<(), String> {
        fs::create_dir_all(self.config.parent().unwrap()).map_err(|e| e.to_string())?;
        controller(&self.config, "save", &self.form.fields())?;
        Ok(())
    }

    fn active(&self, active: bool) {
        self.form.panel.set_sensitive(!active);
        self.preview.set_sensitive(!active);
        self.start.set_sensitive(!active);
        self.stop.set_sensitive(active);
    }

    fn stop(&self, message: &str) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        self.stream.take();
        self.picture.set_paintable(None::<&gdk::Paintable>);
        self.screen.set_visible_child_name("idle");
        self.status.set_text(message);
        self.active(false);
    }

    fn play(self: &Rc<Self>, action: &str) -> Result<(), String> {
        let fields = self.form.fields();
        let plan = controller(&self.config, action, &fields)?;
        let [url, description] = plan.as_slice() else {
            return Err("Invalid pipeline response".into());
        };
        self.stream.replace(Some(Stream::open(url, description)?));
        self.active(true);
        self.status.set_text("Connecting…");
        let label = if action == "preview" {
            "Preview only".into()
        } else {
            format!("Sharing on {}", fields[7])
        };
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(camera) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let result = camera.stream.borrow().as_ref().unwrap().frame();
            match result {
                Ok(Some(frame)) => {
                    if camera.screen.visible_child_name().as_deref() != Some("video") {
                        camera.screen.set_visible_child_name("video");
                        camera.status.set_text(&label);
                    }
                    camera
                        .picture
                        .set_paintable(Some(&gdk::Texture::for_pixbuf(&frame)));
                }
                Ok(None) => {}
                Err(error) => {
                    camera.timer.take();
                    camera.stop(&error);
                    return glib::ControlFlow::Break;
                }
            }
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(timer));
        Ok(())
    }
}

fn window(
    app: &adw::Application,
    config: PathBuf,
) -> Result<(adw::ApplicationWindow, Rc<Camera>), String> {
    let form = Form::load(&config)?;
    let layout = adw::ToolbarView::new();
    let toast = adw::ToastOverlay::new();
    toast.set_child(Some(&layout));
    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Virtual IP Webcam")
        .default_width(960)
        .default_height(610)
        .content(&toast)
        .build();
    let header = adw::HeaderBar::new();
    let save = gtk::Button::with_label("Save settings");
    header.pack_start(&save);
    layout.add_top_bar(&header);

    let body = gtk::Box::builder()
        .spacing(24)
        .margin_start(24)
        .margin_end(24)
        .margin_top(16)
        .margin_bottom(24)
        .build();
    layout.set_content(Some(&body));
    body.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .child(&form.panel)
            .build(),
    );
    let monitor = gtk::Box::new(gtk::Orientation::Vertical, 16);
    monitor.set_hexpand(true);
    body.append(&monitor);
    let screen = gtk::Stack::builder()
        .vexpand(true)
        .width_request(320)
        .height_request(200)
        .build();
    screen.add_css_class("card");
    screen.add_named(
        &adw::StatusPage::builder()
            .icon_name("camera-video-symbolic")
            .title("Camera idle")
            .description("Preview the stream before sharing it.")
            .build(),
        Some("idle"),
    );
    let picture = gtk::Picture::new();
    screen.add_named(&picture, Some("video"));
    monitor.append(&screen);
    let status = gtk::Label::builder()
        .label("Ready to connect")
        .wrap(true)
        .selectable(true)
        .xalign(0.)
        .max_width_chars(48)
        .build();
    monitor.append(&status);
    let buttons = gtk::Box::builder().spacing(10).homogeneous(true).build();
    monitor.append(&buttons);
    let camera = Rc::new(Camera {
        config,
        form,
        screen,
        picture,
        status,
        preview: gtk::Button::with_label("Preview"),
        start: gtk::Button::with_label("Start webcam"),
        stop: gtk::Button::with_label("Stop"),
        stream: RefCell::new(None),
        timer: RefCell::new(None),
    });
    camera.start.add_css_class("suggested-action");
    camera.stop.add_css_class("destructive-action");
    camera.active(false);
    for (button, action) in [(&camera.preview, "preview"), (&camera.start, "start")] {
        buttons.append(button);
        let weak = Rc::downgrade(&camera);
        button.connect_clicked(move |_| {
            if let Some(camera) = weak.upgrade() {
                if let Err(error) = camera.play(action) {
                    camera.status.set_text(&error);
                }
            }
        });
    }
    buttons.append(&camera.stop);
    let weak = Rc::downgrade(&camera);
    camera.stop.connect_clicked(move |_| {
        if let Some(camera) = weak.upgrade() {
            camera.stop("Stopped");
        }
    });
    let overlay = toast.downgrade();
    let weak = Rc::downgrade(&camera);
    save.connect_clicked(move |_| {
        if let (Some(camera), Some(overlay)) = (weak.upgrade(), overlay.upgrade()) {
            let msg = camera
                .save()
                .err()
                .unwrap_or_else(|| "Settings saved".into());
            overlay.add_toast(adw::Toast::new(&msg));
        }
    });
    let owner = camera.clone();
    win.connect_close_request(move |_| {
        owner.stop("Stopped");
        glib::Propagation::Proceed
    });
    Ok((win, camera))
}

fn main() -> glib::ExitCode {
    gst::init().expect("GStreamer initialization failed");
    let app = adw::Application::builder()
        .application_id("io.github.tentone.VirtualIPWebcam")
        .build();
    app.connect_activate(|app| {
        if let Some(win) = app.active_window() {
            win.present();
            return;
        }
        match window(
            app,
            glib::user_config_dir().join("virtual-ip-webcam/settings"),
        ) {
            Ok((win, _)) => win.present(),
            Err(err) => eprintln!("{err}"),
        }
    });
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Instant};

    fn settings() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("virtual-ip-webcam-{}", glib::uuid_string_random()));
        fs::create_dir(&dir).unwrap();
        dir.join("settings")
    }

    #[test]
    fn settings_and_plan() {
        let config = settings();
        let defaults = controller(&config, "load", &[]).unwrap();
        assert_eq!(defaults[1], "192.168.0.20");
        let fields = [
            "10.0.0.1",
            "80",
            "/stream?cam=1",
            "640x480",
            "15",
            "90",
            "on",
            "/dev/video4",
        ]
        .map(String::from);
        controller(&config, "save", &fields).unwrap();
        assert_eq!(&controller(&config, "load", &[]).unwrap()[1..], fields);
        let plan = controller(&config, "preview", &fields).unwrap();
        assert_eq!(plan[0], "http://10.0.0.1:80/stream?cam=1");
        for token in [
            "width=640",
            "height=480",
            "framerate=15/1",
            "direction=90r",
            "direction=horiz",
        ] {
            assert!(plan[1].contains(token));
        }
        assert!(!plan[1].contains("v4l2sink"));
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
        .iter()
        .enumerate()
        {
            let mut invalid = fields.clone();
            invalid[i] = bad.to_string();
            assert!(controller(&config, "save", &invalid).is_err());
        }
        assert_eq!(&controller(&config, "load", &[]).unwrap()[1..], fields);
        fs::write(&config, "invalid").unwrap();
        assert_eq!(controller(&config, "load", &[]).unwrap(), defaults);
        if !Path::new("/sys/devices/virtual/video4linux/video10/max_openers").exists() {
            assert!(controller(&config, "start", &defaults[1..]).is_err());
        }
        fs::remove_dir_all(config.parent().unwrap()).unwrap();
    }

    #[test]
    #[ignore = "requires a display and HTTP camera"]
    fn live_preview() {
        gst::init().unwrap();
        adw::init().unwrap();
        let app = adw::Application::builder()
            .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gtk::gio::Cancellable>).unwrap();
        let config = settings();
        let (win, camera) = window(&app, config.clone()).unwrap();
        for (rotation, index, width, height) in [(0, 2, 1280, 720), (1, 0, 640, 480)] {
            camera.form.rotation.set_selected(rotation);
            camera.form.mirror.set_active(rotation == 1);
            camera.form.size.set_selected(index);
            camera.save().unwrap();
            assert_eq!(Form::load(&config).unwrap().fields(), camera.form.fields());
            camera.preview.emit_clicked();
            let start = Instant::now();
            while camera.picture.paintable().is_none() {
                assert!(
                    camera.stream.borrow().is_some() && start.elapsed() < Duration::from_secs(12),
                    "{}",
                    camera.status.text()
                );
                glib::MainContext::default().iteration(false);
                thread::sleep(Duration::from_millis(5));
            }
            let image = camera.picture.paintable().unwrap();
            assert_eq!(
                (image.intrinsic_width(), image.intrinsic_height()),
                (width, height)
            );
            camera.stop.emit_clicked();
            assert!(camera.stream.borrow().is_none() && camera.picture.paintable().is_none());
        }
        win.close();
        fs::remove_dir_all(config.parent().unwrap()).unwrap();
    }
}
