//! Observe camera consumers without opening a capture stream ourselves.
use pipewire as pw;
use std::{
    cell::Cell, fs::{File, OpenOptions}, io, os::{fd::AsRawFd, unix::fs::OpenOptionsExt}, rc::Rc,
};

// Linux videodev2.h and v4l2loopback's V4L2_EVENT_PRI_CLIENT_USAGE.
// The first word of the event payload is the active capture count.
const USAGE: u32 = 0x0800_0000 + 0x08e0_0001;
#[repr(C)]
#[derive(Default)]
struct Event {
    kind: u32,
    data: [u64; 8],
    pending: u32,
    sequence: u32,
    timestamp: [libc::c_long; 2],
    id: u32,
    reserved: [u32; 8],
}

pub struct Capture {
    file: File,
    active: bool,
}

impl Capture {
    pub fn subscribe(device: &str) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(device)?;
        // type, id, V4L2_EVENT_SUB_FL_SEND_INITIAL, reserved[5].
        let subscription = [USAGE, 0, 1, 0, 0, 0, 0, 0];
        // SAFETY: the ioctl reads exactly the eight u32s above, synchronously.
        let result = unsafe { libc::ioctl(file.as_raw_fd(), libc::_IOW::<[u32;8]>(86,90), subscription.as_ptr()) };
        if result < 0 {return Err(io::Error::last_os_error());}
        Ok(Self {file,active:false})
    }

    pub fn active(&mut self) -> Result<bool, String> {
        loop {
            let mut event = Event::default();
            // SAFETY: Event matches the Linux ABI and remains writable throughout the call.
            let result = unsafe { libc::ioctl(self.file.as_raw_fd(), libc::_IOR::<Event>(86,89), &mut event) };
            if result < 0 {
                let err = io::Error::last_os_error();
                match err.kind() {
                    io::ErrorKind::WouldBlock => return Ok(self.active),
                    io::ErrorKind::Interrupted => continue,
                    _ => return Err(format!("Cannot read webcam events. {err}")),
                }
            }
            if event.kind == USAGE {
                self.active = event.data[0] != 0;
            }
        }
    }
}

pub struct PipeWire {
    // Drop listeners before their proxies and the loop.
    _listener: pw::registry::Listener,
    _registry: pw::registry::RegistryRc,
    main: pw::main_loop::MainLoopRc,
    active: Rc<Cell<bool>>,
}

impl PipeWire {
    pub fn new() -> Result<Self,pw::Error> {
        pw::init();
        let main = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&main, None)?;
        let core = context.connect_rc(None)?;
        let registry = core.get_registry_rc()?;
        let weak = registry.downgrade();
        let active = Rc::new(Cell::new(false));
        let state = active.clone();
        let mut watched = None;
        let listener = registry.add_listener_local().global(move |obj| {
            if obj.type_ != pw::types::ObjectType::Node ||
                obj.props.as_ref().and_then(|props| props.get("node.name")) != Some("virtual-ip-webcam") {
                return;
            }
            let Some(registry) = weak.upgrade() else { return };
            let Ok(node) = registry.bind::<pw::node::Node,_>(obj) else {return};
            let state = state.clone();
            let listener = node.add_listener_local().info(move |info| {
                state.set(matches!(info.state(),pw::node::NodeState::Running));
            }).register();
            watched.replace((listener,node));
        }).register();
        Ok(Self {_listener:listener, _registry:registry, main, active})
    }

    pub fn active(&self) -> bool {
        // Dispatch pending graph changes from the GTK timer, without blocking it.
        for _ in 0..8 {
            if self.main.loop_().iterate(pw::loop_::Timeout::None) <= 0 {break;}
        }
        self.active.get()
    }
}
