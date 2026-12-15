//! Interactive application state organized by domain submodules:
//! - `complete`: typed IO worker completion decoding and application
//! - `document`: image/session lifecycle, layers, and paint history
//! - `export`: interactive and companion export validation and submission
//! - `input`: keyboard/paste routing, modal effects, and setting edits
//! - `mouse`: pointer navigation, brush strokes, and layer reordering
//! - `view`: cache synchronization, viewport clamping, and displayed pixels

mod complete;
mod document;
mod export;
mod input;
mod mouse;
#[cfg(test)]
mod tests;
mod view;

pub(crate) use complete::LoadedDocument;

use crate::{
    brush::{Brush, BrushRow},
    cells::{Glyphs, View},
    document::Document,
    export::{Export, MassExport},
    grid::GridCache,
    life::Life,
    modal::{Ctx, Effect, ExportDraft, Modal},
    settings::{GROUP_LENS, Setting, Settings},
    store::{Library, Loaded},
    viewport::{CELL_ASPECT, Viewport},
};
use document::{OpenRequest, SavedState, SessionSave};
use image::RgbaImage;
use mouse::{Drag, LayerDrag, Painting};
use ratatui::layout::Rect;
use rthid_dither::{dither::PaletteColor, mass::MassOptions};
use rthid_io::{
    dir::Entry,
    io::{Done, Job},
};
use rthid_widgets::{Confirm, ListPicker, Outline, Row};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use view::ViewportBasis;

/// Region receiving navigation and editing keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// Image navigation and painting.
    Preview,
    /// Grouped image settings.
    Parameters,
    /// Independent brush controls.
    Brush,
    /// Document layers in display order.
    Layers,
}

impl Focus {
    fn cycle(self, backwards: bool) -> Self {
        match (self, backwards) {
            (Self::Preview, false) | (Self::Brush, true) => Self::Parameters,
            (Self::Parameters, false) | (Self::Layers, true) => Self::Brush,
            (Self::Brush, false) | (Self::Preview, true) => Self::Layers,
            (Self::Layers, false) | (Self::Parameters, true) => Self::Preview,
        }
    }
}

enum Source {
    Export(PathBuf),
    Other,
}

struct Notice {
    source: Source,
    text: String,
}

impl Notice {
    fn matches_export(&self, path: &Path) -> bool {
        matches!(&self.source, Source::Export(dest) if dest == path)
    }
}

/// All interactive state: settings, focus, preview viewport, grid caches and
/// optional companion exports.
pub struct App {
    export: Option<Export>,
    mass_export: Option<MassExport>,
    source_path: Option<PathBuf>,
    original: Option<Arc<RgbaImage>>,
    original_path: Option<PathBuf>,
    /// Directory used when saving the current editing session.
    pub(crate) session: Option<PathBuf>,
    saved: Option<SavedState>,
    saved_token: u64,
    save_uncertain: bool,
    saving: Vec<SessionSave>,
    pending_exports: Vec<(u64, PathBuf)>,
    notice: Option<Notice>,
    outbox: Vec<(Job, u64)>,
    open_request: Option<OpenRequest>,
    // Last value handed out as a dialog generation or job token.
    // Zero tags requests without a dialog.
    last_token: u64,
    /// Active dialog, which receives input before global bindings.
    pub modal: Option<Modal>,
    /// Whether the key reference is capturing input.
    pub(crate) keys_open: bool,
    /// Whether the key reference includes every region.
    pub(crate) keys_all: bool,
    /// Retained row offset in the current key reference.
    pub(crate) keys_scroll: u16,
    /// Glyph set for sampled Dithered cells and the minimap.
    pub glyphs: Glyphs,
    /// Preview zoom, minimap and dot origin.
    pub viewport: Viewport,
    /// Terminal cell height divided by its width.
    cell_aspect: f64,
    /// Composition placement that the stored viewport coordinates reference.
    viewport_basis: ViewportBasis,
    /// Preview area used by settings edits between draws.
    preview_area: Rect,
    /// Region receiving local keys.
    pub focus: Focus,
    last_drag: Option<Drag>,
    layer_drag: Option<LayerDrag>,
    stroke: Option<Painting>,
    /// Current source pixel brush controls, independent of history.
    pub(crate) brush: Brush,
    /// Whether left preview drags paint exposure.
    pub(crate) brush_on: bool,
    /// Whether the last synced preview has a visible minimap.
    minimap_visible: bool,
    /// Image processing caches.
    pub grid_cache: GridCache,
    /// Source exposure layers and their undo history.
    pub document: Document,
    /// Named configuration lists and their pending saves.
    pub library: Library,
    /// Editable dithering and tone parameters.
    pub settings: Settings,
    /// Collapsible parameter groups and their cursor.
    pub(crate) panel: Outline,
    /// Brush control selection.
    pub(crate) brush_picker: ListPicker,
    /// Document layer list selection.
    pub(crate) layers: ListPicker,
    /// Visible image layer.
    pub view: View,
    /// Easter egg Life animation on the dithered preview.
    pub(crate) life: Life,
    /// Layer restored when leaving Mass.
    pub(crate) mass_return: View,
    /// Whether the minimap shows the mass study instead of the main layer.
    pub(crate) mass_minimap: bool,
    /// Mass study analysis options.
    pub mass: MassOptions,
    /// Fixed tones for the mass study, or None to follow the active palette.
    pub mass_tones: Option<[PaletteColor; 4]>,
    /// Whether the event loop should exit.
    pub quit: bool,
}

