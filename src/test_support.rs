//! Shared test input and layout helpers.

use crate::input::{Key, KeyCode, Modifiers, PointerButton, PointerKind};
use ratatui::layout::Rect;

use crate::{app::App, ui::Layout, viewport::PreviewGeometry};

pub(crate) fn key(code: KeyCode) -> Key {
    Key::new(code, Modifiers::NONE)
}

pub(crate) fn click(
    app: &mut App,
    column: u16,
    row: u16,
    geometry: &PreviewGeometry,
    screen: Rect,
) -> bool {
    app.mouse_at(
        PointerKind::Down(PointerButton::Left),
        column,
        row,
        geometry,
        screen,
    )
}

pub(crate) fn drag(
    app: &mut App,
    column: u16,
    row: u16,
    geometry: &PreviewGeometry,
    screen: Rect,
) -> bool {
    app.mouse_at(
        PointerKind::Drag(PointerButton::Left),
        column,
        row,
        geometry,
        screen,
    )
}

pub(crate) fn release(
    app: &mut App,
    column: u16,
    row: u16,
    geometry: &PreviewGeometry,
    screen: Rect,
) -> bool {
    app.mouse_at(
        PointerKind::Up(PointerButton::Left),
        column,
        row,
        geometry,
        screen,
    )
}

pub(crate) fn test_layout(width: u16, height: u16, layers: usize) -> Layout {
    crate::ui::layout(Rect::new(0, 0, width, height), layers)
}
