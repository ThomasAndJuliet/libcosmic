// SPDX-License-Identifier: MIT

use super::*;
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor as ClientCompositor;
use wayland_server::{
    Client, DataInit, Dispatch as ServerDispatch, Display,
    DisplayHandle as ServerDisplayHandle, GlobalDispatch, New, Resource,
    protocol::{
        wl_compositor::WlCompositor, wl_surface::WlSurface as ServerSurface,
    },
};
use winit::raw_window_handle::WaylandWindowHandle;

#[allow(clippy::all, unused_imports)]
mod server {
    use wayland_server;
    use wayland_server::protocol::*;

    mod __interfaces {
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!(
            "./protocols/household-source-v1.xml"
        );
    }

    use self::__interfaces::*;
    wayland_scanner::generate_server_code!(
        "./protocols/household-source-v1.xml"
    );
}

use server::{
    household_source_manager_v1::HouseholdSourceManagerV1 as SourceManager,
    household_source_tag_v1::HouseholdSourceTagV1 as SourceTag,
    household_window_placement_v1::HouseholdWindowPlacementV1 as PlacementManager,
};

struct TestClient;
impl Dispatch<WlRegistry, GlobalListContents> for TestClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(TestClient: ignore ClientCompositor);
delegate_noop!(TestClient: ignore WlSurface);

#[derive(Debug, PartialEq)]
enum Request {
    Tag(u32),
    Place(u32, Option<String>),
    Commit(u32),
}

struct TestCompositor(mpsc::Sender<Request>);
#[derive(Default)]
struct ClientData(AtomicBool);
impl wayland_server::backend::ClientData for ClientData {
    fn disconnected(
        &self,
        _: wayland_server::backend::ClientId,
        _: wayland_server::backend::DisconnectReason,
    ) {
        self.0.store(true, Ordering::Relaxed);
    }
}

macro_rules! bind_global {
    ($resource:ty) => {
        impl GlobalDispatch<$resource, ()> for TestCompositor {
            fn bind(
                _: &mut Self,
                _: &ServerDisplayHandle,
                _: &Client,
                resource: New<$resource>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                let _ = init.init(resource, ());
            }
        }
    };
}

bind_global!(WlCompositor);
bind_global!(SourceManager);
bind_global!(PlacementManager);

impl ServerDispatch<WlCompositor, ()> for TestCompositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: <WlCompositor as Resource>::Request,
        _: &(),
        _: &ServerDisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wayland_server::protocol::wl_compositor::Request::CreateSurface;
        if let CreateSurface { id } = request {
            let _ = init.init(id, ());
        }
    }
}

impl ServerDispatch<ServerSurface, ()> for TestCompositor {
    fn request(
        state: &mut Self,
        _: &Client,
        surface: &ServerSurface,
        request: <ServerSurface as Resource>::Request,
        _: &(),
        _: &ServerDisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wayland_server::protocol::wl_surface::Request::Commit;
        if let Commit = request {
            state
                .0
                .send(Request::Commit(surface.id().protocol_id()))
                .unwrap();
        }
    }
}

impl ServerDispatch<SourceManager, ()> for TestCompositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &SourceManager,
        request: <SourceManager as Resource>::Request,
        _: &(),
        _: &ServerDisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use server::household_source_manager_v1::Request::CreateTag;
        if let CreateTag { id, surface } = request {
            let source = surface.id().protocol_id();
            state.0.send(Request::Tag(source)).unwrap();
            let _ = init.init(id, ()).tag(format!("{source:032x}"));
        }
    }
}

impl ServerDispatch<SourceTag, ()> for TestCompositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &SourceTag,
        _: <SourceTag as Resource>::Request,
        _: &(),
        _: &ServerDisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl ServerDispatch<PlacementManager, ()> for TestCompositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &PlacementManager,
        request: <PlacementManager as Resource>::Request,
        _: &(),
        _: &ServerDisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use server::household_window_placement_v1::Request::SetPlacement;
        if let SetPlacement {
            surface,
            origin_tag,
        } = request
        {
            state
                .0
                .send(Request::Place(surface.id().protocol_id(), origin_tag))
                .unwrap();
        }
    }
}