impl App {
    /// Starts the editor with the validated companion destinations.
    pub fn with_exports(export: Option<Export>, mass_svg: Option<PathBuf>, loaded: Loaded) -> Self {
        Self {
            export,
            mass_export: mass_svg.map(MassExport::new),
            source_path: None,
            original: None,
            original_path: None,
            session: None,
            saved: None,
            saved_token: 0,
            save_uncertain: false,
            saving: Vec::new(),
            pending_exports: Vec::new(),
            glyphs: Glyphs::default(),
            viewport: Viewport::default(),
            cell_aspect: CELL_ASPECT,
            viewport_basis: None,
            preview_area: Rect::default(),
            focus: Focus::Parameters,
            last_drag: None,
            layer_drag: None,
            stroke: None,
            brush: Brush::default(),
            brush_on: false,
            minimap_visible: false,
            grid_cache: GridCache::default(),
            document: Document::new(0, 0),
            library: Library::new(loaded),
            notice: None,
            outbox: Vec::new(),
            open_request: None,
            last_token: 0,
            modal: None,
            keys_open: false,
            keys_all: false,
            keys_scroll: 0,
            settings: Settings::default(),
            panel: Outline::new(&GROUP_LENS),
            brush_picker: ListPicker::new(0),
            layers: ListPicker::new(0),
            view: View::Original,
            life: Life::default(),
            mass_return: View::Original,
            mass_minimap: true,
            mass: MassOptions::default(),
            mass_tones: None,
            quit: false,
        }
    }

    /// Returns the setting under the Parameters cursor.
    pub(crate) fn selected_setting(&self) -> Option<Setting> {
        match self.panel.selected(&GROUP_LENS) {
            Some(Row::Item(i)) => Setting::ALL.get(i).copied(),
            _ => None,
        }
    }

    /// Returns the control under the Brush cursor.
    pub(crate) fn selected_brush_row(&self) -> Option<BrushRow> {
        self.brush_picker
            .selected(BrushRow::ALL.len())
            .map(|index| BrushRow::ALL[index])
    }

    /// Returns the layer under the Layers cursor while that block is focused.
    pub(crate) fn focused_layer(&self) -> Option<usize> {
        (self.source_path().is_some() && self.focus == Focus::Layers)
            .then(|| self.layers.selected(self.document.layers().len()))
            .flatten()
            .and_then(|row| self.layer_index(row))
    }

    /// Whether G may start or stop the Life animation.
    pub(crate) fn can_toggle_life(&self) -> bool {
        self.view == View::Dithered && !self.brush_on
    }

    /// Whether a dialog or the key overlay covers the main screen.
    pub(crate) fn overlay_open(&self) -> bool {
        self.modal.is_some() || self.keys_open
    }

    /// Whether paint and paint history may change the target layer.
    pub(crate) fn can_paint(&self) -> bool {
        self.document
            .target()
            .is_none_or(|index| self.document.layers()[index].visible)
    }

    /// Path of the loaded source, if any.
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Loaded source size or a single pixel placeholder.
    pub(crate) fn source_size(&self) -> (u32, u32) {
        self.grid_cache
            .source
            .as_ref()
            .map_or((1, 1), |source| source.dimensions())
    }

    /// Supplies directory entries to the open dialog if it is still open.
    pub fn set_listing(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.route_listing(dir, entries);
        self.notice = None;
    }

    fn route_listing(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        if let Some(Modal::OpenFile(picker)) = &mut self.modal {
            picker.set_listing(dir, entries);
        }
    }

    /// Status text with loading and the current notice before persistent diagnostics.
    /// Fallbacks are card limits, visible mass errors, library diagnostics and export status.
    pub fn notice(&self) -> Option<&str> {
        self.open_request
            .as_ref()
            .map(|request| request.label.as_str())
            .or_else(|| self.notice.as_ref().map(|notice| notice.text.as_str()))
            .or_else(|| self.settings.dimensions(self.source_size()).err())
            .or_else(|| {
                (self.view == View::Mass || (self.mass_minimap && self.minimap_visible))
                    .then(|| self.grid_cache.mass_error().map(|(_, text)| text))
                    .flatten()
            })
            .or_else(|| self.library.notice())
            .or_else(|| self.export_status())
    }

