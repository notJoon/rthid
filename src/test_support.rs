//! Shared test input and layout helpers.

use crate::input::{Key, KeyCode, Modifiers, PointerButton, PointerKind};
use ratatui::layout::Rect;

use crate::{
    app::App as Core,
    ui::{Layout, Renderer},
    viewport::{PreviewGeometry, Surface},
};
use image::RgbaImage;
use std::path::PathBuf;

/// Creates an unmodified press.
pub(crate) fn key(code: KeyCode) -> Key {
    Key::new(code, Modifiers::NONE)
}

/// Presses the primary button at a terminal cell.
pub(crate) fn click(
    app: &mut TestApp,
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

/// Moves the pointer with the primary button held.
pub(crate) fn drag(
    app: &mut TestApp,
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

/// Releases the primary button at a terminal cell.
pub(crate) fn release(
    app: &mut TestApp,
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

/// Measures the terminal panels for the given screen.
pub(crate) fn test_layout(width: u16, height: u16, layers: usize) -> Layout {
    crate::ui::layout(Rect::new(0, 0, width, height), layers)
}

/// Core and terminal renderer driven together by interaction tests.
pub(crate) struct TestApp {
    /// Editor receiving resolved input.
    pub(crate) core: Core,
    /// Retains the field cursors and list positions across events.
    pub(crate) test_terminal: Renderer,
}
impl From<Core> for TestApp {
    fn from(core: Core) -> Self {
        Self {
            core,
            test_terminal: Renderer::default(),
        }
    }
}
impl std::ops::Deref for TestApp {
    type Target = Core;
    fn deref(&self) -> &Core {
        &self.core
    }
}
impl std::ops::DerefMut for TestApp {
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}
impl TestApp {
    /// Starts a terminal fixture with the supplied source and export paths.
    pub(crate) fn new(
        source: Option<(PathBuf, RgbaImage)>,
        png: Option<PathBuf>,
        svg: Option<PathBuf>,
        dpi: Option<u32>,
        loaded: crate::store::Loaded,
    ) -> Self {
        Core::new(source, png, svg, dpi, loaded).into()
    }
    /// Starts an editor without a source.
    pub(crate) fn empty() -> Self {
        Core::empty().into()
    }
    /// Opens an image with the builtin settings.
    pub(crate) fn builtin(image: RgbaImage, png: Option<PathBuf>) -> Self {
        Core::builtin(image, png).into()
    }
    /// Starts with a scrollable image for pointer tests.
    pub(crate) fn drag_fixture() -> Self {
        Core::drag_fixture().into()
    }
    /// Routes a key through the active terminal field.
    pub(crate) fn handle_key(&mut self, key: Key, geometry: &PreviewGeometry) {
        self.test_terminal.handle_key(&mut self.core, key, geometry);
    }
    /// Pastes at the active field cursor.
    pub(crate) fn handle_paste(&mut self, text: &str) {
        self.test_terminal.paste(&mut self.core, text);
    }
    /// Resolves a cell against the rendered controls before dispatch.
    pub(crate) fn mouse_at(
        &mut self,
        kind: PointerKind,
        column: u16,
        row: u16,
        geometry: &PreviewGeometry,
        screen: Rect,
    ) -> bool {
        let layout = crate::ui::layout(screen, self.document.layers().len());
        self.test_terminal.pointer(
            &mut self.core,
            crate::input::Pointer {
                kind,
                column,
                row,
                modifiers: Modifiers::NONE,
            },
            geometry,
            &layout,
        )
    }
    /// Projects the viewport using terminal measurements.
    pub(crate) fn geometry(&self, area: Rect) -> PreviewGeometry {
        self.core.geometry(surface(area))
    }
    /// Refreshes the preview for a terminal rectangle.
    pub(crate) fn sync(&mut self, area: Rect) -> bool {
        self.core.sync(surface(area))
    }
}
/// Default terminal measurements for a preview rectangle.
pub(crate) fn surface(area: Rect) -> Surface {
    Renderer::default().surface(area, false)
}
/// Projects the viewport using terminal measurements.
pub(crate) fn geometry(
    viewport: &crate::viewport::Viewport,
    grid: (u32, u32),
    area: Rect,
    aspect: f64,
) -> PreviewGeometry {
    let mut surface = surface(area);
    surface.units.aspect = aspect;
    crate::viewport::geometry_with_minimap(viewport, grid, surface)
}

/// A preview viewport at the given scale and default origin.
pub(crate) fn at_zoom(zoom: crate::viewport::Zoom) -> crate::viewport::Viewport {
    let mut viewport = crate::viewport::Viewport::default();
    viewport.zoom = zoom;
    viewport
}
