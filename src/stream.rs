use crate::{
    demand,
    settings::{SIZES, Settings},
};
use adw::gtk::gdk_pixbuf::Pixbuf;
use gst::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use std::time::{Duration, Instant};

struct Pipeline(gst::Pipeline);

impl Pipeline {
    fn new(plan: &str) -> Result<Self, String> {
        gst::parse::launch(plan)
            .map_err(|e| e.to_string())?
            .downcast::<gst::Pipeline>()
            .map(Self)
            .map_err(|_| "Expected a pipeline".into())
    }

    fn start(&self) -> Result<(), String> {
        self.0
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        let bus = self.0.bus().unwrap();
        while let Some(message) = bus.pop() {
            match message.view() {
                gst::MessageView::Error(err) => return Err(err.error().to_string()),
                gst::MessageView::Eos(..) => return Err("Camera disconnected".into()),
                _ => {}
            }
        }
        Ok(())
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

fn caps(settings: &Settings) -> String {
    let (width, height) = SIZES[settings.size].split_once('x').unwrap();
    format!(
        "video/x-raw,format=YUY2,width={width},height={height},pixel-aspect-ratio=1/1,framerate={}/1",
        settings.fps
    )
}

// Keep the virtual devices registered while the entire HTTP pipeline is down.
struct Outputs {
    pipeline: Pipeline,
    src: AppSrc,
    blank: gst::Buffer,
    v4l2: demand::Capture,
    pw: Option<demand::PipeWire>,
}

fn output_plan(settings: &Settings, pipewire: bool) -> String {
    let branch = if pipewire {
        "tee name=split split. ! queue leaky=downstream max-size-buffers=2 ! videoconvert ! video/x-raw,format=I420 ! \
         pipewiresink name=pw mode=provide sync=false async=false \
         stream-properties=\"props,media.class=Video/Source,media.type=Video,media.category=Capture,media.role=Camera,node.name=virtual-ip-webcam,node.description=IP-Webcam\" split. ! queue !"
    } else {
        ""
    };
    format!(
        "appsrc name=frames is-live=true do-timestamp=true format=time max-buffers=2 max-bytes=0 leaky-type=downstream caps=\"{}\" ! {branch} v4l2sink name=webcam sync=false",
        caps(settings)
    )
}

impl Outputs {
    fn new(settings: &Settings) -> Result<Self, String> {
        let pw = if adw::glib::user_runtime_dir().join("pipewire-0").exists()
            && gst::ElementFactory::find("pipewiresink").is_some()
        {
            demand::PipeWire::new()
                .map_err(|e| eprintln!("PipeWire unavailable: {e}"))
                .ok()
        } else {
            None
        };
        let pipeline = Pipeline::new(&output_plan(settings, pw.is_some()))?;
        if let Some(sink) = pipeline.0.by_name("pw")
            && sink.find_property("use-bufferpool").is_some()
        {
            sink.set_property("use-bufferpool", false);
        }
        pipeline
            .0
            .by_name("webcam")
            .unwrap()
            .set_property("device", &settings.device);
        let src = pipeline
            .0
            .by_name("frames")
            .unwrap()
            .downcast::<AppSrc>()
            .unwrap();
        pipeline.start()?;
        let v4l2 = demand::Capture::subscribe(&settings.device).map_err(|e| {
            format!(
                "Cannot monitor capture on {}. Check v4l2loopback support. {e}",
                settings.device
            )
        })?;
        let (width, height) = SIZES[settings.size].split_once('x').unwrap();
        let pixels = width.parse::<usize>().unwrap() * height.parse::<usize>().unwrap();
        let blank = gst::Buffer::from_mut_slice([16u8, 128].repeat(pixels));
        let outputs = Self {
            pipeline,
            src,
            blank,
            v4l2,
            pw,
        };
        outputs.clear()?;
        Ok(outputs)
    }

    fn clear(&self) -> Result<(), String> {
        // Prime the device with black, and never leave the last private frame on it.
        self.src
            .push_buffer(self.blank.clone())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn in_use(&mut self) -> Result<bool, String> {
        self.pipeline.check()?;
        let pw = self.pw.as_ref().is_some_and(|pw| pw.active());
        Ok(self
            .v4l2
            .active()
            .map_err(|e| format!("Cannot monitor webcam use. {e}"))?
            || pw)
    }
}

fn hardware_decoder() -> Option<&'static str> {
    // Allow an app-local plugin installation on systems without the optional
    // GStreamer hardware plugins. Prefer the system copy when installed.
    let local = adw::glib::user_data_dir().join("virtual-ip-webcam/plugins");
    if local.is_dir() && gst::ElementFactory::find("nvjpegdec").is_none() {
        gst::Registry::get().scan_path(&local);
    }
    [
        "nvjpegdec",
        "vajpegdec",
        "vaapijpegdec",
        "v4l2jpegdec",
        "qsvjpegdec",
    ]
    .into_iter()
    .find(|name| gst::ElementFactory::find(name).is_some())
}

fn input_plan(settings: &Settings, decoder: &str, share: bool) -> String {
    let rotation = ["identity", "90r", "180", "90l"][settings.rotation];
    let mirror = if settings.mirror { "horiz" } else { "identity" };
    let parser = if decoder != "jpegdec" && gst::ElementFactory::find("jpegparse").is_some() {
        "jpegparse !"
    } else {
        ""
    };
    let output = if share {
        "tee name=t t. ! queue ! appsink name=send sync=false async=false t. ! queue leaky=downstream max-size-buffers=1 ! valve name=display !"
    } else {
        ""
    };
    format!(
        "souphttpsrc name=source is-live=true do-timestamp=true timeout=5 retries=0 ! \
        multipartdemux ! {parser} {decoder} ! video/x-raw ! videoflip video-direction={rotation} ! \
        videoflip video-direction={mirror} ! videorate ! videoscale add-borders=true ! videoconvert ! {} ! \
        {output} videoconvert ! gdkpixbufsink name=preview post-messages=false sync=false async=false",
        caps(settings)
    )
}

struct Input {
    pipeline: Pipeline,
    preview: gst::Element,
    display: Option<gst::Element>,
    started: Instant,
    decoder: &'static str,
}

impl Input {
    fn new(
        settings: &Settings,
        decoder: &'static str,
        outputs: Option<&Outputs>,
    ) -> Result<Self, String> {
        let pipeline = Pipeline::new(&input_plan(settings, decoder, outputs.is_some()))?;
        pipeline
            .0
            .by_name("source")
            .unwrap()
            .set_property("location", settings.url());
        if let Some(outputs) = outputs {
            let src = outputs.src.clone();
            let sink = pipeline
                .0
                .by_name("send")
                .unwrap()
                .downcast::<AppSink>()
                .unwrap();
            sink.set_callbacks(
                AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        let mut frame = sample.buffer().ok_or(gst::FlowError::Error)?.copy();
                        // Each new HTTP session starts at zero. Timestamp on the persistent output clock.
                        let data = frame.make_mut();
                        data.set_pts(None);
                        data.set_dts(None);
                        src.push_buffer(frame)
                    })
                    .build(),
            );
        }
        let preview = pipeline.0.by_name("preview").unwrap();
        let display = pipeline.0.by_name("display");
        pipeline.start()?;
        Ok(Self {
            pipeline,
            preview,
            display,
            started: Instant::now(),
            decoder,
        })
    }

