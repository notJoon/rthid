//! Shared test input and layout helpers.

use ratatui::layout::Rect;
use rthid_app::input::{Key, KeyCode, PointerButton, PointerKind};

use crate::ui::{Layout, Renderer};
use image::RgbaImage;
use rthid_app::{
    app::App as Core,
    viewport::{PreviewGeometry, PreviewSurface},
};
use std::path::PathBuf;

pub(crate) use rthid_app::test_util::key;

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
    pub(crate) renderer: Renderer,
}
impl From<Core> for TestApp {
    fn from(core: Core) -> Self {
        Self {
            core,
            renderer: Renderer::default(),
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
    /// Sends a key and refreshes the standard fixture preview.
    pub(crate) fn press(&mut self, code: KeyCode) -> bool {
        let area = test_layout(41, 9, 0).preview;
        self.handle_key(key(code), &self.geometry(area));
        self.sync(area)
    }

    /// Starts a terminal fixture with the supplied source and export paths.
    pub(crate) fn new(
        source: Option<(PathBuf, RgbaImage)>,
        png: Option<PathBuf>,
        svg: Option<PathBuf>,
        dpi: Option<u32>,
        loaded: rthid_app::store::Loaded,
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
        self.renderer.handle_key(&mut self.core, key, geometry);
    }
    /// Pastes at the active field cursor.
    pub(crate) fn handle_paste(&mut self, text: &str) {
        self.renderer.paste(&mut self.core, text);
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
        self.renderer.pointer(
            &mut self.core,
            rthid_app::input::Pointer::new(kind, column, row),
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
pub(crate) fn surface(area: Rect) -> PreviewSurface {
    Renderer::default().surface(area, false)
}
/// Projects the viewport using terminal measurements.
pub(crate) fn geometry(
    viewport: &rthid_app::viewport::Viewport,
    grid: (u32, u32),
    area: Rect,
) -> PreviewGeometry {
    let surface = surface(area);
    rthid_app::viewport::PreviewGeometry::new(viewport, grid, surface)
}

/// A preview viewport at the given scale and default origin.
pub(crate) fn at_zoom(zoom: rthid_app::viewport::Zoom) -> rthid_app::viewport::Viewport {
    let mut viewport = rthid_app::viewport::Viewport::default();
    viewport.zoom = zoom;
    viewport
}
