//! Interactive state and the key and mouse handling that changes it.

use crate::{
    Format,
    brush::{Brush, BrushRow, Stroke},
    cells::{Glyphs, Pixels, View},
    document::{Document, ExposureMap, Revision},
    export::{self, Export, MassExport},
    grid::GridCache,
    life::{Life, Preview},
    modal::{Ctx, Effect, ExportDraft, Modal, Next, Step},
    print::Placement,
    session::{self, Session, ViewState},
    settings::{GROUP_LENS, Setting, Settings, Template},
    store::{Change, Library, Loaded},
    viewport::{CELL_ASPECT, PreviewGeometry, Viewport, Zoom},
};
use image::RgbaImage;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rthid_dither::{
    dither::PaletteColor,
    mass::{self, MassOptions},
};
use rthid_io::{
    dir::{Entry, Listing},
    io::{Cause as IoCause, Done, IoError, Job, Op as IoOp, Opened, Outcome as IoOutcome, Updated},
};
use rthid_widgets::{Confirm, ListPicker, Outcome, Outline, Row};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, PartialEq)]
struct SavedState {
    revision: Revision,
    settings: Settings,
    view: ViewState,
    selected: Option<usize>,
}

struct SessionSave {
    token: u64,
    document: u64,
    dir: PathBuf,
    state: SavedState,
    superseded: bool,
}

struct OpenRequest {
    state: SavedState,
    /// Tag the result echoes, unique to this request.
    token: u64,
    /// Generation of the dialog that asked, if any.
    dialog: Option<u64>,
    /// Status label shown until this request finishes.
    label: String,
}

#[derive(Clone, Copy)]
struct Drag {
    point: (u16, u16),
    origin: (u32, u32),
    moved: bool,
    minimap: bool,
}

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

struct Painting {
    stroke: Stroke,
    index: usize,
    before: ExposureMap,
}

#[derive(Clone, Copy)]
struct LayerDrag {
    index: usize,
    moved: bool,
    toggle: bool,
}

enum Source {
    Export(PathBuf),
    Other,
}

enum PreviewKey {
    ToggleOriginal,
    ToggleMass,
    ToggleLife,
    ToggleMinimap,
    ToggleMinimapMass,
    Zoom(Zoom),
    Pan(i64, i64),
}

struct Notice {
    source: Source,
    text: String,
}

impl Notice {
    fn matches_export(&self, path: &Path, status: Option<&str>) -> bool {
        matches!(&self.source, Source::Export(dest) if dest == path)
            && status == Some(self.text.as_str())
    }
}

