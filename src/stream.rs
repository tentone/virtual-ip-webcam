use adw::gtk::gdk_pixbuf::Pixbuf;
use gst::prelude::*;
use std::time::{Duration, Instant};

pub struct Stream {
    pipeline: gst::Pipeline,
    bus: gst::Bus,
    sink: gst::Element,
    started: Instant,
}

impl Stream {
    pub fn open(url: &str, plan: &str) -> Result<Self, String> {
        let pipeline = gst::parse::launch(plan)
            .map_err(|e| e.to_string())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "Expected a pipeline")?;
        pipeline
            .by_name("source")
            .ok_or("Missing source")?
            .set_property("location", url);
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
