//! Access to core state for terminal interaction tests.

use crate::{
    app::App,
    document::Document,
    grid::{GridCache, MassGeometry},
    input::Key,
    modal::{Confirm, Ctx, Editor, Modal},
    selection::{ListHit, Outcome, Outline, Row, Selection},
    settings::{Palettes, Preset, Settings},
    settings::{Template, Templates},
    viewport::{self, Area, PreviewGeometry, Viewport, Zoom},
};
use image::RgbaImage;
use rthid_io::dir::Entry;
use std::{path::PathBuf, sync::Arc};

impl App {
    /// Supplies directory entries to the open dialog if it is still open.
    pub fn test_set_listing(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.set_listing(dir, entries)
    }

    /// Reports a notice and returns whether the display changed.
    pub fn test_set_notice(&mut self, notice: String) -> bool {
        self.set_notice(notice)
    }
}

impl Modal {
    /// Opens a path field while the event loop loads the starting directory.
    /// `generation` tells this dialog apart from earlier ones for late IO results.
    pub fn test_open_file(start: PathBuf, generation: u64) -> Self {
        Self::open_file(start, generation)
    }

    /// Opens the shared picker with a suggested export name.
    pub fn test_export_file(
        start: PathBuf,
        generation: u64,
        source: PathBuf,
        card: crate::settings::Card,
    ) -> Self {
        Self::export_file(start, generation, source, card)
    }

    /// Opens on the current preset, or the first preset for detached colors.
    pub fn test_presets(settings: &Settings, palettes: &Palettes) -> Self {
        Self::presets(settings, palettes)
    }

    /// Opens the saved settings list at the first entry.
    pub fn test_templates() -> Self {
        Self::templates()
    }
}

impl Editor {
    /// Captures the preview before showing an editable draft.
    pub fn test_new(ctx: &Ctx<'_>, draft: Preset) -> Self {
        Self::new(ctx, draft)
    }
}

impl Viewport {
    /// Shifts the fixture viewport by the given dot distance.
    pub fn test_pan(&mut self, dx: i64, dy: i64, geometry: &PreviewGeometry) {
        self.pan(dx, dy, geometry)
    }

    /// Changes scale around the visible center, then clamps to the grid.
    pub fn test_set_zoom(&mut self, zoom: Zoom, geometry: &PreviewGeometry) {
        self.set_zoom(zoom, geometry)
    }
}

/// Largest extent in display units inside `area` that keeps the grid shape when a display unit is
/// `aspect` times taller than wide. Each is at least 1 unless `area` is empty.
pub fn test_fit_aspect(w: u32, h: u32, area: Area, aspect: f64) -> (u16, u16) {
    viewport::fit_aspect(w, h, area, aspect)
}

impl GridCache {
    /// Borrows the screen preview for allocation checks.
    pub fn test_blurred(&self) -> Option<crate::grid::BlurPreview<'_>> {
        self.blurred()
    }

    /// Materializes the blurred image for raster export.
    pub fn test_blurred_png(&self) -> Option<Arc<RgbaImage>> {
        self.blurred_png()
    }

    /// Shared analysis for SVG export and mass previews.
    pub fn test_mass_geometry(&self) -> Option<&Arc<MassGeometry>> {
        self.mass_geometry()
    }

    /// Number of mass builds for preview cache invalidation.
    pub fn test_mass_version(&self) -> u64 {
        self.mass_version()
    }
}

impl Document {
    /// Adds a named layer to a terminal fixture.
    pub fn test_add_layer(&mut self, name: String) -> usize {
        self.add_layer(name)
    }

    /// Records a single exposure edit in layer history.
    pub fn test_stroke(&mut self, index: usize, x: u32, y: u32, delta: i16) {
        let before = self.layers()[index].exposure.clone();
        self.paint(index, |map| map.add(x, y, delta));
        self.commit_stroke(index, before);
    }

    /// Restores the previous exposure in a fixture.
    pub fn test_undo(&mut self, index: usize) -> bool {
        self.undo(index)
    }

    /// Tracks document changes during terminal gestures.
    pub fn test_revision(&self) -> crate::document::Revision {
        self.revision()
    }

    /// Changes visibility when the layer exists.
    pub fn test_set_visible(&mut self, index: usize, visible: bool) {
        self.set_visible(index, visible)
    }

    /// Sets or clears selection, ignoring invalid indices.
    pub fn test_select(&mut self, index: Option<usize>) {
        self.select(index)
    }
}

impl Selection {
    /// Starts a fixture on the preferred row.
    pub fn test_new(index: usize) -> Self {
        Self::new(index)
    }

    /// Sets the preferred row.
    pub fn test_select(&mut self, index: usize) {
        self.select(index)
    }

    /// Marks rows that changed order.
    pub fn test_invalidate(&mut self) {
        self.invalidate()
    }

    /// A second click on the selected row activates it.
    pub fn test_act(&mut self, action: Option<ListHit>, len: usize) -> Outcome<usize> {
        self.act(action, len)
    }

    /// Navigates, submits or cancels using the current row count.
    pub fn test_handle_key(&mut self, key: Key, len: usize) -> Outcome<usize> {
        self.handle_key(key, len)
    }
}

impl Outline {
    /// Starts a fixture with its groups expanded.
    pub fn test_new(lens: &[usize]) -> Self {
        Self::new(lens)
    }

    /// Selects `row`, clamping a missing row to the last visible row.
    ///
    /// Selecting an item inside a collapsed group expands that group first.
    pub fn test_select(&mut self, row: Row, lens: &[usize]) {
        self.select(row, lens)
    }

    /// Headers toggle on the first click.
    pub fn test_act(&mut self, action: Option<ListHit>, lens: &[usize]) -> Outcome<usize> {
        self.act(action, lens)
    }

    /// Navigates the visible outline rows.
    pub fn test_handle_key(&mut self, key: Key, lens: &[usize]) -> Outcome<usize> {
        self.handle_key(key, lens)
    }
}

impl Template {
    /// Captures a fixture with the current settings.
    pub fn test_capture(name: String, settings: &Settings) -> Self {
        Self::capture(name, settings)
    }
}

impl Templates {
    /// Validates and inserts a template for a terminal fixture.
    pub fn test_upsert(&mut self, template: Template) -> Result<usize, String> {
        self.upsert(template)
    }
}

/// Postcard dimensions used by the template display fixture.
pub const POSTCARD: crate::settings::Card = crate::settings::CARDS[6];

impl Confirm {
    /// Builds the question and choices shown by a fixture.
    pub fn test_question(message: &str, action: &'static str, detail: Option<&str>) -> Self {
        let question = Self::new(message).action_label(action);
        match detail {
            Some(detail) => question.detail(detail),
            None => question,
        }
    }
}