fn io_notice(error: &IoError) -> String {
    let prefix = match error.op {
        IoOp::Decode | IoOp::List => "open",
        IoOp::Encode => "PNG",
        IoOp::Save => "save",
    };
    match &error.cause {
        IoCause::Stopped => format!("{}: {}: {}", error.op, error.cause, error.path.display()),
        IoCause::IsSource(path) => format!(
            "open: source image cannot be overwritten: {}",
            path.display()
        ),
        // Session errors already end with their most specific path.
        IoCause::Io(cause) if session::error_has_path(cause) => format!("{prefix}: {cause}"),
        cause => format!("{prefix}: {cause}: {}", error.path.display()),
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
    /// Current image settings.
    pub settings: Settings,
    /// Parameter selection and retained scroll offset.
    pub panel: Outline,
    /// Brush selection and retained scroll offset.
    pub brush_picker: ListPicker,
    /// Layer selection in display order and retained scroll offset.
    pub layers: ListPicker,
    /// Selected view, initially Original.
    pub view: View,
    /// Easter egg animation over the Dithered preview, toggled by G.
    pub(crate) life: Life,
    /// View that `a` returns to from the mass study.
    pub mass_return: View,
    /// Whether the minimap shows the mass study instead of the main view.
    pub mass_minimap: bool,
    /// Geometry controls for the mass study.
    pub mass: MassOptions,
    /// Fixed mass study tones, or None to follow the dither palette.
    pub mass_tones: Option<[PaletteColor; 4]>,
    /// Whether the event loop should exit.
    pub quit: bool,
}

impl App {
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

    /// Maps a display row to a document index, with the top layer first.
    pub(crate) fn layer_index(&self, row: usize) -> Option<usize> {
        self.document.layers().len().checked_sub(row + 1)
    }

    fn select_layer_row(&mut self, index: usize) {
        self.layers.select(self.document.layers().len() - 1 - index);
    }

    fn select_layer(&mut self, index: usize, toggle: bool) {
        let selected = if toggle && self.document.selected() == Some(index) {
            None
        } else {
            Some(index)
        };
        self.document.select(selected);
        self.select_layer_row(index);
    }

    fn toggle_layer(&mut self, index: usize) {
        let visible = !self.document.layers()[index].visible;
        self.document.set_visible(index, visible);
        self.select_layer_row(index);
    }

    fn layer_history(&mut self, redo: bool) {
        if self.source_path().is_none() {
            return;
        }
        let row = self
            .layers
            .selected(self.document.layers().len())
            .unwrap_or(0);
        if !self.can_paint() {
            self.set_notice("target layer is hidden".into());
            self.layers.select(row);
            return;
        }
        let action = if redo { "redo" } else { "undo" };
        let target = self.document.target();
        let changed = target.is_some_and(|index| {
            if redo {
                self.document.redo(index)
            } else {
                self.document.undo(index)
            }
        });
        let prefix = target.map_or_else(String::new, |index| {
            format!("{}: ", self.document.layers()[index].name)
        });
        self.set_notice(format!(
            "{prefix}{}{action}",
            if changed { "" } else { "nothing to " }
        ));
        self.layers.select(row);
    }

    fn handle_layer_key(&mut self, code: KeyCode) -> bool {
        if self.source_path().is_none() {
            return false;
        }
        match code {
            KeyCode::Char('n') => {
                self.document.add_layer(self.document.next_layer_name());
                self.layers.invalidate();
                self.layers.select(0);
            }
            KeyCode::Char('u' | 'U') => {
                self.layer_history(code == KeyCode::Char('U'));
            }
            _ => {
                let Some(index) = self.focused_layer() else {
                    return false;
                };
                match code {
                    KeyCode::Enter => self.select_layer(index, true),
                    KeyCode::Char('v') => self.toggle_layer(index),
                    KeyCode::Char('x') => {
                        self.confirm(
                            Confirm::new(format!("Delete {}?", self.document.layers()[index].name))
                                .detail("Its brush strokes and their undo history are lost.")
                                .yes_label("delete"),
                            Effect::RemoveLayer { index },
                        );
                    }
                    KeyCode::Char('[' | ']') => {
                        let to = if code == KeyCode::Char('[') {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(self.document.layers().len() - 1)
                        };
                        if to != index {
                            self.document.move_layer(index, to);
                            self.layers.invalidate();
                            self.select_layer_row(to);
                        }
                    }
                    _ => return false,
                }
            }
        }
        true
    }

    /// Whether the visible minimap uses mass study pixels.
    pub(crate) fn mass_inset_shown(&self, geometry: &PreviewGeometry) -> bool {
        self.mass_minimap && self.mass_map_available(geometry)
    }

    /// Whether the current view can show a separate mass minimap.
    pub(crate) fn mass_map_available(&self, geometry: &PreviewGeometry) -> bool {
        geometry.minimap.is_some() && self.view != View::Mass
    }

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
        app.viewport.zoom = Zoom::In(1);
        app.viewport.hide_minimap = true;
        app
    }

    /// Sends a mouse event at a cell using the supplied preview geometry.
    #[cfg(test)]
    pub(crate) fn mouse_at(
        &mut self,
        kind: MouseEventKind,
        column: u16,
        row: u16,
        geometry: &PreviewGeometry,
        screen: Rect,
    ) -> bool {
        let layout = crate::ui::layout(screen, self.document.layers().len());
        self.handle_mouse(mouse_event(kind, column, row), geometry, &layout)
    }

    /// Builds an app without an image for tests.
    #[cfg(test)]
    pub fn empty() -> Self {
        Self::new(None, None, None, None, Loaded::default())
    }

    /// Path of the loaded source, if any.
    pub fn source_path(&self) -> Option<&std::path::Path> {
        self.source_path.as_deref()
    }

    /// Loaded source size or a single pixel placeholder.
    pub(crate) fn source_size(&self) -> (u32, u32) {
        self.grid_cache
            .source
            .as_ref()
            .map_or((1, 1), |source| source.dimensions())
    }

    /// Replaces the source and resets image composition and preview navigation.
    pub fn open_image(
        &mut self,
        path: PathBuf,
        image: RgbaImage,
        original: Option<Arc<RgbaImage>>,
    ) {
        self.original_path = Some(path.clone());
        self.set_image(path, image.into(), original);
        self.refresh(false);
        self.record_saved();
    }

    fn set_image(
        &mut self,
        path: PathBuf,
        image: Arc<RgbaImage>,
        original: Option<Arc<RgbaImage>>,
    ) {
        if let Some(original) = self.modal.as_ref().and_then(Modal::editor_original) {
            self.settings = original.clone();
        }
        if matches!(&self.modal, Some(Modal::Editor(_) | Modal::Confirm { .. }))
            || self.is_export_picker()
        {
            self.modal = None;
            self.set_notice("dialog closed: another document was opened".into());
        }
        let row = self
            .layers
            .selected(self.document.layers().len())
            .unwrap_or(0);
        self.layer_drag = None;
        self.stroke = None;
        self.saved_token = 0;
        self.save_uncertain = false;
        self.source_path = Some(path);
        self.session = None;
        self.document = Document::new(image.width(), image.height());
        self.layers.invalidate();
        self.layers.select(row);
        self.grid_cache.set_source(image);
        self.original = original;
        self.viewport = Viewport::default();
        self.last_drag = None;
        self.settings.reset_composition();
        self.viewport_basis = self.current_viewport_basis();
        self.view = View::Original;
        self.mass_return = View::Original;
    }

    fn current_state(&self) -> SavedState {
        SavedState {
            revision: self.document.revision(),
            settings: self.settings.clone(),
            view: ViewState::capture(self),
            selected: self.document.selected(),
        }
    }

    /// Records the current document as the initial saved state.
    pub(crate) fn record_saved(&mut self) {
        self.saved = Some(self.current_state());
    }

    /// Whether document, processing or preview state differs from the last saved snapshot.
    pub(crate) fn modified(&self) -> bool {
        let current = std::cell::LazyCell::new(|| self.current_state());
        self.source_path.is_some()
            && (self.save_uncertain
                || self
                    .saving
                    .iter()
                    .any(|save| save.document == self.document.id() && save.state != *current)
                || self.saved.as_ref().is_some_and(|saved| *saved != *current))
    }

    /// Replaces source, settings and layers with a validated session and fresh history.
    pub(crate) fn open_session(
        &mut self,
        dir: PathBuf,
        (session, original): session::LoadedSession,
    ) {
        let row = self
            .layers
            .selected(self.document.layers().len())
            .unwrap_or(0);
        self.set_image(session.source_path, session.source, original);
        self.original_path = session.original_path;
        self.document = session.document;
        self.layers.select(row);
        self.settings = session.settings;
        session.view.restore(self);
        self.viewport_basis = self.current_viewport_basis();
        self.session = Some(dir);
        self.refresh(false);
        self.record_saved();
    }

    fn confirm(&mut self, question: Confirm, effect: Effect) {
        let back = self.modal.take().map(Box::new);
        self.show_modal(Modal::Confirm {
            question,
            action: Some(Box::new(effect)),
            back,
        });
    }

    fn request_session_save(&mut self) {
        let Some(source) = self.source_path() else {
            return;
        };
        let dir = self
            .session
            .clone()
            .unwrap_or_else(|| session::default_path(source));
        if session::nested(&dir) {
            self.set_notice("cannot save a session inside a session folder".into());
            return;
        }
        let own_pending = self
            .saving
            .iter()
            .any(|save| save.dir == dir && save.document == self.document.id());
        if !own_pending && dir.exists() && !session::is_saveable(&dir) {
            self.set_notice(format!("save: not a session directory: {}", dir.display()));
        } else if !own_pending
            && self.session.is_none()
            && dir.exists()
            && std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_some())
        {
            let detail = if session::is_session(&dir) {
                "The existing session will be replaced."
            } else {
                "Files from an earlier save will be replaced."
            };
            self.confirm(
                Confirm::new(format!(
                    "Overwrite {}?",
                    dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy()
                ))
                .detail(detail)
                .yes_label("overwrite"),
                Effect::SaveSession { dir },
            );
        } else {
            self.save_session(dir);
        }
    }

    fn save_session(&mut self, dir: PathBuf) {
        let Some(source) = self.grid_cache.source.clone() else {
            return;
        };
        let token = self.next_token();
        // IO reports only the newest save per directory, so older entries never complete.
        let superseded = self.saving.iter().any(|save| save.dir == dir);
        self.saving.retain(|save| save.dir != dir);
        self.saving.push(SessionSave {
            token,
            document: self.document.id(),
            dir: dir.clone(),
            state: self.current_state(),
            superseded,
        });
        self.set_notice(format!(
            "saving {}",
            dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy()
        ));
        let snapshot = Session {
            source_path: self.source_path.clone().unwrap(),
            original_path: self.original_path.clone(),
            source,
            document: self.document.clone(),
            settings: self.settings.clone(),
            view: ViewState::capture(self),
        };
        let protect = self.protected_exports();
        self.outbox.push((
            Job::Save {
                dir,
                write: Box::new(move |dir| {
                    session::check_exports(dir, &protect)?;
                    session::write(dir, snapshot)
                }),
            },
            token,
        ));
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
        match done.outcome {
            IoOutcome::Opened(_) | IoOutcome::Loaded(_) => {
                self.complete_open(done.tag, done.outcome)
            }
            IoOutcome::Listed(result) => self.complete_list(done.tag, result),
            IoOutcome::Saved(result) => self.complete_save(done.tag, result),
            IoOutcome::Exported(result) => self.complete_export(done.tag, result),
            IoOutcome::Updated(result) => self.complete_update(done.tag, result),
        }
    }

    fn complete_open(&mut self, tag: u64, outcome: IoOutcome) -> bool {
        let Some(request) = self.open_request.take_if(|request| request.token == tag) else {
            return false;
        };
        match outcome {
            outcome @ (IoOutcome::Loaded(Ok(_)) | IoOutcome::Opened(Ok(Opened::Image { .. }))) => {
                if request.dialog.is_some() && request.dialog == self.dialog() {
                    self.modal = None;
                }
                if request.state != self.current_state() {
                    self.confirm(
                        Confirm::new("Discard unsaved changes?")
                            .detail("Edits made while loading will be lost.")
                            .yes_label("discard changes"),
                        Effect::OpenLoaded(Box::new(outcome)),
                    );
                } else {
                    self.replace_open(outcome);
                }
            }
            IoOutcome::Opened(Ok(Opened::Dir(listing))) => {
                if request.dialog.is_none() && self.modal.is_none() {
                    self.open_dialog(listing.dir.clone());
                }
                // Opens without a dialog fill whichever dialog is open.
                let routed = self
                    .dialog()
                    .is_some_and(|current| request.dialog.is_none_or(|gen_id| gen_id == current));
                if routed {
                    self.route_listing(listing.dir, listing.entries);
                }
            }
            IoOutcome::Opened(Err(error)) | IoOutcome::Loaded(Err(error)) => {
                self.set_notice(io_notice(&error));
            }
            _ => unreachable!("only open and load outcomes reach complete_open"),
        }
        true
    }

    fn complete_list(&mut self, tag: u64, result: Result<Listing, IoError>) -> bool {
        if self.dialog() != Some(tag) {
            return false;
        }
        match result {
            Ok(listing) => {
                self.set_listing(listing.dir, listing.entries);
                true
            }
            Err(error) => {
                if let Some(draft) = self.export_draft_mut() {
                    draft.requested_dir = None;
                }
                self.set_notice(io_notice(&error))
            }
        }
    }

    fn complete_save(&mut self, tag: u64, result: Result<PathBuf, IoError>) -> bool {
        let Some(index) = self.saving.iter().position(|save| save.token == tag) else {
            return false;
        };
        let save = self.saving.remove(index);
        match result {
            Ok(dir) if self.document.id() == save.document && save.token > self.saved_token => {
                self.saved_token = save.token;
                self.save_uncertain = false;
                self.session = Some(dir.clone());
                self.saved = Some(save.state);
                let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
                self.set_notice(format!("saved {name}"));
                true
            }
            Ok(_) => false,
            Err(error) => {
                if save.superseded && self.document.id() == save.document {
                    self.save_uncertain = true;
                }
                self.set_notice(io_notice(&error));
                true
            }
        }
    }

    fn complete_update(&mut self, tag: u64, result: Result<Updated, IoError>) -> bool {
        let Some(()) = self.library.complete(tag, result, Instant::now()) else {
            return false;
        };
        // A failure or a newly blocked save shows through the persistent fallback.
        if self.library.notice().is_some() {
            self.notice = None;
        }
        true
    }

    fn complete_export(&mut self, tag: u64, result: Result<PathBuf, IoError>) -> bool {
        if let Ok(path) = &result {
            self.refresh_export_picker(path);
        }
        if tag != export::COMPANION_TAG {
            return self.set_notice(match result {
                Ok(path) => format!("exported {}", path.display()),
                Err(error) => format!("export: {}: {}", error.cause, error.path.display()),
            });
        }
        self.complete_companion_export(result)
    }

    fn complete_companion_export(&mut self, result: Result<PathBuf, IoError>) -> bool {
        let path = result
            .as_ref()
            .map_or_else(|error| &error.path, |path| path);
        if self
            .export
            .as_ref()
            .is_some_and(|png| png.path() != path && png.paths().contains(path))
        {
            return false;
        }
        let mut changed = false;
        let mut export_error = None;
        let png = self.export.as_mut().map(Export::state_mut);
        let mass = self.mass_export.as_mut().map(MassExport::state_mut);
        for state in png
            .into_iter()
            .chain(mass)
            .filter(|state| state.path() == path)
        {
            if result.is_ok()
                && self
                    .notice
                    .as_ref()
                    .is_some_and(|notice| notice.matches_export(path, state.status()))
            {
                self.notice = None;
                changed = true;
            }
            changed |= state.complete(result.as_ref().map(|_| ()));
            export_error = state.status().map(ToOwned::to_owned);
        }
        if let Err(error) = result {
            let text = export_error.unwrap_or_else(|| io_notice(&error));
            changed |= self.report_notice(Notice {
                source: Source::Export(error.path),
                text,
            });
        }
        changed
    }

    fn refresh_export_picker(&mut self, path: &Path) {
        let Some(Modal::OpenFile(picker)) = &self.modal else {
            return;
        };
        let Some(draft) = &picker.export else { return };
        let dir = draft.requested_dir.as_deref().unwrap_or(&picker.dir);
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if crate::same_path(dir, parent) {
            self.request_list(dir.to_owned());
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

    /// Queues an image load and shows its file name while loading.
    pub fn request_open(&mut self, path: PathBuf, dir: Option<PathBuf>) {
        let resolved = rthid_io::path::resolve_entered(&path, dir.as_deref());
        if self.modified() && !(resolved.is_dir() && !session::is_session(&resolved)) {
            self.confirm(
                Confirm::new("Discard unsaved changes?")
                    .detail("Edits since the last Ctrl+S will be lost.")
                    .yes_label("discard changes"),
                Effect::OpenConfirmed(path, dir),
            );
        } else {
            self.start_open(path, dir);
        }
    }

    fn replace_open(&mut self, outcome: IoOutcome) {
        match outcome {
            IoOutcome::Loaded(Ok(output)) => match output.downcast::<session::LoadedSession>() {
                Ok((path, session)) => self.open_session(path, session),
                Err(error) => {
                    self.set_notice(io_notice(&error));
                }
            },
            IoOutcome::Opened(Ok(Opened::Image {
                path,
                image,
                original,
            })) => self.open_image(path, image, original),
            _ => unreachable!("only successful document loads can be accepted"),
        }
    }

    fn protected_exports(&self) -> Vec<PathBuf> {
        self.export
            .as_ref()
            .into_iter()
            .flat_map(|export| export.paths().iter().cloned())
            .chain(
                self.mass_export
                    .as_ref()
                    .map(|export| export.path().to_path_buf()),
            )
            .collect()
    }

    fn start_open(&mut self, path: PathBuf, dir: Option<PathBuf>) {
        let resolved = rthid_io::path::resolve_entered(&path, dir.as_deref());
        let routed = session::route(&resolved);
        let display = routed.as_ref().unwrap_or(&resolved);
        let token = self.next_token();
        self.open_request = Some(OpenRequest {
            state: self.current_state(),
            token,
            dialog: self.dialog(),
            label: format!(
                "Loading {}",
                display
                    .file_name()
                    .unwrap_or(resolved.as_os_str())
                    .to_string_lossy()
            ),
        });
        self.notice = None;
        let protect = self.protected_exports();
        let job = if let Some(resolved) = routed {
            Job::load(resolved, move |dir| session::load(dir, &protect))
        } else {
            Job::Open { path, dir, protect }
        };
        self.outbox.push((job, token));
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

    fn request_list(&mut self, path: PathBuf) {
        let tag = self.dialog().unwrap_or(0);
        let job = if let Some(draft) = self.export_draft_mut() {
            draft.requested_dir = Some(path.clone());
            Job::ListExports(path)
        } else {
            Job::List(path)
        };
        self.outbox.push((job, tag));
    }

    /// Inserts pasted text into the active field or requests a dropped image.
    pub fn handle_paste(&mut self, text: &str) {
        self.end_layer_drag();
        self.end_stroke();
        self.keys_open = false;
        if let Some(modal) = &mut self.modal {
            modal.paste(text);
        } else if let Some(path) = rthid_io::paste::dropped_path(text) {
            self.request_open(path, None);
        }
    }

    /// Card grid dimensions, known before the next cache refresh.
    pub fn grid_size(&self) -> (u32, u32) {
        self.grid_cache
            .placement(&self.settings)
            .map_or((0, 0), |p| (p.width, p.height))
    }

    /// Rebuilds the grid and requested preview pixels, sends a new dither to the
    /// companion PNG and clamps the viewport to the preview area. Call before each draw.
    /// Returns whether the grid, dither or mass study was rebuilt.
    pub fn sync(&mut self, preview: Rect) -> bool {
        let versions = |cache: &GridCache| {
            (
                cache.grid.version(),
                cache.dithered.version(),
                cache.mass_version(),
                cache.screen.version(),
            )
        };
        let before = versions(&self.grid_cache);
        self.preview_area = preview;
        self.resize_viewports(preview);
        let inset_mass = self.mass_minimap && self.geometry(preview).minimap.is_some();
        self.refresh(inset_mass);
        self.clamp_viewport(preview);
        let geometry = self.geometry(preview);
        self.minimap_visible = geometry.minimap.is_some();
        let version = self.grid_cache.dithered.version();
        let dither = self
            .grid_cache
            .dithered()
            .map(|dither| (dither.as_slice(), version));
        self.life.sync(Preview {
            dithered: self.view == View::Dithered,
            painting: self.brush_on,
            covered: self.overlay_open(),
            dither,
            paper: (self.settings.palette.colors().len() - 1) as u8,
            glyphs: self.glyphs,
            geometry,
        });
        before != versions(&self.grid_cache)
    }

    /// Coordinates shared by preview input and rendering.
    pub fn geometry(&self, area: Rect) -> PreviewGeometry {
        crate::viewport::geometry(&self.viewport, self.grid_size(), area, self.cell_aspect)
    }

    /// Uses the detected terminal font dimensions for preview geometry.
    pub(crate) fn set_cell_aspect(&mut self, cell_aspect: f64) {
        self.cell_aspect = cell_aspect;
    }

    /// Keeps the viewport within the current grid and preview area.
    pub fn clamp_viewport(&mut self, area: Rect) {
        if !self.grid_cache.has_source() {
            return;
        }
        self.preview_area = area;
        let (w, h) = self.grid_size();
        self.resize_viewports(area);
        let aspect = self.cell_aspect;
        // Snapshots share the live clamp so a resize (or a grid-shrinking edit) never dirties.
        for viewport in self.viewports_mut() {
            viewport.clamp(w, h, area, aspect);
        }
    }

    /// Snapshots use live-grid coordinates so reverted edits compare clean. A save job
    /// has already captured its manifest, so disk keeps the integer viewport from save time.
    fn viewports_mut(&mut self) -> impl Iterator<Item = &mut Viewport> {
        std::iter::once(&mut self.viewport)
            .chain(self.saved.iter_mut().map(|saved| &mut saved.view.viewport))
            .chain(
                self.saving
                    .iter_mut()
                    .map(|save| &mut save.state.view.viewport),
            )
            .chain(
                self.open_request
                    .iter_mut()
                    .map(|request| &mut request.state.view.viewport),
            )
    }

    fn current_viewport_basis(&self) -> ViewportBasis {
        self.grid_cache.placement(&self.settings)
    }

    fn resize_viewports(&mut self, area: Rect) {
        let old = self.viewport_basis;
        let new = self.current_viewport_basis();
        self.viewport_basis = new;
        // Only grid size, rotation and flip move stored coordinates; composition pan and zoom do not.
        let key = |basis: ViewportBasis| basis.map(|p| ((p.width, p.height), p.rotation, p.flip));
        if key(old) == key(new) {
            return;
        }
        self.last_drag = None;
        // An empty grid has no viewport position to carry over.
        let (Some(old), Some(new)) = (old, new) else {
            return;
        };
        let aspect = self.cell_aspect;
        let source = self.source_size();
        for viewport in self.viewports_mut() {
            viewport.resize_grid(
                (old.width, old.height),
                (new.width, new.height),
                area,
                aspect,
                |point| remap_center(point, old, new, source),
            );
        }
    }

    fn mass_colors(&self) -> [PaletteColor; 4] {
        self.mass_tones
            .unwrap_or_else(|| mass::tones_from_palette(self.settings.palette.colors(), &self.mass))
    }

    fn refresh(&mut self, inset_mass: bool) {
        let need_dither = self.view == View::Dithered || self.has_export();
        let need_mass = self.view == View::Mass || inset_mass || self.mass_export.is_some();
        let tones = need_mass.then(|| self.mass_colors());
        self.grid_cache.refresh(
            &self.document,
            &self.settings,
            need_dither,
            &self.mass,
            tones.as_ref(),
        );
        if let Some(export) = &mut self.export
            && export.select_card(self.settings.card)
            && self.notice.as_ref().is_some_and(|notice| matches!(&notice.source, Source::Export(path) if export.paths().contains(path)))
        {
            self.notice = None;
        }
        if let Some(placement) = self.grid_cache.placement(&self.settings)
            && let Some(export) = &mut self.export
            && let Some(job) = export.sync(
                &self.grid_cache,
                &self.document,
                &self.settings,
                placement,
                self.original.clone(),
            )
        {
            self.outbox.push((job, export::COMPANION_TAG));
        }
        if let (Some(export), Some(tones)) = (&mut self.mass_export, tones) {
            let version = self.grid_cache.mass_version();
            if let (Some(preview), Some(geometry)) =
                (self.grid_cache.grid(), self.grid_cache.mass_geometry())
            {
                if let Some(job) = export.sync(
                    version,
                    preview,
                    geometry,
                    tones.map(|tone| tone.rgb),
                    &self.mass,
                ) {
                    self.outbox.push((job, export::COMPANION_TAG));
                }
            } else if let Some((_, error)) = self.grid_cache.mass_error() {
                export.fail(version, error);
            }
        }
    }

    /// Whether companion PNG output needs every new dither while Original is shown.
    pub fn has_export(&self) -> bool {
        self.export.is_some()
    }

    /// Physical companion PNG resolution, when `--dpi` was given.
    pub fn export_dpi(&self) -> Option<u32> {
        self.export.as_ref().and_then(Export::dpi)
    }

    /// Latest companion export error for the status line, with PNG first.
    pub fn export_status(&self) -> Option<&str> {
        self.export
            .as_ref()
            .and_then(Export::status)
            .or_else(|| self.mass_export.as_ref().and_then(MassExport::status))
    }

    /// Selected preview pixels after sync, or None without a source.
    ///
    /// Panics if the selected processed view was never built.
    pub fn displayed(&self) -> Option<Pixels<'_>> {
        let grid = self.grid_cache.grid()?;
        Some(match self.view {
            View::Original => Pixels::Rgb {
                image: grid,
                version: self.grid_cache.grid_version(),
                view: View::Original,
            },
            View::Dithered if let Some(dots) = self.grid_cache.blurred() => Pixels::Blurred {
                dots,
                version: self.grid_cache.screen.version(),
            },
            View::Dithered => Pixels::Indexed {
                indices: self.grid_cache.dithered().expect("dithered grid"),
                palette: self.settings.palette.colors(),
            },
            View::Mass => Pixels::Rgb {
                image: self.grid_cache.mass().expect("mass grid"),
                version: self.grid_cache.mass_version(),
                view: View::Mass,
            },
        })
    }

    /// Minimap pixels after sync, or None without a source.
    pub fn inset(&self) -> Option<Pixels<'_>> {
        if self.mass_minimap
            && let Some(image) = self.grid_cache.mass()
        {
            return Some(Pixels::Rgb {
                image,
                version: self.grid_cache.mass_version(),
                view: View::Mass,
            });
        }
        self.displayed()
    }

    /// Queues the final export including changes received with quit.
    pub fn finish(&mut self) {
        self.refresh(false);
    }

    /// Returns the last companion export result, with PNG first.
    pub fn export_result(&self) -> std::io::Result<()> {
        self.export.as_ref().map_or(Ok(()), Export::result)?;
        self.mass_export.as_ref().map_or(Ok(()), MassExport::result)
    }

    /// Whether a left mouse drag has panned the preview.
    pub fn dragging(&self) -> bool {
        self.last_drag.is_some_and(|drag| drag.moved)
    }

    /// Ends a layer reorder when an unrelated terminal event arrives.
    ///
    /// Returns whether the drag moved a layer, which needs a redraw before the
    /// panel accepts clicks again.
    pub(crate) fn end_layer_drag(&mut self) -> bool {
        if !self.layer_drag.take().is_some_and(|drag| drag.moved) {
            return false;
        }
        // Drag hits follow row positions, so only later clicks see a stale layout.
        self.layers.invalidate();
        true
    }

    /// Ends the current exposure stroke before unrelated input changes its context.
    pub(crate) fn end_stroke(&mut self) {
        if let Some(painting) = self.stroke.take() {
            self.document.commit_stroke(painting.index, painting.before);
        }
    }

    fn source_point(
        &self,
        geometry: &PreviewGeometry,
        column: u16,
        row: u16,
    ) -> Option<(f64, f64)> {
        if geometry
            .minimap
            .is_some_and(|map| map.frame.contains((column, row).into()))
        {
            return None;
        }
        self.grid_cache
            .placement(&self.settings)?
            .source_point(geometry.dot_at(column, row)?, self.source_size())
    }

    fn start_stroke(&mut self, point: (f64, f64)) -> bool {
        if !self.can_paint() {
            self.set_notice("target layer is hidden".into());
            return true;
        }
        self.notice = None;
        if self.document.layers().is_empty() {
            self.document.add_layer(self.document.next_layer_name());
        }
        let index = self.document.target().expect("stroke target");
        let before = self.document.layers()[index].exposure.clone();
        let brush = self.brush;
        self.document.paint(index, |map| brush.dab(map, point));
        self.stroke = Some(Painting {
            stroke: Stroke::new(point, brush),
            index,
            before,
        });
        self.last_drag = None;
        true
    }

    /// Routes mouse input and reports whether the display needs redrawing.
    pub fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        geometry: &PreviewGeometry,
        layout: &crate::ui::Layout,
    ) -> bool {
        let mut ended = false;
        if mouse.kind != MouseEventKind::Drag(MouseButton::Left) {
            if mouse.kind == MouseEventKind::Up(MouseButton::Left)
                && let Some(drag) = self.layer_drag
                && !drag.moved
                && drag.toggle
            {
                self.select_layer(drag.index, true);
                ended = true;
            }
            self.end_stroke();
            let moved = self.end_layer_drag();
            if moved && mouse.kind != MouseEventKind::Up(MouseButton::Left) {
                // A lost release: handle this event too, and redraw for the reorder.
                self.handle_mouse(mouse, geometry, layout);
                return true;
            }
            ended |= moved;
        }
        if ended {
            return true;
        }
        let active_drag = self.layer_drag.take();
        let was_dragging = self.dragging();
        if self.keys_open {
            self.last_drag = None;
            return was_dragging;
        }
        if let Some(mut modal) = self.modal.take() {
            self.last_drag = None;
            let ctx = self.modal_ctx();
            let before = modal.selection(&ctx);
            let step = modal.handle_mouse(mouse, ctx);
            let changed = before != modal.selection(&self.modal_ctx())
                || step.effect.is_some()
                || !matches!(step.next, Next::Stay);
            self.modal = Some(modal);
            self.apply_step(step);
            return was_dragging || changed;
        }
        if let Some(mut stroke) = self.stroke.take() {
            let point = self.source_point(geometry, mouse.column, mouse.row);
            let brush = self.brush;
            let mut centers = Vec::new();
            stroke
                .stroke
                .advance(point, brush, |point| centers.push(point));
            let painted = !centers.is_empty();
            if painted {
                self.document.paint(stroke.index, |map| {
                    for point in centers {
                        brush.dab(map, point);
                    }
                });
            }
            self.stroke = Some(stroke);
            return painted;
        }
        let position = (mouse.column, mouse.row).into();
        let len = self.document.layers().len();
        let hit = self.layers.row_at(position, len);
        if let Some(mut drag) = active_drag {
            if let Some(to) = hit.and_then(|row| self.layer_index(row))
                && to != drag.index
            {
                self.document.move_layer(drag.index, to);
                drag.index = to;
                drag.moved = true;
                self.select_layer_row(to);
                self.layer_drag = Some(drag);
                return true;
            }
            self.layer_drag = Some(drag);
            return false;
        }
        if !geometry.area.contains(position) && !matches!(mouse.kind, MouseEventKind::Drag(_)) {
            for (area, focus) in [
                (layout.parameters, Focus::Parameters),
                (layout.brush, Focus::Brush),
                (layout.layers, Focus::Layers),
            ] {
                if !area.contains(position) {
                    continue;
                }
                self.last_drag = None;
                let interacting = matches!(
                    mouse.kind,
                    MouseEventKind::Down(MouseButton::Left)
                        | MouseEventKind::ScrollUp
                        | MouseEventKind::ScrollDown
                );
                let changed_focus = interacting && self.focus != focus;
                if interacting {
                    self.focus = focus;
                }
                let outcome = match focus {
                    Focus::Parameters => self.panel.handle_mouse(mouse, &GROUP_LENS),
                    Focus::Brush => self.brush_picker.handle_mouse(mouse, BrushRow::ALL.len()),
                    Focus::Layers => {
                        let before = self.layers.selected(len);
                        let outcome = self.layers.handle_mouse(mouse, len);
                        if outcome != Outcome::Ignored
                            && self.source_path().is_some()
                            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
                            && let Some(index) = hit.and_then(|row| self.layer_index(row))
                        {
                            // ui::layer_group draws the mark after ListPicker's two-column prefix.
                            if mouse.column == layout.layers.x + 3 {
                                self.toggle_layer(index);
                            } else {
                                if before != hit {
                                    self.select_layer(index, false);
                                }
                                self.layer_drag = Some(LayerDrag {
                                    index,
                                    moved: false,
                                    toggle: !changed_focus && before == hit,
                                });
                            }
                        }
                        outcome
                    }
                    Focus::Preview => unreachable!(),
                };
                let outcome = if changed_focus && matches!(outcome, Outcome::Submit(_)) {
                    Outcome::Consumed
                } else {
                    outcome
                };
                if focus == Focus::Parameters
                    && let Outcome::Submit(i) = outcome
                    && let Some(modal) = Modal::dropdown(Setting::ALL[i], &self.settings)
                {
                    self.show_modal(modal);
                }
                return was_dragging || changed_focus || outcome != Outcome::Ignored;
            }
        }
        if self.source_path().is_none() {
            self.last_drag = None;
            return was_dragging;
        }
        if self.brush_on {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(point) = self.source_point(geometry, mouse.column, mouse.row)
            {
                return self.start_stroke(point);
            }
            let minimap = geometry
                .minimap
                .is_some_and(|map| map.frame.contains((mouse.column, mouse.row).into()));
            if matches!(
                mouse.kind,
                MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left)
            ) && !minimap
                && !self.last_drag.is_some_and(|drag| drag.minimap)
            {
                self.last_drag = None;
                return false;
            }
        }
        let before = (self.viewport.x, self.viewport.y);
        let prev = self.last_drag.take();
        let point = (mouse.column, mouse.row);
        if !geometry.overflows() || !geometry.area.contains(point.into()) {
            self.last_drag = prev.filter(|drag| {
                drag.minimap
                    && geometry.overflows()
                    && matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left))
            });
            return was_dragging;
        }
        let (dx, dy) =
            geometry
                .zoom
                .dots_per_cell(geometry.grid, geometry.area, geometry.cell_aspect);
        let (sx, sy) = ((dx * 6.0).round() as i64, (dy * 6.0).round() as i64);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(minimap) = geometry.minimap
                    && minimap.map.contains(point.into())
                    && !(matches!(mouse.kind, MouseEventKind::Drag(_))
                        && prev.is_some_and(|drag| !drag.minimap))
                {
                    self.viewport.center_on_minimap(point, geometry);
                    self.last_drag = Some(Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: true,
                    });
                } else if matches!(mouse.kind, MouseEventKind::Down(_))
                    && geometry
                        .minimap
                        .is_some_and(|minimap| minimap.frame.contains(point.into()))
                {
                    return was_dragging;
                } else if matches!(mouse.kind, MouseEventKind::Drag(_))
                    && prev.is_some_and(|drag| drag.minimap)
                {
                    self.last_drag = prev;
                } else {
                    let mut drag = Drag {
                        point,
                        origin: geometry.origin,
                        moved: false,
                        minimap: false,
                    };
                    if matches!(mouse.kind, MouseEventKind::Drag(_))
                        && let Some(anchor) = prev
                    {
                        drag = anchor;
                        let (x, y) = drag.point;
                        let anchored = PreviewGeometry {
                            origin: drag.origin,
                            ..*geometry
                        };
                        let before = (self.viewport.x, self.viewport.y);
                        self.viewport.pan(
                            (f64::from(i32::from(x) - i32::from(mouse.column)) * dx).round() as i64,
                            (f64::from(i32::from(y) - i32::from(mouse.row)) * dy).round() as i64,
                            &anchored,
                        );
                        drag.moved |= before != (self.viewport.x, self.viewport.y);
                    }
                    self.last_drag = Some(drag);
                }
            }
            MouseEventKind::ScrollUp => self.viewport.pan(0, -sy, geometry),
            MouseEventKind::ScrollDown => self.viewport.pan(0, sy, geometry),
            // Trackpads send horizontal swipes as sideways scrolls.
            MouseEventKind::ScrollLeft => self.viewport.pan(-sx, 0, geometry),
            MouseEventKind::ScrollRight => self.viewport.pan(sx, 0, geometry),
            _ => {}
        }
        before != (self.viewport.x, self.viewport.y) || was_dragging != self.dragging()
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

    fn apply_step(&mut self, mut step: Step) {
        if matches!(self.modal, Some(Modal::Confirm { .. })) && step.effect.is_some() {
            match std::mem::replace(&mut step.next, Next::Stay) {
                Next::Stay => {}
                Next::Close => self.modal = None,
                Next::Replace(modal) => self.show_modal(modal),
            }
        }
        if let Some(effect) = step.effect {
            self.notice = None;
            if let Err(error) = self.apply(effect) {
                self.set_notice(error);
                return;
            }
        }
        match step.next {
            Next::Stay => {}
            Next::Close => self.modal = None,
            Next::Replace(modal) => self.show_modal(modal),
        }
    }

    /// Handles global zoom and focus keys, then preview panning or parameter edits.
    pub fn handle_key(&mut self, key: KeyEvent, geometry: &PreviewGeometry) {
        self.end_layer_drag();
        self.end_stroke();
        if key.kind == KeyEventKind::Release {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        self.notice = None;
        if self.keys_open {
            let max = crate::ui::key_help_scroll_max(self, geometry.area.height);
            self.keys_scroll = self.keys_scroll.min(max);
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                match key.code {
                    KeyCode::Esc => self.keys_open = false,
                    KeyCode::Char('?') => {
                        self.keys_all = !self.keys_all;
                        self.keys_scroll = 0;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.keys_scroll = self.keys_scroll.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.keys_scroll = self.keys_scroll.saturating_add(1).min(max);
                    }
                    _ => {}
                }
            }
            return;
        }
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('s') {
            if self.modal.is_none() {
                self.request_session_save();
            }
            return;
        }
        if key.modifiers == KeyModifiers::CONTROL && matches!(key.code, KeyCode::Char('z' | 'y')) {
            if self.modal.is_none() {
                self.layer_history(key.code == KeyCode::Char('y'));
            }
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        }
        if let Some(mut modal) = self.modal.take() {
            let step = modal.handle_key(key, self.modal_ctx());
            self.modal = Some(modal);
            self.apply_step(step);
            return;
        }
        if key.code == KeyCode::Char('?') {
            self.keys_open = true;
            self.keys_all = false;
            self.keys_scroll = 0;
            self.last_drag = None;
            return;
        }
        if matches!(key.code, KeyCode::Char('o' | 'E')) {
            let start = self
                .session
                .as_deref()
                .and_then(Path::parent)
                .or_else(|| self.source_path().and_then(Path::parent))
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf();
            if key.code == KeyCode::Char('E') {
                let Some(source) = self.session.as_ref().or(self.source_path.as_ref()).cloned()
                else {
                    self.set_notice("open an image to export".into());
                    return;
                };
                let generation = self.next_token();
                self.show_modal(Modal::export_file(
                    start.clone(),
                    generation,
                    source,
                    self.settings.card,
                ));
            } else {
                self.open_dialog(start.clone());
            }
            self.request_list(start);
            return;
        }
        if key.code == KeyCode::Char('P') {
            self.show_modal(Modal::presets(&self.settings, &self.library.palettes));
            return;
        }
        if key.code == KeyCode::Char('T') {
            self.show_modal(Modal::templates());
            return;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            self.focus = self.focus.cycle(key.code == KeyCode::BackTab);
            return;
        }
        if key.code == KeyCode::Char('b') {
            if self.source_path().is_some() {
                self.brush_on = !self.brush_on;
                self.last_drag = None;
            }
            return;
        }
        if key.code == KeyCode::Char('B') {
            if self.source_path().is_some() {
                BrushRow::Mode.adjust(&mut self.brush, 1);
            }
            return;
        }
        if self.handle_layer_key(key.code) {
            return;
        }
        let preview_key = self.preview_key(key.code, geometry);
        if self.source_path().is_none() && preview_key.is_some() {
            return;
        }
        // Esc leaves preview focus. Only q or Ctrl+C exits.
        if key.code == KeyCode::Esc {
            if self.focus == Focus::Preview {
                self.focus = Focus::Parameters;
            }
            return;
        }
        if let Some(preview_key) = preview_key {
            match preview_key {
                PreviewKey::ToggleOriginal => {
                    self.view = if self.view == View::Dithered {
                        View::Original
                    } else {
                        View::Dithered
                    };
                }
                PreviewKey::ToggleMass => {
                    if self.view == View::Mass {
                        self.view = self.mass_return;
                    } else {
                        self.mass_return = self.view;
                        self.view = View::Mass;
                    }
                }
                PreviewKey::ToggleLife => self.life.toggle(),
                PreviewKey::ToggleMinimap => {
                    self.viewport.hide_minimap = !self.viewport.hide_minimap;
                }
                PreviewKey::ToggleMinimapMass => {
                    self.mass_minimap = !self.mass_minimap;
                }
                PreviewKey::Zoom(zoom) => {
                    self.viewport.set_zoom(zoom, geometry);
                    self.last_drag = None;
                }
                PreviewKey::Pan(dx, dy) => self.viewport.pan(dx, dy, geometry),
            }
            return;
        }
        if self.focus == Focus::Brush {
            if self.brush_picker.handle_key(key, BrushRow::ALL.len()) != Outcome::Ignored {
                return;
            }
            if let Some(row) = self.selected_brush_row() {
                let direction = match key.code {
                    KeyCode::Char('d') => Some(0),
                    KeyCode::Left | KeyCode::Char('h') => Some(-1),
                    KeyCode::Right | KeyCode::Char('l') => Some(1),
                    _ => None,
                };
                if let Some(direction) = direction {
                    row.adjust(&mut self.brush, direction);
                    return;
                }
            }
        }
        if self.focus == Focus::Layers
            && self.layers.handle_key(key, self.document.layers().len()) != Outcome::Ignored
        {
            return;
        }
        if self.focus == Focus::Parameters {
            match self.handle_panel_key(key) {
                Outcome::Ignored => {}
                Outcome::Submit(i) => {
                    let setting = Setting::ALL[i];
                    if let Some(modal) = Modal::dropdown(setting, &self.settings) {
                        self.show_modal(modal);
                        return;
                    }
                    // Enter picks a new seed on an active Seed row. The clock is read only
                    // here, Settings decides the seed and the engine stays deterministic.
                    let entropy = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos() as u64;
                    self.apply_setting(setting, self.settings.reseeded(setting, entropy));
                    return;
                }
                Outcome::Consumed | Outcome::Cancel => return,
            }
        }
        match key.code {
            KeyCode::Char('q') => {
                if self.modified() {
                    self.confirm(
                        Confirm::new("Discard unsaved changes?")
                            .detail("Edits since the last Ctrl+S will be lost.")
                            .yes_label("discard changes"),
                        Effect::Quit,
                    );
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Char('f') => self.edit_settings(|s| s.flip = !s.flip),
            KeyCode::Char('r') => self.edit_settings(|s| s.rotation = s.rotation.cw()),
            KeyCode::Char('R') => self.edit_settings(|s| s.rotation = s.rotation.ccw()),
            KeyCode::Char('d') if self.focus == Focus::Parameters => {
                let Some(setting) = self.selected_setting() else {
                    return;
                };
                let next = self.settings.with_default(setting, &self.library.palettes);
                self.set_settings_or_notice(next, self.view);
            }
            KeyCode::Left | KeyCode::Char('h') if self.focus == Focus::Parameters => {
                self.adjust(-1)
            }
            KeyCode::Right | KeyCode::Char('l') if self.focus == Focus::Parameters => {
                self.adjust(1)
            }
            _ => {}
        }
    }

    fn handle_panel_key(&mut self, key: KeyEvent) -> Outcome<usize> {
        let lens = GROUP_LENS;
        if !matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Char('k' | 'j')
        ) {
            return self.panel.handle_key(key, &lens);
        }
        // Inactive rows are skipped here, not in Outline. Move this into the widget if another list needs disabled rows.
        let start = self.panel.selected(&lens);
        loop {
            let before = self.panel.selected(&lens);
            let outcome = self.panel.handle_key(key, &lens);
            let after = self.panel.selected(&lens);
            if after == before {
                if let Some(row) = start {
                    self.panel.select(row, &lens);
                }
                return outcome;
            }
            if !matches!(after, Some(Row::Item(i)) if !Setting::ALL[i].is_active(&self.settings)) {
                return outcome;
            }
        }
    }

    fn preview_key(&self, code: KeyCode, geometry: &PreviewGeometry) -> Option<PreviewKey> {
        match code {
            KeyCode::Char(' ') => Some(PreviewKey::ToggleOriginal),
            KeyCode::Char('a') => Some(PreviewKey::ToggleMass),
            KeyCode::Char('G') if self.can_toggle_life() => Some(PreviewKey::ToggleLife),
            KeyCode::Char('m') => Some(PreviewKey::ToggleMinimap),
            KeyCode::Char('M') => Some(PreviewKey::ToggleMinimapMass),
            KeyCode::Char('0') => Some(PreviewKey::Zoom(Zoom::Fit)),
            KeyCode::Char('+' | '=' | '-') => Some(PreviewKey::Zoom(self.viewport.zoom.step(
                code != KeyCode::Char('-'),
                geometry.grid,
                geometry.area,
                geometry.cell_aspect,
            ))),
            _ if self.focus == Focus::Preview => {
                pan_delta(code, geometry.visible, geometry.pan_step())
                    .map(|(dx, dy)| PreviewKey::Pan(dx, dy))
            }
            _ => None,
        }
    }

    fn resolve_export_path(
        &self,
        mut path: PathBuf,
        format: Format,
        dpi: Option<u32>,
        overwrite: bool,
    ) -> Result<PathBuf, String> {
        let source = self.source_path().ok_or("open an image to export")?;
        if path.is_dir() && !overwrite {
            if self
                .session
                .as_ref()
                .is_some_and(|dir| crate::same_path(dir, &path))
            {
                return Err(format!(
                    "cannot export to the open session directory: {}",
                    path.display()
                ));
            }
            path.push(format.filename(
                self.session.as_deref().or(Some(source)),
                self.settings.card,
                dpi,
            ));
        }
        crate::check_export_source(source, &[&path]).map_err(|e| e.to_string())?;
        if let Some(original) = self.original_path.as_deref().filter(|&p| p != source) {
            crate::check_export_source(original, &[&path]).map_err(|e| e.to_string())?;
        }
        if let Some(dir) = &self.session {
            let resolved = rthid_io::atomic::destination(&path).map_err(|e| e.to_string())?;
            session::check_exports(dir, &[resolved]).map_err(|e| e.to_string())?;
        }
        if self
            .protected_exports()
            .iter()
            .any(|p| crate::same_path(p, &path))
        {
            return Err(format!("companion export destination: {}", path.display()));
        }
        Ok(path)
    }

    fn build_export_writer(
        &mut self,
        path: &Path,
        format: Format,
        dpi: Option<u32>,
    ) -> Result<export::Encoder, String> {
        let placement = self
            .grid_cache
            .placement(&self.settings)
            .ok_or("export dimensions unavailable")?;
        match format {
            Format::Svg => {
                let tones = self.mass_colors();
                self.grid_cache.refresh(
                    &self.document,
                    &self.settings,
                    false,
                    &self.mass,
                    Some(&tones),
                );
                let geometry = self.grid_cache.mass_geometry().ok_or_else(|| {
                    self.grid_cache
                        .mass_error()
                        .map_or("mass study unavailable", |(_, msg)| msg)
                })?;
                Ok(export::mass_writer(
                    self.grid_cache.grid().unwrap(),
                    geometry,
                    tones.map(|tone| tone.rgb),
                    &self.mass,
                ))
            }
            Format::Png | Format::Zip => {
                let source = self.source_size();
                let size = export::output_size(&self.settings, source, placement, dpi)
                    .map_err(|e| e.to_string())?;
                let original = self
                    .original
                    .as_ref()
                    .filter(|_| export::uses_original(&self.settings, placement, source))
                    .cloned();
                if original.is_none() {
                    self.grid_cache
                        .refresh(&self.document, &self.settings, true, &self.mass, None);
                }
                export::grid_writer(
                    &self.grid_cache,
                    &self.document,
                    &self.settings,
                    placement,
                    original,
                    format.raster_writer(path, size, dpi, placement, self.settings.rgb_blur as u32),
                )
                .map_err(|e| e.to_string())
            }
        }
    }

    fn write_export(
        &mut self,
        path: PathBuf,
        format: Format,
        dpi: Option<u32>,
        overwrite: bool,
    ) -> Result<(), String> {
        let path = self.resolve_export_path(path, format, dpi, overwrite)?;
        if !overwrite && path.try_exists().map_err(|e| e.to_string())? {
            self.confirm(
                Confirm::new("Overwrite export?")
                    .detail(path.display().to_string())
                    .yes_label("overwrite"),
                Effect::OverwriteExport(path, format, dpi),
            );
            return Ok(());
        }
        let write = self.build_export_writer(&path, format, dpi)?;
        let tag = self.next_token();
        self.outbox.push((
            Job::Export {
                path,
                overwrite,
                write,
            },
            tag,
        ));
        self.modal = None;
        Ok(())
    }

    fn apply(&mut self, effect: Effect) -> Result<(), String> {
        match effect {
            Effect::Choose(setting, index) => {
                self.apply_setting(setting, self.settings.with_choice(setting, index));
            }
            Effect::Quit => self.quit = true,
            Effect::RemoveLayer { index } => {
                self.document.remove_layer(index);
                self.layers.invalidate();
                if let Some(index) = self.document.selected() {
                    self.select_layer_row(index);
                } else {
                    self.layers.select(0);
                }
            }
            Effect::OpenConfirmed(path, dir) => self.start_open(path, dir),
            Effect::OpenLoaded(outcome) => self.replace_open(*outcome),
            Effect::SaveSession { dir } => self.save_session(dir),
            Effect::Export { path, format, dpi } => self.write_export(path, format, dpi, false)?,
            Effect::OverwriteExport(path, format, dpi) => {
                self.write_export(path, format, dpi, true)?
            }
            Effect::Open(path, dir) => self.request_open(path, Some(dir)),
            Effect::ListDir(path) => self.request_list(path),
            Effect::Notice(message) => {
                self.set_notice(message);
            }
            Effect::Preview(settings) => {
                self.set_settings(settings, self.edit_view())?;
            }
            Effect::Restore { settings, view } => {
                self.set_settings(settings, view)?;
            }
            Effect::SavePreset { preset, base } => {
                let settings = base.with_preset(&preset);
                self.library.commit(Change::UpsertPreset(preset))?;
                self.set_settings(settings, self.edit_view())?;
            }
            Effect::RemovePreset(name) => self.library.commit(Change::RemovePreset(name))?,
            Effect::SaveTemplate(name) => {
                let template = Template::capture(name, &self.settings);
                self.library.commit(Change::UpsertTemplate(template))?;
            }
            Effect::RemoveTemplate(name) => self.library.commit(Change::RemoveTemplate(name))?,
        }
        Ok(())
    }

    fn adjust(&mut self, direction: i32) {
        let Some(setting) = self.selected_setting() else {
            return;
        };
        let next = self
            .settings
            .adjusted(setting, direction, &self.library.palettes);
        self.apply_setting(setting, next);
    }

    fn edit_settings(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut next = self.settings.clone();
        edit(&mut next);
        self.set_settings_or_notice(next, self.view);
    }

    fn set_settings(&mut self, settings: Settings, view: View) -> Result<(), String> {
        settings.dimensions(self.source_size())?;
        self.settings = settings;
        self.resize_viewports(self.preview_area);
        self.view = view;
        Ok(())
    }

    fn set_settings_or_notice(&mut self, settings: Settings, view: View) {
        if let Err(error) = self.set_settings(settings, view) {
            self.set_notice(error);
        }
    }

    fn edit_view(&self) -> View {
        if self.view == View::Mass {
            View::Mass
        } else {
            View::Dithered
        }
    }

    // Enter and arrow keys share the preview rule and preserve it for rejected edits.
    // The mass study stays selected because palette edits recolor its tones.
    fn apply_setting(&mut self, setting: Setting, next: Settings) {
        let view = if next != self.settings && setting.shows_dithered() {
            self.edit_view()
        } else {
            self.view
        };
        self.set_settings_or_notice(next, view);
    }
}

