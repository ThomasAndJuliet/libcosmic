// SPDX-License-Identifier: MIT

use std::cell::OnceCell;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::time::{Duration, Instant};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    protocol::{
        wl_callback::{self, WlCallback},
        wl_registry::{self, WlRegistry},
        wl_surface::WlSurface,
    },
};
use winit::event_loop::OwnedDisplayHandle;
use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    WaylandWindowHandle,
};
use winit::window::Window;

#[allow(clippy::all, unused_imports)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;

    mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!(
            "./protocols/household-source-v1.xml"
        );
    }

    use self::__interfaces::*;
    wayland_scanner::generate_client_code!(
        "./protocols/household-source-v1.xml"
    );
}

use protocol::{
    household_source_manager_v1::HouseholdSourceManagerV1,
    household_source_tag_v1::{self, HouseholdSourceTagV1},
    household_window_placement_v1::HouseholdWindowPlacementV1,
};

#[cfg(test)]
mod tests;

const REQUEST_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Default)]
struct State {
    source_manager: Option<u32>,
    placement_manager: Option<u32>,
    synced: bool,
    expected_tag: Option<ObjectId>,
    origin_tag: Option<String>,
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            if interface == HouseholdSourceManagerV1::interface().name {
                state.source_manager = Some(name);
            }
            if interface == HouseholdWindowPlacementV1::interface().name {
                state.placement_manager = Some(name);
            }
        }
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.synced = true;
    }
}

impl Dispatch<HouseholdSourceTagV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &HouseholdSourceTagV1,
        event: household_source_tag_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let household_source_tag_v1::Event::Tag { tag } = event;
        if state.expected_tag.as_ref() == Some(&proxy.id()) {
            state.origin_tag = Some(tag);
        }
    }
}

delegate_noop!(State: ignore HouseholdSourceManagerV1);
delegate_noop!(State: ignore HouseholdWindowPlacementV1);

fn wait_for(
    fd: BorrowedFd<'_>,
    events: libc::c_short,
    deadline: Instant,
) -> bool {
    let mut fd = libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    };
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        // SAFETY: fd is an initialized descriptor that the caller still owns.
        let ready = unsafe {
            libc::poll(&mut fd, 1, remaining.as_millis().max(1) as libc::c_int)
        };
        if ready >= 0
            || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
        {
            return ready > 0 && fd.revents & events != 0;
        }
    }
}

fn would_block(error: &wayland_client::backend::WaylandError) -> bool {
    matches!(error, wayland_client::backend::WaylandError::Io(io)
        if io.kind() == io::ErrorKind::WouldBlock)
}

/// Dispatch this request's queue without delaying the opening indefinitely.
fn wait_until(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    deadline: Instant,
    complete: impl Fn(&State) -> bool,
) -> bool {
    while Instant::now() < deadline {
        if queue.dispatch_pending(state).is_err() {
            return false;
        }
        if complete(state) {
            return true;
        }
        if let Err(error) = connection.flush() {
            if would_block(&error)
                && wait_for(connection.as_fd(), libc::POLLOUT, deadline)
            {
                continue;
            }
            return false;
        }
        let Some(guard) = connection.prepare_read() else {
            continue;
        };
        if !wait_for(guard.connection_fd(), libc::POLLIN, deadline) {
            return false;
        }
        if let Err(error) = guard.read()
            && !would_block(&error)
        {
            return false;
        }
    }
    false
}

/// The compositor globals are discovered once during the iced event loop.
/// A Wayland server retains its registry until the display disconnects.
pub(super) struct PlacementClient {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    pending_registry: Option<WlRegistry>,
    source_manager: Option<HouseholdSourceManagerV1>,
    placement_manager: Option<HouseholdWindowPlacementV1>,
}

impl PlacementClient {
    fn new(connection: Connection) -> Self {
        let queue = connection.new_event_queue::<State>();
        let handle = queue.handle();
        let registry = connection.display().get_registry(&handle, ());
        let _ = connection.display().sync(&handle, ());
        Self {
            connection,
            queue,
            state: State::default(),
            pending_registry: Some(registry),
            source_manager: None,
            placement_manager: None,
        }
    }

    fn complete_discovery(&mut self, deadline: Instant) {
        if self.pending_registry.is_none() {
            return;
        }
        if !wait_until(
            &self.connection,
            &mut self.queue,
            &mut self.state,
            deadline,
            |state| state.synced,
        ) {
            // Keep reading the already requested registry on the next open.
            return;
        }
        let registry = self.pending_registry.take().expect("pending registry");
        let handle = self.queue.handle();
        self.placement_manager = self
            .state
            .placement_manager
            .map(|name| registry.bind(name, 1, &handle, ()));
        self.source_manager = self
            .state
            .source_manager
            .map(|name| registry.bind(name, 1, &handle, ()));
    }

    fn source_tag(&mut self, source: &WlSurface) -> Option<String> {
        let tag = self.source_manager.as_ref()?.create_tag(
            source,
            &self.queue.handle(),
            (),
        );
        self.state.expected_tag = Some(tag.id());
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let _ = wait_until(
            &self.connection,
            &mut self.queue,
            &mut self.state,
            deadline,
            |state| state.origin_tag.is_some(),
        );
        self.state.expected_tag = None;
        tag.destroy();
        self.state.origin_tag.take()
    }

    fn place(&mut self, target: &WlSurface, source: Option<&WlSurface>) {
        self.complete_discovery(Instant::now() + REQUEST_TIMEOUT);
        let Some(placement_manager) = self.placement_manager.clone() else {
            return;
        };
        let tag = source.and_then(|source| self.source_tag(source));
        placement_manager.set_placement(target, tag);
        let _ = self.connection.flush();
    }

    fn import(&self, handle: WaylandWindowHandle) -> Option<WlSurface> {
        // SAFETY: callers lend this live surface within its toolkit event loop.
        let id = unsafe {
            ObjectId::from_ptr(
                WlSurface::interface(),
                handle.surface.as_ptr().cast(),
            )
        }
        .ok()?;
        WlSurface::from_id(&self.connection, id).ok()
    }
}

pub(super) fn apply(
    client: &mut OnceCell<PlacementClient>,
    display: &OwnedDisplayHandle,
    target: &dyn Window,
    origin: Option<&dyn Window>,
) {
    let (Ok(display), Ok(target)) =
        (display.display_handle(), target.window_handle())
    else {
        return;
    };
    let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(target)) =
        (display.as_raw(), target.as_raw())
    else {
        return;
    };
    let _ = client.get_or_init(|| {
        // SAFETY: the run loop owns the live display for the lifetime of
        // this client, and all imported surfaces use that display.
        let backend = unsafe {
            Backend::from_foreign_display(display.display.as_ptr().cast())
        };
        PlacementClient::new(Connection::from_backend(backend))
    });
    let client = client.get_mut().expect("initialized placement client");
    let Some(target) = client.import(target) else {
        return;
    };
    let source = origin
        .and_then(|origin| origin.window_handle().ok())
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Wayland(handle) => client.import(handle),
            _ => None,
        });
    client.place(&target, source.as_ref());
}
