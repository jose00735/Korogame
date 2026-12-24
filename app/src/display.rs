//! The small display server that emulators draw to. It knows one kind of client:
//! a program started by Korogame, on a private connection, with one surface.
use crate::Event;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::{io, thread};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self as params, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::{self as dmabuf, ZwpLinuxDmabufV1},
};
use wayland_server::backend::ClientData;
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_region::{self, WlRegion},
    wl_surface::{self, WlSurface},
};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource, WEnum};
use winit::event_loop::EventLoopProxy;

pub struct Plane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}
/// One picture in graphics memory, shared by the emulator.
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
}
/// Formats the graphics driver can show: (fourcc, modifier).
pub type Formats = Vec<(u32, u64)>;

#[derive(Default)]
pub struct Shared {
    /// The newest finished picture, until the window takes it.
    pub newest: Option<WlBuffer>,
    pub callbacks: Vec<WlCallback>,
}

pub struct Server {
    pub shared: Arc<Mutex<Shared>>,
    handle: DisplayHandle,
}

impl Server {
    /// Starts serving `client` on its own thread, until it disconnects.
    pub fn start(client: UnixStream, formats: Formats, proxy: EventLoopProxy<Event>) -> io::Result<Server> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut display = Display::<Serve>::new().map_err(io::Error::other)?;
        let mut handle = display.handle();
        handle.create_global::<Serve, WlCompositor, _>(4, ());
        handle.create_global::<Serve, ZwpLinuxDmabufV1, _>(3, ());
        let gone = Arc::new(Gone::default());
        handle.insert_client(client, gone.clone())?;
        let mut state = Serve { shared: shared.clone(), formats, proxy, attached: None, callbacks: vec![] };
        thread::spawn(move || {
            while !gone.0.load(std::sync::atomic::Ordering::Relaxed) {
                let mut p = libc::pollfd { fd: display.as_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
                // SAFETY: one valid pollfd that outlives the call.
                unsafe { libc::poll(&mut p, 1, 500) };
                if display.dispatch_clients(&mut state).is_err() || display.flush_clients().is_err() {
                    break;
                }
            }
        });
        Ok(Server { shared, handle })
    }

    /// Tells the emulator that a picture was shown and it may draw the next one.
    pub fn shown(&self, time: u32) {
        for c in self.shared.lock().unwrap().callbacks.drain(..) {
            c.done(time);
        }
        let _ = self.handle.clone().flush_clients();
    }
}

#[derive(Default)]
struct Gone(std::sync::atomic::AtomicBool);
impl ClientData for Gone {
    fn disconnected(&self, _: wayland_server::backend::ClientId, _: wayland_server::backend::DisconnectReason) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

struct Serve {
    shared: Arc<Mutex<Shared>>,
    formats: Formats,
    proxy: EventLoopProxy<Event>,
    /// Outer None: nothing attached since the last commit.
    attached: Option<Option<WlBuffer>>,
    callbacks: Vec<WlCallback>,
}

impl GlobalDispatch<WlCompositor, ()> for Serve {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, r: New<WlCompositor>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(r, ());
    }
}
impl GlobalDispatch<ZwpLinuxDmabufV1, ()> for Serve {
    fn bind(s: &mut Self, _: &DisplayHandle, _: &Client, r: New<ZwpLinuxDmabufV1>, _: &(), init: &mut DataInit<'_, Self>) {
        let d = init.init(r, ());
        for &(format, modifier) in &s.formats {
            d.format(format);
            if d.version() >= 3 {
                d.modifier(format, (modifier >> 32) as u32, modifier as u32);
            }
        }
    }
}
impl Dispatch<WlCompositor, ()> for Serve {
    fn request(_: &mut Self, _: &Client, _: &WlCompositor, r: wl_compositor::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        match r {
            wl_compositor::Request::CreateSurface { id } => drop(init.init(id, ())),
            wl_compositor::Request::CreateRegion { id } => drop(init.init(id, ())),
            _ => {}
        }
    }
}
impl Dispatch<WlRegion, ()> for Serve {
    fn request(_: &mut Self, _: &Client, _: &WlRegion, _: wl_region::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}
impl Dispatch<WlCallback, ()> for Serve {
    fn request(_: &mut Self, _: &Client, _: &WlCallback, _: wl_callback::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}
impl Dispatch<WlBuffer, Picture> for Serve {
    fn request(_: &mut Self, _: &Client, _: &WlBuffer, _: wl_buffer::Request, _: &Picture, _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
}
impl Dispatch<WlSurface, ()> for Serve {
    fn request(s: &mut Self, _: &Client, _: &WlSurface, r: wl_surface::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        match r {
            wl_surface::Request::Attach { buffer, .. } => s.attached = Some(buffer),
            wl_surface::Request::Frame { callback } => s.callbacks.push(init.init(callback, ())),
            wl_surface::Request::Commit => {
                let mut shared = s.shared.lock().unwrap();
                shared.callbacks.append(&mut s.callbacks);
                if let Some(new) = s.attached.take() {
                    // A picture that was never shown goes straight back.
                    if let Some(old) = std::mem::replace(&mut shared.newest, new) {
                        old.release();
                    }
                }
                drop(shared);
                let _ = s.proxy.send_event(Event::Picture);
            }
            _ => {}
        }
    }
}
impl Dispatch<ZwpLinuxDmabufV1, ()> for Serve {
    fn request(_: &mut Self, _: &Client, _: &ZwpLinuxDmabufV1, r: dmabuf::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
        if let dmabuf::Request::CreateParams { params_id } = r {
            init.init(params_id, Mutex::default());
        }
    }
}
type Pending = Mutex<(Vec<Plane>, u64)>;
impl Dispatch<ZwpLinuxBufferParamsV1, Pending> for Serve {
    fn request(
        _: &mut Self, client: &Client, p: &ZwpLinuxBufferParamsV1, r: params::Request, pending: &Pending, handle: &DisplayHandle, init: &mut DataInit<'_, Self>,
    ) {
        let picture = |width, height, format| {
            let (planes, modifier) = std::mem::take(&mut *pending.lock().unwrap());
            Picture { width, height, fourcc: format, modifier, planes }
        };
        match r {
            // Mesa adds the planes in order.
            params::Request::Add { fd, offset, stride, modifier_hi, modifier_lo, .. } => {
                let mut p = pending.lock().unwrap();
                p.0.push(Plane { fd, offset, stride });
                p.1 = (modifier_hi as u64) << 32 | modifier_lo as u64;
            }
            params::Request::Create { width, height, format, .. } => {
                match client.create_resource::<WlBuffer, Picture, Serve>(handle, 1, picture(width, height, format)) {
                    Ok(b) => p.created(&b),
                    Err(_) => p.failed(),
                }
            }
            params::Request::CreateImmed { buffer_id, width, height, format, flags } => {
                let _: WEnum<params::Flags> = flags;
                init.init(buffer_id, picture(width, height, format));
            }
            _ => {}
        }
    }
}
