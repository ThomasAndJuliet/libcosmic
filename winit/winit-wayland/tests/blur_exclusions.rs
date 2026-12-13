//! The blur region a compositor applies must leave out the rectangles given to
//! `BlurExclusions`, and change only with the surface commit that follows.
//!
//! Weston has no `ext_background_effect_manager_v1`, so the test serves a
//! minimal compositor from a thread of its own, over a socket pair: it needs no
//! display server and cannot reach the desktop session.

use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::{LogicalSize, PhysicalSize};
use sctk::reexports::client::{Connection, Proxy as _};
use wayland_protocols::ext::background_effect::v1::server::ext_background_effect_manager_v1::{
    self as effect_manager, ExtBackgroundEffectManagerV1 as EffectManager,
};
use wayland_protocols::ext::background_effect::v1::server::ext_background_effect_surface_v1::{
    self as effect, ExtBackgroundEffectSurfaceV1 as Effect,
};
use wayland_protocols::xdg::shell::server::xdg_surface::{self, XdgSurface};
use wayland_protocols::xdg::shell::server::xdg_toplevel::{self, XdgToplevel};
use wayland_protocols::xdg::shell::server::xdg_wm_base::{self, XdgWmBase};
use wayland_server::protocol::wl_compositor::{self, WlCompositor};
use wayland_server::protocol::wl_region::{self, WlRegion};
use wayland_server::protocol::wl_shm::{self, WlShm};
use wayland_server::protocol::wl_shm_pool::{self, WlShmPool};
use wayland_server::protocol::wl_surface::{self, WlSurface};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};
use winit_core::application::ApplicationHandler;
use winit_core::event::WindowEvent;
use winit_core::event_loop::ActiveEventLoop;
use winit_core::window::{Window as CoreWindow, WindowAttributes, WindowId};
use winit_wayland::{EventLoop, Window};

/// `(x, y, width, height)`.
type Rect = (i32, i32, i32, i32);

/// A `wl_region` as the requests that built it: `true` adds, `false` subtracts.
type Region = Vec<(bool, Rect)>;

const FULL: (bool, Rect) = (true, (0, 0, i32::MAX, i32::MAX));

/// What the compositor has seen of the window's surface.
#[derive(Clone, Debug, Default)]
struct Log {
    surfaces: usize,
    /// Live `ext_background_effect_surface_v1` objects.
    effects: usize,
    set_blur_requests: usize,
    /// Double-buffered blur region: `None` is no blur.
    pending: Option<Region>,
    /// The applied blur region after each commit.
    commits: Vec<Option<Region>>,
}

struct Compositor {
    log: Arc<Mutex<Log>>,
    toplevel: Option<(XdgSurface, XdgToplevel)>,
    configured: bool,
    serial: u32,
}

impl Compositor {
    fn configure(&mut self, width: i32, height: i32) {
        let (xdg_surface, toplevel) = self.toplevel.as_ref().expect("a toplevel");
        self.serial += 1;
        toplevel.configure(width, height, Vec::new());
        xdg_surface.configure(self.serial);
        self.configured = true;
    }
}

