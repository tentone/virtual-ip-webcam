use crate::settings::{SIZES, Settings};
use adw::gtk::gdk_pixbuf::Pixbuf;
use gst::prelude::*;
use std::path::Path;
use std::time::{Duration, Instant};

fn pipeline(settings: &Settings, share: bool) -> String {
    let (width, height) = SIZES[settings.size].split_once('x').unwrap();
    let rotation = ["identity", "90r", "180", "90l"][settings.rotation];
    let mirror = if settings.mirror { "horiz" } else { "identity" };
    let fps = settings.fps;
    let output = if share {
        "tee name=split split. ! queue ! v4l2sink name=webcam sync=false split. !"
    } else {
        ""
    };
    format!(
        "souphttpsrc name=source is-live=true do-timestamp=true timeout=5 retries=0 ! \
        multipartdemux ! jpegdec ! videoflip video-direction={rotation} ! \
        videoflip video-direction={mirror} ! videorate ! videoscale add-borders=true ! \
        videoconvert ! video/x-raw,format=YUY2,width={width},height={height},pixel-aspect-ratio=1/1,framerate={fps}/1 ! \
        {output} queue leaky=downstream max-size-buffers=2 ! videoconvert ! \
        gdkpixbufsink name=preview post-messages=false sync=false"
    )
}

fn check_loopback(device: &str) -> Result<(), String> {
    let name = device.strip_prefix("/dev/").ok_or("Invalid device")?;
    let root = Path::new("/sys/devices/virtual/video4linux").join(name);
    if !root.join("format").exists() || !root.join("max_openers").exists() {
        return Err(format!(
            "{device} is not a loopback device. Load v4l2loopback or choose another device."
        ));
    }
    Ok(())
}

pub struct Stream {
    pipeline: gst::Pipeline,
    bus: gst::Bus,
    sink: gst::Element,
    started: Instant,
}

impl Stream {
    pub fn open(settings: &Settings, share: bool) -> Result<Self, String> {
        if share {
            check_loopback(&settings.device)?;
        }
        let pipeline = gst::parse::launch(&pipeline(settings, share))
            .map_err(|e| e.to_string())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "Expected a pipeline")?;
        pipeline
            .by_name("source")
            .ok_or("Missing source")?
            .set_property("location", settings.url());
        if share {
            pipeline
                .by_name("webcam")
                .ok_or("Missing webcam sink")?
                .set_property("device", &settings.device);
        }
        let stream = Self {
            bus: pipeline.bus().ok_or("Missing bus")?,
            sink: pipeline.by_name("preview").ok_or("Missing preview")?,
            pipeline,
            started: Instant::now(),
        };
        stream
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(stream)
    }

    pub fn frame(&self) -> Result<Option<Pixbuf>, String> {
        while let Some(message) = self.bus.pop() {
            match message.view() {
                gst::MessageView::Error(err) => return Err(err.error().to_string()),
                gst::MessageView::Eos(..) => return Err("Camera disconnected".into()),
                _ => {}
            }
        }
        let frame = self.sink.property::<Option<Pixbuf>>("last-pixbuf");
        if frame.is_none() && self.started.elapsed() >= Duration::from_secs(10) {
            return Err("No video frames received. Check the MJPEG stream path.".into());
        }
        Ok(frame)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_webcam_pipelines() {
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
            let plan = pipeline(&settings, share);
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
            let graph = gst::parse::launch(&plan)
                .unwrap()
                .downcast::<gst::Pipeline>()
                .unwrap();
            assert!(graph.by_name("preview").is_some());
            assert_eq!(graph.by_name("webcam").is_some(), share);
        }
        assert!(check_loopback("/dev/null").is_err());
    }
}
