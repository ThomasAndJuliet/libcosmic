//! Run on a private X server without a window manager, for example
//! `xvfb-run -a env WINIT_TEST_X11_OCCLUSION=1 cargo test -p winit-x11 --test occlusion`.

use std::time::{Duration, Instant};

use winit_core::application::ApplicationHandler;
use winit_core::event::WindowEvent;
use winit_core::event_loop::ActiveEventLoop;
use winit_core::window::{Window, WindowAttributes, WindowId};
use winit_x11::EventLoop;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt, CreateWindowAux, WindowClass};

#[derive(Default)]
struct App {
    window: Option<Box<dyn Window>>,
    occlusion: Vec<(WindowId, bool)>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.window = Some(event_loop.create_window(WindowAttributes::default()).unwrap());
    }

    fn window_event(&mut self, _: &dyn ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let WindowEvent::Occluded(occluded) = event {
            self.occlusion.push((id, occluded));
        }
    }
}

fn pump_until(event_loop: &mut EventLoop, app: &mut App, events: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.occlusion.len() < events {
        assert!(Instant::now() < deadline, "received {:?}", app.occlusion);
        event_loop.pump_app_events(Some(Duration::from_millis(20)), &mut *app);
    }
}

#[test]
fn server_unmap_hides_the_window_and_remap_waits_for_visibility() {
    if std::env::var_os("WINIT_TEST_X11_OCCLUSION").is_none() {
        eprintln!("skipping: X11 occlusion test needs a private Xvfb display");
        return;
    }

    let mut event_loop = EventLoop::new().unwrap();
    let mut app = App::default();
    pump_until(&mut event_loop, &mut app, 1);
    let id = app.window.as_ref().unwrap().id();
    let xid = u32::try_from(id.into_raw()).unwrap();
    assert_eq!(app.occlusion, [(id, false)]);

    let (conn, _) = x11rb::connect(None).unwrap();
    // This is the server operation that a WM can use when minimizing the window.
    conn.unmap_window(xid).unwrap().check().unwrap();
    pump_until(&mut event_loop, &mut app, 2);
    assert_eq!(app.occlusion, [(id, false), (id, true)]);

    let geometry = conn.get_geometry(xid).unwrap().reply().unwrap();
    let cover = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        cover,
        geometry.root,
        geometry.x,
        geometry.y,
        geometry.width,
        geometry.height,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )
    .unwrap()
    .check()
    .unwrap();
    conn.map_window(cover).unwrap().check().unwrap();
    conn.map_window(xid).unwrap().check().unwrap();
    pump_until(&mut event_loop, &mut app, 3);
    assert_eq!(app.occlusion, [(id, false), (id, true), (id, true)]);

    conn.configure_window(cover, &ConfigureWindowAux::new().x(i32::from(geometry.x) + 1))
        .unwrap()
        .check()
        .unwrap();
    pump_until(&mut event_loop, &mut app, 4);
    assert_eq!(app.occlusion, [(id, false), (id, true), (id, true), (id, false)]);
}