/// Serves `stream` until the returned sender, which asks for a configure of a
/// new size, is dropped.
fn serve(stream: UnixStream, log: Arc<Mutex<Log>>) -> Sender<(i32, i32)> {
    let mut display = Display::<Compositor>::new().unwrap();
    let mut handle = display.handle();
    handle.create_global::<Compositor, WlCompositor, ()>(4, ());
    handle.create_global::<Compositor, WlShm, ()>(1, ());
    handle.create_global::<Compositor, XdgWmBase, ()>(3, ());
    handle.create_global::<Compositor, EffectManager, ()>(1, ());
    handle.insert_client(stream, Arc::new(())).unwrap();

    let (sender, receiver) = mpsc::channel();
    let mut state = Compositor { log, toplevel: None, configured: false, serial: 0 };
    std::thread::spawn(move || {
        loop {
            match receiver.try_recv() {
                Ok((width, height)) => state.configure(width, height),
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => (),
            }
            display.dispatch_clients(&mut state).unwrap();
            // Fails once the client is gone, which is how the test ends.
            let _ = display.flush_clients();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    sender
}

macro_rules! global {
    ($interface:ty, |$resource:ident| $after:expr) => {
        impl GlobalDispatch<$interface, ()> for Compositor {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                _: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                let $resource = data_init.init(resource, ());
                $after
            }
        }
    };
}

global!(WlCompositor, |_compositor| {});
global!(WlShm, |shm| shm.format(wl_shm::Format::Argb8888));
global!(XdgWmBase, |_wm_base| {});
global!(EffectManager, |manager| manager.capabilities(effect_manager::Capability::Blur));

macro_rules! requests {
    ($interface:ty, $data:ty, |$state:ident, $request:ident, $user:ident, $init:ident| $body:expr) => {
        impl Dispatch<$interface, $data> for Compositor {
            fn request(
                $state: &mut Self,
                _: &Client,
                _: &$interface,
                $request: <$interface as Resource>::Request,
                $user: &$data,
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body
            }
        }
    };
}

requests!(WlCompositor, (), |state, request, _data, init| match request {
    wl_compositor::Request::CreateSurface { id } => {
        state.log.lock().unwrap().surfaces += 1;
        init.init(id, ());
    },
    wl_compositor::Request::CreateRegion { id } => {
        init.init(id, Mutex::new(Region::new()));
    },
    _ => (),
});

requests!(WlRegion, Mutex<Region>, |_state, request, region, _init| match request {
    wl_region::Request::Add { x, y, width, height } => {
        region.lock().unwrap().push((true, (x, y, width, height)));
    },
    wl_region::Request::Subtract { x, y, width, height } => {
        region.lock().unwrap().push((false, (x, y, width, height)));
    },
    _ => (),
});

requests!(WlSurface, (), |state, request, _data, _init| {
    if let wl_surface::Request::Commit = request {
        {
            let mut log = state.log.lock().unwrap();
            let applied = log.pending.clone();
            log.commits.push(applied);
        }
        if !state.configured && state.toplevel.is_some() {
            state.configure(320, 240);
        }
    }
});

requests!(WlShm, (), |_state, request, _data, init| {
    if let wl_shm::Request::CreatePool { id, .. } = request {
        init.init(id, ());
    }
});

requests!(WlShmPool, (), |_state, request, _data, _init| {
    if let wl_shm_pool::Request::CreateBuffer { .. } = request {
        panic!("the window needs no buffer");
    }
});

requests!(XdgWmBase, (), |_state, request, _data, init| {
    if let xdg_wm_base::Request::GetXdgSurface { id, .. } = request {
        init.init(id, ());
    }
});

impl Dispatch<XdgSurface, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        xdg_surface: &XdgSurface,
        request: xdg_surface::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let xdg_surface::Request::GetToplevel { id } = request {
            state.toplevel = Some((xdg_surface.clone(), data_init.init(id, ())));
        }
    }
}

requests!(XdgToplevel, (), |_state, request, _data, _init| {
    let _: xdg_toplevel::Request = request;
});

requests!(EffectManager, (), |state, request, _data, init| {
    if let effect_manager::Request::GetBackgroundEffect { id, .. } = request {
        let mut log = state.log.lock().unwrap();
        assert_eq!(log.effects, 0, "the surface already has a background effect");
        log.effects += 1;
        init.init(id, ());
    }
});

requests!(Effect, (), |state, request, _data, _init| {
    let mut log = state.log.lock().unwrap();
    match request {
        effect::Request::SetBlurRegion { region } => {
            log.set_blur_requests += 1;
            log.pending = region
                .map(|region| region.data::<Mutex<Region>>().unwrap().lock().unwrap().clone());
        },
        // Destroying the object removes the blur, also on the next commit.
        effect::Request::Destroy => {
            log.effects -= 1;
            log.pending = None;
        },
        _ => (),
    }
});

#[derive(Default)]
struct App {
    window: Option<Box<dyn CoreWindow>>,
    size: PhysicalSize<u32>,
    destroyed: bool,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attributes = WindowAttributes::default()
            .with_blur(true)
            .with_transparent(true)
            .with_decorations(false)
            .with_surface_size(LogicalSize::new(320, 240));
        self.window = Some(event_loop.create_window(attributes).expect("create window"));
    }

    fn window_event(&mut self, _: &dyn ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::SurfaceResized(size) => self.size = size,
            WindowEvent::Destroyed => self.destroyed = true,
            _ => (),
        }
    }
}

fn pump_until(event_loop: &mut EventLoop, app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        event_loop.pump_app_events(Some(Duration::from_millis(5)), &mut *app);
        if done(app) {
            return;
        }
        assert!(Instant::now() < deadline, "the event loop did not get there");
    }
}

/// Whether the point is in the region.
fn blurred(region: &Region, x: i32, y: i32) -> bool {
    region.iter().fold(false, |inside, &(add, (left, top, width, height))| {
        let contains = x >= left && y >= top && x - left < width && y - top < height;
        if contains { add } else { inside }
    })
}

