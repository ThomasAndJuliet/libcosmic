// SPDX-License-Identifier: MPL-2.0

//! Placement of companion windows opened from another window in the same app.

use crate::iced::{Task, core::window::settings::Placement, window};

/// Opens a window with a request to share the origin window's panel.
///
/// The compositor decides the layout and keyboard focus. If the origin is
/// absent, the window opens independently. Backends without the placement
/// protocol open the window normally.
pub fn open_alongside(
    mut settings: window::Settings,
    origin: Option<window::Id>,
) -> (window::Id, Task<window::Id>) {
    settings.placement = Placement::Companion(origin);
    window::open(settings)
}