    /// Reports a notice and returns whether the display changed.
    pub fn set_notice(&mut self, notice: String) -> bool {
        self.report_notice(Notice {
            source: Source::Other,
            text: notice,
        })
    }

    fn report_notice(&mut self, notice: Notice) -> bool {
        let changed = self.open_request.is_none() && self.notice() != Some(notice.text.as_str());
        self.notice = Some(notice);
        changed
    }

    /// Queues a save when edits arrived or the retry deadline passed.
    pub fn queue_save(&mut self, path: &Path, now: Instant) {
        let token = self.next_token();
        if let Some(job) = self.library.save_job(path, now, token) {
            self.outbox.push(job);
        }
    }

    /// Drains filesystem jobs for submission after sync, each with the tag its result echoes.
    pub fn take_jobs(&mut self) -> Vec<(Job, u64)> {
        std::mem::take(&mut self.outbox)
    }

    /// Applies a finished job and reports whether the display changed.
    pub fn complete(&mut self, done: Done) -> bool {
        complete::Completion::from(done).apply(self)
    }

    /// Queues the final export including changes received with quit.
    pub fn finish(&mut self) {
        self.refresh(false);
    }

    /// Borrows the preview and saved entries needed by dialogs.
    pub fn modal_ctx(&self) -> Ctx<'_> {
        Ctx {
            palettes: &self.library.palettes,
            templates: &self.library.templates,
            settings: &self.settings,
            view: self.view,
        }
    }

    fn next_token(&mut self) -> u64 {
        self.last_token += 1;
        self.last_token
    }

    // Generation of the open file dialog, if one is open.
    fn dialog(&self) -> Option<u64> {
        match &self.modal {
            Some(Modal::OpenFile(picker)) => Some(picker.generation),
            _ => None,
        }
    }

    fn open_dialog(&mut self, start: PathBuf) {
        let generation = self.next_token();
        self.show_modal(Modal::open_file(start, generation));
    }

    fn show_modal(&mut self, modal: Modal) {
        self.keys_open = false;
        self.modal = Some(modal);
        self.last_drag = None;
    }

    fn confirm(&mut self, question: Confirm, effect: Effect) {
        let back = self.modal.take().map(Box::new);
        self.show_modal(Modal::Confirm {
            question,
            action: Some(Box::new(effect)),
            back,
        });
    }

    fn is_export_picker(&self) -> bool {
        matches!(&self.modal, Some(Modal::OpenFile(picker)) if picker.export.is_some())
    }

    fn export_draft_mut(&mut self) -> Option<&mut ExportDraft> {
        match &mut self.modal {
            Some(Modal::OpenFile(picker)) => picker.export.as_mut(),
            _ => None,
        }
    }

    /// Builds a test editor with an optional startup image.
    #[cfg(test)]
    pub fn new(
        source: Option<(PathBuf, RgbaImage)>,
        preview_png: Option<PathBuf>,
        mass_svg: Option<PathBuf>,
        dpi: Option<u32>,
        loaded: Loaded,
    ) -> Self {
        let export = preview_png
            .map(|path| Export::new(path, source.as_ref().map(|(p, _)| p.as_path()), dpi));
        let mut app = Self::with_exports(export, mass_svg, loaded);
        if let Some((path, image)) = source {
            app.open_image(path, image, None);
        }
        app
    }

    /// Builds an app with built-ins and no configuration diagnostics for tests.
    #[cfg(test)]
    pub fn builtin(source: RgbaImage, preview_png: Option<PathBuf>) -> Self {
        Self::new(
            Some((PathBuf::from("test.png"), source)),
            preview_png,
            None,
            None,
            Loaded::default(),
        )
    }

    /// Builds a scrollable image with the minimap hidden for drag tests.
    #[cfg(test)]
    pub(crate) fn drag_fixture() -> Self {
        let mut app = Self::builtin(RgbaImage::new(120, 120), None);
        app.settings = Settings::for_pixels(120, 120);
        app.refresh(false);
        app.viewport.zoom = crate::viewport::Zoom::In(1);
        app.viewport.hide_minimap = true;
        app
    }

    /// Sends a mouse event at a cell using the supplied preview geometry.
    #[cfg(test)]
    pub(crate) fn mouse_at(
        &mut self,
        kind: ratatui::crossterm::event::MouseEventKind,
        column: u16,
        row: u16,
        geometry: &crate::viewport::PreviewGeometry,
        screen: Rect,
    ) -> bool {
        let layout = crate::ui::layout(screen, self.document.layers().len());
        self.handle_mouse(mouse::mouse_event(kind, column, row), geometry, &layout)
    }

    /// Builds an app without an image for tests.
    #[cfg(test)]
    pub fn empty() -> Self {
        Self::new(None, None, None, None, Loaded::default())
    }
}