    fn frame(&self, visible: bool) -> Result<Option<Pixbuf>, String> {
        self.pipeline.check()?;
        let frame = self.preview.property::<Option<Pixbuf>>("last-pixbuf");
        if frame.is_none() && self.started.elapsed() > Duration::from_secs(8) {
            return Err("No video frames received. Check the MJPEG stream path.".into());
        }
        if let Some(display) = &self.display {
            let drop = !visible && frame.is_some();
            if display.property::<bool>("drop") != drop {
                display.set_property("drop", drop);
            }
        }
        Ok(frame)
    }
}

pub struct Stream {
    input: Option<Input>,
    outputs: Option<Outputs>,
    settings: Settings,
    decoder: Option<&'static str>,
    pub status: String,
}

impl Stream {
    pub fn open(settings: &Settings, share: bool) -> Result<Self, String> {
        let outputs = if share {
            Some(Outputs::new(settings)?)
        } else {
            None
        };
        Ok(Self {
            input: None,
            outputs,
            settings: settings.clone(),
            decoder: None,
            status: String::new(),
        })
    }

    pub fn frame(&mut self, visible: bool) -> Result<Option<Pixbuf>, String> {
        let wanted = match &mut self.outputs {
            Some(outputs) => outputs.in_use()?,
            None => visible,
        };
        if !wanted {
            let stopped = self.input.take().is_some();
            if stopped && let Some(outputs) = &self.outputs {
                outputs.clear()?;
            }
            if !stopped && !self.status.is_empty() {
                return Ok(None);
            }
            if self.outputs.is_some() {
                self.status = format!(
                    "Ready on {} · Waiting for a camera app",
                    self.settings.device
                );
            } else {
                self.status = "Preview paused".into();
            }
            return Ok(None);
        }
        let decoder = *self
            .decoder
            .get_or_insert_with(|| hardware_decoder().unwrap_or("jpegdec"));
        let result = self.read(visible, decoder);
        if let Err(error) = &result
            && decoder != "jpegdec"
        {
            eprintln!("{decoder} failed: {error}. Retrying with software decoding.");
            self.input.take();
            self.decoder = Some("jpegdec");
            return self.read(visible, "jpegdec");
        }
        result
    }

