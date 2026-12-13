//! Configure your windows.
#[cfg(target_os = "windows")]
#[path = "settings/windows.rs"]
pub mod platform;

#[cfg(target_os = "macos")]
#[path = "settings/macos.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "settings/linux.rs"]
mod platform;

#[cfg(target_arch = "wasm32")]
#[path = "settings/wasm.rs"]
mod platform;

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_arch = "wasm32"
)))]
#[path = "settings/other.rs"]
mod platform;

use std::{fmt, sync::Arc};

use raw_window_handle::{DisplayHandle, WindowHandle};

#[cfg(wayland_platform)]
use crate::Rectangle;
use crate::Size;
use crate::window::{Icon, Id, Level, Position};

pub use platform::PlatformSpecific;

#[cfg(wayland_platform)]
use cctk::sctk::reexports::client::{Connection, Proxy, protocol::wl_surface::WlSurface};

#[derive(Clone)]
enum NativeSetup {
    Borrowed(Arc<dyn Fn(DisplayHandle<'_>, WindowHandle<'_>) + Send + Sync>),
    #[cfg(wayland_platform)]
    Wayland(Arc<dyn Fn(Connection, WlSurface, BlurExclusion) + Send + Sync>),
}

/// Leaves rectangles out of a Wayland window's background blur.
///
/// A compositor may draw a window's blur over the sub-surfaces placed below
/// it, so a window that shows one through a hole in its buffer must leave
/// the hole out of the blur.
#[cfg(wayland_platform)]
#[derive(Clone)]
pub struct BlurExclusion(Arc<dyn Fn(&[Rectangle<i32>]) -> bool + Send + Sync>);

#[cfg(wayland_platform)]
impl BlurExclusion {
    /// Creates the handle from the backend's implementation.
    pub fn new(
        set: impl Fn(&[Rectangle<i32>]) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(set))
    }

    /// Leaves `rectangles`, in surface-local logical coordinates, out of the
    /// window's blur from its surface's next commit on, replacing the
    /// previous rectangles. A call while drawing a frame takes effect with
    /// that frame, the commit that cuts or fills the matching holes. Size and
    /// blur changes keep the rectangles.
    ///
    /// Call it on the event loop's thread, normally while drawing; elsewhere
    /// it could race the renderer's commit. Debug builds of winit's Wayland
    /// backend assert this.
    ///
    /// Returns `false` once the window is gone.
    pub fn set(&self, rectangles: &[Rectangle<i32>]) -> bool {
        (self.0)(rectangles)
    }
}

#[cfg(wayland_platform)]
impl fmt::Debug for BlurExclusion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlurExclusion").finish_non_exhaustive()
    }
}

/// Runs after a native window is created and before iced presents any frame.
#[derive(Clone)]
pub struct NativeWindowSetup(NativeSetup);

impl NativeWindowSetup {
    /// Creates a one-time native setup callback for a window.
    pub fn new(
        setup: impl Fn(DisplayHandle<'_>, WindowHandle<'_>) + Send + Sync + 'static,
    ) -> Self {
        Self(NativeSetup::Borrowed(Arc::new(setup)))
    }

    /// Accesses the owning connection and surface of a newly created Wayland
    /// window, and its [`BlurExclusion`]. The connection can outlive the
    /// window. The application must stop using the surface when its window
    /// is destroyed.
    #[cfg(wayland_platform)]
    pub fn new_wayland(
        setup: impl Fn(Connection, WlSurface, BlurExclusion) + Send + Sync + 'static,
    ) -> Self {
        Self(NativeSetup::Wayland(Arc::new(setup)))
    }

    /// Runs the borrowed-handle callback while both native handles are live.
    pub fn run(&self, display: DisplayHandle<'_>, window: WindowHandle<'_>) {
        match &self.0 {
            NativeSetup::Borrowed(setup) => setup(display, window),
            #[cfg(wayland_platform)]
            NativeSetup::Wayland(_) => {}
        }
    }

    /// Runs a Wayland callback with the backend that created the surface.
    #[cfg(wayland_platform)]
    pub fn run_wayland(&self, surface: &WlSurface, blur: BlurExclusion) {
        if let NativeSetup::Wayland(setup) = &self.0
            && let Some(backend) = surface.backend().upgrade()
        {
            setup(Connection::from_backend(backend), surface.clone(), blur);
        }
    }
}

impl fmt::Debug for NativeWindowSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeWindowSetup").finish_non_exhaustive()
    }
}

/// Initial placement advice for backends that support it.
#[derive(Debug, Clone, Copy, Default)]
pub enum Placement {
    /// Let the compositor infer placement.
    #[default]
    Default,
    /// Share the origin's panel when possible, with independent placement as fallback.
    Companion(Option<Id>),
}

/// The window settings of an application.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The initial logical dimensions of the window.
    pub size: Size,

    /// Whether the window should start maximized.
    pub maximized: bool,

    /// Whether the window should start fullscreen.
    pub fullscreen: bool,

    /// The initial position of the window.
    pub position: Position,

    /// The minimum size of the window.
    pub min_size: Option<Size>,

    /// The maximum size of the window.
    pub max_size: Option<Size>,

    /// Whether the window should be visible or not.
    pub visible: bool,

    /// Whether the window should be resizable or not.
    pub resizable: bool,

    /// The border area for the drag resize handle.
    pub resize_border: u32,

    /// Whether the title bar has Close button or not
    pub closeable: bool,

    /// Whether the title bar has Minimize button or not
    pub minimizable: bool,

    /// Whether the window should have a border, a title bar, etc. or not.
    pub decorations: bool,

    /// Whether the window should be transparent.
    pub transparent: bool,

    /// Whether the window should have blurry background.
    ///
    /// Note that the blurry effect is applied to the transparent window. You need to enable
    /// [`Settings::transparent`] and set a proper opacity value to the background color with
    /// `Application::style`.
    ///
    /// This option is only supported on macOS and Linux. Please read the [winit document][winit]
    /// for more details.
    ///
    /// [winit]: https://docs.rs/winit/0.30/winit/window/struct.Window.html#method.set_blur
    pub blur: bool,

    /// The window [`Level`].
    pub level: Level,

    /// The icon of the window.
    pub icon: Option<Icon>,

    /// Platform specific settings.
    pub platform_specific: PlatformSpecific,

    /// Optional native setup before the window's first presented frame.
    pub native_setup: Option<NativeWindowSetup>,

    /// Optional placement advice for the new window.
    pub placement: Placement,

    /// Whether the window will close when the user requests it, e.g. when a user presses the
    /// close button.
    ///
    /// This can be useful if you want to have some behavior that executes before the window is
    /// actually destroyed. If you disable this, you must manually close the window with the
    /// `window::close` command.
    ///
    /// By default this is enabled.
    pub exit_on_close_request: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            size: Size::new(1024.0, 768.0),
            maximized: false,
            fullscreen: false,
            position: Position::default(),
            min_size: None,
            max_size: None,
            visible: true,
            resizable: true,
            minimizable: true,
            closeable: true,
            decorations: true,
            transparent: false,
            blur: false,
            level: Level::default(),
            icon: None,
            exit_on_close_request: true,
            platform_specific: PlatformSpecific::default(),
            native_setup: None,
            placement: Placement::default(),
            resize_border: 8,
        }
    }
}
