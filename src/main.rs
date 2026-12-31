mod demand;
mod desktop;
mod loopback;
mod settings;
mod stream;
use settings::{SIZES, Settings};

use adw::{
    glib,
    gtk::{self, gdk},
    prelude::*,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use stream::Stream;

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
    fn load(config: &Path) -> Self {
        let saved = Settings::load(config);
        let form = Self {
            panel: gtk::Box::new(gtk::Orientation::Vertical, 20),
            host: entry("IP address", &saved.host.to_string()),
            port: entry("Port", &saved.port.to_string()),
            path: entry("MJPEG stream path", &saved.path),
            size: combo("Resolution", &SIZES, saved.size),
            rate: adw::SpinRow::with_range(1., 60., 1.),
            rotation: combo(
                "Rotate clockwise",
                &["0°", "90°", "180°", "270°"],
                saved.rotation,
            ),
            mirror: adw::SwitchRow::builder()
                .title("Mirror horizontally")
                .active(saved.mirror)
                .build(),
            device: entry("Loopback device", &saved.device),
        };
        form.rate.set_title("Frames per second");
        form.rate.set_value(saved.fps.into());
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
        form
    }

    fn settings(&self) -> Result<Settings, &'static str> {
        Settings::parse(&[
            self.host.text().trim(),
            self.port.text().trim(),
            self.path.text().trim(),
            SIZES[self.size.selected() as usize],
            &self.rate.value().round().to_string(),
            &(self.rotation.selected() * 90).to_string(),
            if self.mirror.is_active() { "on" } else { "off" },
            self.device.text().trim(),
        ])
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
        self.form
            .settings()?
            .save(&self.config)
            .map_err(|e| e.to_string())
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
        self.active(false);
        self.status.set_text(message);
    }

    fn start(self: &Rc<Self>, share: bool) -> Result<(), String> {
        let settings = self.form.settings()?;
        if !share {
            return self.play(settings, false);
        }
        self.prepare_webcam(settings, loopback::ensure);
        Ok(())
    }

    fn prepare_webcam(self: &Rc<Self>, settings: Settings, ensure: fn(&str) -> Result<(), String>) {
        self.active(true);
        self.stop.set_sensitive(false);
        self.status
            .set_text("Preparing webcam… Allow the driver to load if prompted.");
        let weak = Rc::downgrade(self);
        let device = settings.device.clone();
        glib::spawn_future_local(async move {
            let result = gtk::gio::spawn_blocking(move || ensure(&device))
                .await
                .unwrap_or_else(|_| Err("Webcam setup failed.".into()));
            if let Some(camera) = weak.upgrade()
                && let Err(error) = result.and_then(|_| camera.play(settings, true))
            {
                camera.stop(&error);
            }
        });
    }

    fn play(self: &Rc<Self>, settings: Settings, share: bool) -> Result<(), String> {
        self.stream.replace(Some(Stream::open(&settings, share)?));
        self.active(true);
        let standby = if share { "ready" } else { "idle" };
        self.screen.set_visible_child_name(standby);
        self.status.set_text(if share {
            "Preparing camera…"
        } else {
            "Connecting…"
        });
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(camera) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let result = {
                let mut stream = camera.stream.borrow_mut();
                let stream = stream.as_mut().unwrap();
                let frame = stream.frame(camera.screen.is_mapped());
                if camera.status.text().as_str() != stream.status {
                    camera.status.set_text(&stream.status);
                }
                frame
            };
            match result {
                Ok(Some(frame)) => {
                    if camera.screen.visible_child_name().as_deref() != Some("video") {
                        camera.screen.set_visible_child_name("video");
                    }
                    if camera.picture.is_mapped() {
                        camera
                            .picture
                            .set_paintable(Some(&gdk::Texture::for_pixbuf(&frame)));
                    }
                }
                Ok(None) => {
                    if camera.screen.visible_child_name().as_deref() == Some("video") {
                        camera.screen.set_visible_child_name(standby);
                        camera.picture.set_paintable(None::<&gdk::Paintable>);
                    }
                }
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

fn window(app: &adw::Application, config: PathBuf) -> (adw::ApplicationWindow, Rc<Camera>, bool) {
    let form = Form::load(&config);
    let layout = adw::ToolbarView::new();
    let toast = adw::ToastOverlay::new();
    toast.set_child(Some(&layout));
    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("Virtual IP Webcam")
        .default_width(960)
        .default_height(725)
        .content(&toast)
        .build();
    let header = adw::HeaderBar::new();
    let save = gtk::Button::with_label("Save settings");
    header.pack_start(&save);
    let hide = gtk::Button::from_icon_name("window-minimize-symbolic");
    hide.set_tooltip_text(Some("Minimize to tray"));
    hide.set_visible(false);
    header.pack_end(&hide);
    layout.add_top_bar(&header);

    let body = gtk::Box::builder()
        .spacing(24)
        .margin_start(24)
        .margin_end(24)
        .margin_top(16)
        .margin_bottom(24)
        .build();
    layout.set_content(Some(&body));
    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 16);
    sidebar.append(&form.panel);
    let startup = adw::PreferencesGroup::new();
    startup.add(&desktop::login_switch(&toast));
    sidebar.append(&startup);
    body.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .child(&sidebar)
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
            .icon_name("camera-web-symbolic")
            .title("Webcam ready")
            .description("Select IP-Webcam in a video app to start the stream.")
            .build(),
        Some("ready"),
    );
    screen.add_named(
        &adw::StatusPage::builder()
            .icon_name("camera-video-symbolic")
            .title("Camera idle")
            .description("Preview the stream before sharing it.")
            .build(),
        Some("idle"),
    );
    screen.set_visible_child_name("idle");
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
    gtk::prelude::GtkWindowExt::set_focus(&win, Some(&camera.preview));
    for (button, share) in [(&camera.preview, false), (&camera.start, true)] {
        buttons.append(button);
        let weak = Rc::downgrade(&camera);
        button.connect_clicked(move |_| {
            if let Some(camera) = weak.upgrade()
                && let Err(error) = camera.start(share)
            {
                camera.status.set_text(&error);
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
    let tray =
        app.application_id().as_deref() == Some(desktop::ID) && desktop::attach(app, &win, &camera);
    if tray {
        header.set_decoration_layout(Some(":maximize,close"));
        hide.set_visible(true);
        let window = win.downgrade();
        hide.connect_clicked(move |_| {
            if let Some(win) = window.upgrade() {
                win.hide();
            }
        });
    }
    let owner = camera.clone();
    win.connect_close_request(move |win| {
        if tray {
            win.hide();
            return glib::Propagation::Stop;
        }
        owner.stop("Stopped");
        glib::Propagation::Proceed
    });
    (win, camera, tray)
}

fn main() -> glib::ExitCode {
    gst::init().expect("GStreamer initialization failed");
    let app = adw::Application::builder()
        .application_id(desktop::ID)
        .build();
    let background = std::env::args_os().any(|arg| arg == "--background");
    app.connect_activate(move |app| {
        if let Some(win) = app.windows().first() {
            win.present();
            return;
        }
        let (win, camera, tray) = window(
            app,
            glib::user_config_dir().join("virtual-ip-webcam/settings"),
        );
        if !background || !tray {
            win.present();
        }
        if background {
            camera.start.emit_clicked();
        }
    });
    app.run_with_args(
        &std::env::args()
            .filter(|arg| arg != "--background")
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread, time::Instant};

    fn settings() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("virtual-ip-webcam-{}", glib::uuid_string_random()));
        fs::create_dir(&dir).unwrap();
        dir.join("settings")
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
        let (win, camera, _) = window(&app, config.clone());
        win.present();
        camera.prepare_webcam(camera.form.settings().unwrap(), |_| Err("Cancelled".into()));
        assert!(!camera.preview.is_sensitive());
        let start = Instant::now();
        while !camera.preview.is_sensitive() {
            assert!(start.elapsed() < Duration::from_secs(3));
            glib::MainContext::default().iteration(false);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(camera.status.text(), "Cancelled");
        assert!(camera.start.is_sensitive() && camera.stream.borrow().is_none());
        for (rotation, index, width, height) in [(0, 2, 1280, 720), (1, 0, 640, 480)] {
            camera.form.rotation.set_selected(rotation);
            camera.form.mirror.set_active(rotation == 1);
            camera.form.size.set_selected(index);
            camera.save().unwrap();
            assert_eq!(Settings::load(&config), camera.form.settings().unwrap());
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