/// Composition placement that the stored viewport coordinates reference, absent without a source.
type ViewportBasis = Option<Placement>;

/// Maps a relative grid point to the same source point after a rotation or flip.
fn remap_center(
    point: (f64, f64),
    old: Placement,
    new: Placement,
    source: (u32, u32),
) -> (f64, f64) {
    if old.rotation == new.rotation && old.flip == new.flip {
        return point;
    }
    let dot = (
        point.0 * f64::from(old.width),
        point.1 * f64::from(old.height),
    );
    if new.sw > 0
        && new.sh > 0
        && let Some(source_point) = old.source_point(dot, source)
    {
        let dot = new.dot_point(source_point, source);
        return (dot.0 / f64::from(new.width), dot.1 / f64::from(new.height));
    }
    remap_grid_center(point, old, new)
}

/// Maps uncovered paper by normalized grid coordinates.
fn remap_grid_center(mut point: (f64, f64), old: Placement, new: Placement) -> (f64, f64) {
    if old.flip {
        point.0 = 1.0 - point.0;
    }
    let turns = (360 + new.rotation.degrees() - old.rotation.degrees()) / 90 % 4;
    for _ in 0..turns {
        point = (1.0 - point.1, point.0);
    }
    if new.flip {
        point.0 = 1.0 - point.0;
    }
    point
}

fn pan_delta(code: KeyCode, visible: (u32, u32), step: (u32, u32)) -> Option<(i64, i64)> {
    let page_x = i64::from(visible.0.saturating_sub(step.0 * 2).max(step.0));
    let page_y = i64::from(visible.1.saturating_sub(step.1 * 2).max(step.1));
    let (sx, sy) = (i64::from(step.0), i64::from(step.1));
    match code {
        KeyCode::Char('H') => Some((-page_x, 0)),
        KeyCode::Char('L') => Some((page_x, 0)),
        KeyCode::Char('K') => Some((0, -page_y)),
        KeyCode::Char('J') => Some((0, page_y)),
        KeyCode::Left | KeyCode::Char('h') => Some((-sx, 0)),
        KeyCode::Right | KeyCode::Char('l') => Some((sx, 0)),
        KeyCode::Up | KeyCode::Char('k') => Some((0, -sy)),
        KeyCode::Down | KeyCode::Char('j') => Some((0, sy)),
        _ => None,
    }
}

#[cfg(test)]
fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[cfg(test)]
mod tests;
