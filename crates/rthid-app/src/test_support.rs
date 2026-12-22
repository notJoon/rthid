//! Shared test input and layout helpers.

use crate::input::{PointerButton, PointerKind};
pub(crate) use crate::test_util::key;

use crate::{app::App, viewport::PreviewGeometry};

/// Presses the primary button on the measured preview.
pub(crate) fn click(app: &mut App, x: u16, y: u16, geometry: &PreviewGeometry) -> bool {
    app.mouse_at(PointerKind::Down(PointerButton::Left), x, y, geometry)
}

/// Drags the primary button across the measured preview.
pub(crate) fn drag(app: &mut App, x: u16, y: u16, geometry: &PreviewGeometry) -> bool {
    app.mouse_at(PointerKind::Drag(PointerButton::Left), x, y, geometry)
}

/// Releases the primary button on the measured preview.
pub(crate) fn release(app: &mut App, x: u16, y: u16, geometry: &PreviewGeometry) -> bool {
    app.mouse_at(PointerKind::Up(PointerButton::Left), x, y, geometry)
}