fn excluding(rectangles: &[Rect]) -> Option<Region> {
    Some(std::iter::once(FULL).chain(rectangles.iter().map(|&rect| (false, rect))).collect())
}

#[test]
fn the_blur_region_leaves_out_the_exclusions_from_the_next_commit() {
    let (client, server) = UnixStream::pair().unwrap();
    // SAFETY: this is the only test in this binary, and no thread of it reads
    // the environment before these writes.
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::remove_var("DISPLAY");
        std::env::set_var("WAYLAND_SOCKET", client.into_raw_fd().to_string());
    }
    let log = Arc::new(Mutex::new(Log::default()));
    let configure = serve(server, log.clone());

    let mut event_loop = EventLoop::new().expect("connect to the fake compositor");
    let mut app = App::default();
    pump_until(&mut event_loop, &mut app, |app| app.window.is_some());

    let window = app.window.as_ref().unwrap().cast_ref::<Window>().expect("Wayland window");
    let surface = window.surface().clone();
    let exclusions = window.blur_exclusions();
    let connection = Connection::from_backend(surface.backend().upgrade().expect("connection"));

    // What the compositor has received of everything sent so far.
    let received = || {
        connection.roundtrip().expect("roundtrip");
        log.lock().unwrap().clone()
    };
    // Stands in for presenting a frame; returns the region that commit applied.
    let commit = || {
        let before = received().commits.len();
        surface.commit();
        let after = received();
        assert_eq!(after.commits.len(), before + 1);
        after.commits.last().unwrap().clone()
    };

    // 1. The whole surface is blurred before there are exclusions.
    assert_eq!(commit(), excluding(&[]));
    assert_eq!(received().surfaces, 1);

    // 2. One rectangle, applied by the next commit and not before.
    let hole = (40, 32, 16, 16);
    let before = received();
    assert!(exclusions.set(&[hole]));
    let sent = received();
    assert_eq!(sent.set_blur_requests, before.set_blur_requests + 1);
    assert_eq!(sent.commits, before.commits, "setting exclusions must not commit");
    assert_eq!(sent.commits.last().unwrap(), &excluding(&[]));
    let region = commit().expect("blurred");
    assert_eq!(Some(&region), excluding(&[hole]).as_ref());
    for (x, y) in [(40, 32), (55, 47)] {
        assert!(!blurred(&region, x, y), "({x}, {y}) is in the hole");
    }
    for (x, y) in [(39, 32), (40, 31), (56, 47), (55, 48)] {
        assert!(blurred(&region, x, y), "({x}, {y}) is outside the hole");
    }

    // 7. The same rectangles again send nothing.
    let before = received().set_blur_requests;
    assert!(exclusions.set(&[hole]));
    assert_eq!(received().set_blur_requests, before);

    // 3. Each call replaces the rectangles; none restores the whole surface.
    let two = [(1, 2, 3, 4), (100, 110, 20, 30)];
    for rectangles in [&two[..], &[(8, 9, 10, 11)], &[]] {
        let previous = received().commits.last().unwrap().clone();
        assert!(exclusions.set(rectangles));
        assert_eq!(received().commits.last().unwrap(), &previous);
        assert_eq!(commit(), excluding(rectangles));
    }

    // 4. A resize sends the region again, with the exclusions.
    assert!(exclusions.set(&two));
    assert_eq!(commit(), excluding(&two));
    let before = received().set_blur_requests;
    configure.send((640, 480)).unwrap();
    pump_until(&mut event_loop, &mut app, |app| app.size == PhysicalSize::new(640, 480));
    assert!(received().set_blur_requests > before, "the resize sent no blur region");
    assert_eq!(commit(), excluding(&two));

    // 5. Exclusions set while unblurred apply when blur is enabled again.
    let core_window = app.window.as_ref().unwrap();
    core_window.set_blur(false);
    assert_eq!(commit(), None);
    assert_eq!(received().effects, 0);
    let before = received().set_blur_requests;
    assert!(exclusions.set(&[hole]));
    assert_eq!(received().set_blur_requests, before);
    core_window.set_blur(true);
    assert_eq!(commit(), excluding(&[hole]));

    // 6. The handle does not keep the window alive.
    app.window = None;
    pump_until(&mut event_loop, &mut app, |app| app.destroyed);
    assert!(!exclusions.set(&two));
    assert!(!exclusions.set(&[hole]));
}