fn open_companions(offer_placement: bool) -> (u32, u32, u32, Vec<Request>) {
    let (server_socket, client_socket) = UnixStream::pair().unwrap();
    let (sender, observed) = mpsc::channel();
    let compositor = std::thread::spawn(move || {
        let mut display = Display::<TestCompositor>::new().unwrap();
        let mut handle = display.handle();
        let _ = handle.create_global::<TestCompositor, WlCompositor, _>(1, ());
        let _ = handle.create_global::<TestCompositor, SourceManager, _>(1, ());
        if offer_placement {
            let _ = handle
                .create_global::<TestCompositor, PlacementManager, _>(1, ());
        }
        let client = Arc::new(ClientData::default());
        let _ = handle.insert_client(server_socket, client.clone()).unwrap();
        let mut state = TestCompositor(sender);
        while !client.0.load(Ordering::Relaxed) {
            let mut fd = libc::pollfd {
                fd: display.backend().poll_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: fd is live and initialized.
            assert!(unsafe { libc::poll(&mut fd, 1, 2000) } > 0);
            let _ = display.dispatch_clients(&mut state).unwrap();
            display.flush_clients().unwrap();
        }
    });
    let connection =
        Connection::from_backend(Backend::connect(client_socket).unwrap());
    let (globals, mut queue) =
        registry_queue_init::<TestClient>(&connection).unwrap();
    let compositor_global: ClientCompositor =
        globals.bind(&queue.handle(), 1..=1, ()).unwrap();
    let source = compositor_global.create_surface(&queue.handle(), ());
    let target = compositor_global.create_surface(&queue.handle(), ());
    let source_id = source.id().protocol_id();
    let target_id = target.id().protocol_id();

    let second = compositor_global.create_surface(&queue.handle(), ());
    let second_id = second.id().protocol_id();
    let _ = queue.roundtrip(&mut TestClient).unwrap();
    {
        // SAFETY: the owning connection outlives this imported backend.
        let backend = unsafe {
            Backend::from_foreign_display(
                connection.backend().display_ptr().cast(),
            )
        };
        let mut placement =
            PlacementClient::new(Connection::from_backend(backend));
        // An exhausted first attempt must retain the original registry request.
        placement.complete_discovery(Instant::now());
        assert!(placement.pending_registry.is_some());
        let source = placement.import(raw_window_handle(&source)).unwrap();
        let target = placement.import(raw_window_handle(&target)).unwrap();
        let second = placement.import(raw_window_handle(&second)).unwrap();
        placement.place(&target, Some(&source));
        target.commit();
        placement.place(&second, None);
        second.commit();
    }
    let _ = queue.roundtrip(&mut TestClient).unwrap();
    drop((
        source,
        target,
        second,
        compositor_global,
        globals,
        queue,
        connection,
    ));
    compositor.join().unwrap();
    (
        source_id,
        target_id,
        second_id,
        observed.into_iter().collect(),
    )
}

fn raw_window_handle(surface: &WlSurface) -> WaylandWindowHandle {
    WaylandWindowHandle::new(
        NonNull::new(surface.id().as_ptr().cast()).unwrap(),
    )
}

#[test]
fn companion_placement_precedes_commit_and_uses_independent_fallback() {
    let (source, target, second, requests) = open_companions(true);
    assert_eq!(
        requests,
        [
            Request::Tag(source),
            Request::Place(target, Some(format!("{source:032x}"))),
            Request::Commit(target),
            Request::Place(second, None),
            Request::Commit(second),
        ]
    );
}

#[test]
fn without_placement_support_both_windows_still_commit() {
    let (_, target, second, requests) = open_companions(false);
    assert_eq!(requests, [Request::Commit(target), Request::Commit(second)]);
}