    fn read(&mut self, visible: bool, decoder: &'static str) -> Result<Option<Pixbuf>, String> {
        if self.input.is_none() {
            self.status = "Connecting…".into();
            self.input = Some(Input::new(&self.settings, decoder, self.outputs.as_ref())?);
        }
        let input = self.input.as_ref().unwrap();
        let frame = input.frame(visible)?;
        if frame.is_some() && self.status == "Connecting…" {
            let mode = if self.outputs.is_some() {
                format!("Sharing on {}", self.settings.device)
            } else {
                "Preview only".into()
            };
            let kind = if input.decoder == "jpegdec" {
                "Software"
            } else {
                "Hardware"
            };
            self.status = format!("{mode} · {kind} ({})", input.decoder);
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn hidden_preview_never_opens_the_camera() {
        gst::init().unwrap();
        let mut stream = Stream::open(&Settings::default(), false).unwrap();
        assert!(stream.frame(false).unwrap().is_none());
        assert!(stream.input.is_none() && stream.decoder.is_none());
    }

    #[test]
    #[ignore = "requires the example camera"]
    fn preview_falls_back_and_releases_decoder_when_hidden() {
        gst::init().unwrap();
        let mut stream = Stream::open(&Settings::default(), false).unwrap();
        stream.decoder = Some("deliberately_missing_decoder");
        let start = Instant::now();
        while stream.frame(true).unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(stream.decoder, Some("jpegdec"));
        stream.frame(false).unwrap();
        assert!(stream.input.is_none());
    }

    #[test]
    fn pipelines() {
        gst::init().unwrap();
        let settings = Settings::parse(&[
            "10.0.0.1",
            "80",
            "/stream?cam=1",
            "640x480",
            "15",
            "90",
            "on",
            "/dev/video4",
        ])
        .unwrap();
        for share in [false, true] {
            let plan = input_plan(&settings, "jpegdec", share);
            for token in [
                "width=640",
                "height=480",
                "framerate=15/1",
                "direction=90r",
                "direction=horiz",
            ] {
                assert!(plan.contains(token));
            }
            assert!(!plan.contains(&settings.path));
            let graph = Pipeline::new(&plan).unwrap();
            assert!(graph.0.by_name("preview").is_some());
            assert_eq!(graph.0.by_name("send").is_some(), share);
        }
        for pw in [false, true] {
            if pw && gst::ElementFactory::find("pipewiresink").is_none() {
                continue;
            }
            let plan = output_plan(&settings, pw);
            let graph = Pipeline::new(&plan).unwrap();
            assert!(graph.0.by_name("webcam").is_some());
            assert_eq!(graph.0.by_name("pw").is_some(), pw);
            assert!(!plan.contains("souphttpsrc"));
        }
    }

    fn pump(stream: &mut Stream, millis: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(millis) {
            let _ = stream.frame(false).unwrap();
            thread::sleep(Duration::from_millis(25));
        }
        eprintln!("{}", stream.status);
    }

    fn reader(plan: &str) -> Pipeline {
        let pipe = Pipeline::new(&format!("{plan} ! fakesink name=test sync=false")).unwrap();
        pipe.start().unwrap();
        pipe
    }

    fn verify_frames(pipe: &Pipeline) {
        pipe.check().unwrap();
        let stats = pipe
            .0
            .by_name("test")
            .unwrap()
            .property::<gst::Structure>("stats");
        assert!(stats.get::<u64>("rendered").unwrap() > 5, "{stats}");
    }

    #[test]
    #[ignore = "requires exclusive access to /dev/video10 and the example camera"]
    fn live_demand() {
        gst::init().unwrap();
        let settings = Settings::default();
        let mut stream = Stream::open(&settings, true).unwrap();
        pump(&mut stream, 800);
        assert!(stream.input.is_none());
        let v4l = reader("v4l2src device=/dev/video10");
        pump(&mut stream, 2000);
        verify_frames(&v4l);
        drop(v4l);
        pump(&mut stream, 1000);
        assert!(stream.input.is_none());
        if stream.outputs.as_ref().unwrap().pw.is_some() {
            let pw = reader(
                "pipewiresrc target-object=virtual-ip-webcam stream-properties=\"props,media.type=Video,media.class=Stream/Input/Video,media.category=Capture\"",
            );
            pump(&mut stream, 1600);
            verify_frames(&pw);
            let v4l = reader("v4l2src device=/dev/video10");
            pump(&mut stream, 600);
            drop(pw);
            pump(&mut stream, 700);
            assert!(stream.input.is_some());
            verify_frames(&v4l);
            drop(v4l);
            pump(&mut stream, 1000);
            assert!(stream.input.is_none());
        }
    }
}
