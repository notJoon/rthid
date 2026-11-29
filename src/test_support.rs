//! Shared test input and layout helpers.

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind},
    layout::Rect,
};

use crate::{app::App, ui::Layout, viewport::PreviewGeometry};

pub(crate) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(crate) fn click(
    app: &mut App,
    column: u16,
    row: u16,
    geometry: &PreviewGeometry,
    screen: Rect,
) -> bool {
    app.mouse_at(
        MouseEventKind::Down(MouseButton::Left),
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
        MouseEventKind::Drag(MouseButton::Left),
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
        MouseEventKind::Up(MouseButton::Left),
        column,
        row,
        geometry,
        screen,
    )
}

pub(crate) fn test_layout(width: u16, height: u16, layers: usize) -> Layout {
    crate::ui::layout(Rect::new(0, 0, width, height), layers)
}
