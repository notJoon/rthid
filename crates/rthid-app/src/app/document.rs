//! Document and session lifecycle, loaded source identity, layers, and paint history.

use super::App;
use crate::input::KeyCode;
use crate::modal::Confirm;
use crate::{
    document::{Document, Revision},
    modal::{Effect, Modal},
    session::{self, Session, ViewState},
    settings::Settings,
    viewport::Viewport,
};
use image::RgbaImage;
use rthid_io::io::{IoError, Job};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Loaded source image identity and optional full resolution backup.
pub(super) struct LoadedSource {
    pub(super) path: PathBuf,
    pub(super) original: Option<Arc<RgbaImage>>,
    pub(super) original_path: Option<PathBuf>,
}

impl LoadedSource {
    pub(super) fn from_image(path: PathBuf, original: Option<Arc<RgbaImage>>) -> Self {
        let original_path = Some(path.clone());
        Self {
            path,
            original,
            original_path,
        }
    }

    pub(super) fn from_session(
        path: PathBuf,
        original: Option<Arc<RgbaImage>>,
        original_path: Option<PathBuf>,
    ) -> Self {
        Self {
            path,
            original,
            original_path,
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn original(&self) -> Option<&Arc<RgbaImage>> {
        self.original.as_ref()
    }

    pub(super) fn original_path(&self) -> Option<&Path> {
        self.original_path.as_deref()
    }
}

/// Snapshot of user editable state compared against live state to detect unsaved edits.
#[derive(Clone, PartialEq)]
pub(super) struct SavedState {
    pub(super) revision: Revision,
    pub(super) settings: Settings,
    pub(super) view: ViewState,
    pub(super) selected: Option<usize>,
}

/// Pending session directory write awaiting completion from the IO worker.
pub(super) struct SessionSave {
    pub(super) token: u64,
    pub(super) document: u64,
    pub(super) dir: PathBuf,
    pub(super) state: SavedState,
    pub(super) superseded: bool,
}

/// Pending image or session open request awaiting completion from the IO worker.
pub(super) struct OpenRequest {
    pub(super) state: SavedState,
    /// Tag the result echoes, unique to this request.
    pub(super) token: u64,
    /// Generation of the dialog that asked, if any.
    pub(super) dialog: Option<u64>,
    /// Status label shown until this request finishes.
    pub(super) label: String,
}

/// Result of reconciling a finished session save against [`SessionTracker`].
pub(super) enum SaveCompletion {
    /// Save was superseded or belongs to a stale token and should be ignored.
    Ignored,
    /// Save became the newest confirmed session state.
    Saved(PathBuf),
    /// Save failed and should be reported on the status line.
    Failed(IoError),
}

/// Tracks session directory identity, unsaved change snapshots, pending saves, and open requests.
#[derive(Default)]
pub(super) struct SessionTracker {
    /// Directory used when saving the current editing session.
    pub(super) dir: Option<PathBuf>,
    pub(super) saved: Option<SavedState>,
    saved_token: u64,
    save_uncertain: bool,
    pub(super) saving: Vec<SessionSave>,
    pub(super) open_request: Option<OpenRequest>,
}

impl SessionTracker {
    pub(super) fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub(super) fn loading_label(&self) -> Option<&str> {
        self.open_request.as_ref().map(|r| r.label.as_str())
    }

    pub(super) fn is_loading(&self) -> bool {
        self.open_request.is_some()
    }

    /// Resets per document persistence state while retaining pending saves for older documents.
    pub(super) fn reset_for_new_document(&mut self) {
        self.saved_token = 0;
        self.save_uncertain = false;
        self.dir = None;
    }

    pub(super) fn set_dir(&mut self, dir: PathBuf) {
        self.dir = Some(dir);
    }

    pub(super) fn record_saved(&mut self, state: SavedState) {
        self.saved = Some(state);
    }

    /// Whether live state differs from the last confirmed or pending save for `document_id`.
    pub(super) fn modified(&self, document_id: u64, current: impl FnOnce() -> SavedState) -> bool {
        let current = std::cell::LazyCell::new(current);
        self.save_uncertain
            || self
                .saving
                .iter()
                .any(|save| save.document == document_id && save.state != *current)
            || self.saved.as_ref().is_some_and(|saved| *saved != *current)
    }

    pub(super) fn has_pending_save(&self, dir: &Path, document_id: u64) -> bool {
        self.saving
            .iter()
            .any(|save| save.dir == dir && save.document == document_id)
    }

    /// Records a new pending save, replacing any older save targeting the same directory.
    pub(super) fn begin_save(
        &mut self,
        token: u64,
        document: u64,
        dir: PathBuf,
        state: SavedState,
    ) {
        // IO reports only the newest save per directory, so older entries never complete.
        let superseded = self.saving.iter().any(|save| save.dir == dir);
        self.saving.retain(|save| save.dir != dir);
        self.saving.push(SessionSave {
            token,
            document,
            dir,
            state,
            superseded,
        });
    }

    /// Reconciles a finished save job with monotonic token ordering and uncertainty tracking.
    pub(super) fn complete_save(
        &mut self,
        tag: u64,
        document_id: u64,
        result: Result<PathBuf, IoError>,
    ) -> SaveCompletion {
        let Some(index) = self.saving.iter().position(|save| save.token == tag) else {
            return SaveCompletion::Ignored;
        };
        let save = self.saving.remove(index);
        match result {
            Ok(dir) if document_id == save.document && save.token > self.saved_token => {
                self.saved_token = save.token;
                self.save_uncertain = false;
                self.dir = Some(dir.clone());
                self.saved = Some(save.state);
                SaveCompletion::Saved(dir)
            }
            Ok(_) => SaveCompletion::Ignored,
            Err(error) => {
                if save.superseded && document_id == save.document {
                    self.save_uncertain = true;
                }
                SaveCompletion::Failed(error)
            }
        }
    }

    pub(super) fn begin_open(&mut self, request: OpenRequest) {
        self.open_request = Some(request);
    }

    pub(super) fn take_open(&mut self, tag: u64) -> Option<OpenRequest> {
        self.open_request.take_if(|request| request.token == tag)
    }

    /// Mutable access to every retained snapshot viewport so resize clamping never dirties state.
    pub(super) fn viewports_mut(&mut self) -> impl Iterator<Item = &mut Viewport> {
        self.saved
            .iter_mut()
            .map(|saved| &mut saved.view.viewport)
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
}

impl App {
    /// Maps a display row to a document index, with the top layer first.
    pub(crate) fn layer_index(&self, row: usize) -> Option<usize> {
        self.document.layers().len().checked_sub(row + 1)
    }

    pub(super) fn select_layer_row(&mut self, index: usize) {
        self.layers.select(self.document.layers().len() - 1 - index);
    }

    pub(super) fn select_layer(&mut self, index: usize, toggle: bool) {
        let selected = if toggle && self.document.selected() == Some(index) {
            None
        } else {
            Some(index)
        };
        self.document.select(selected);
        self.select_layer_row(index);
    }

    pub(super) fn toggle_layer(&mut self, index: usize) {
        let visible = !self.document.layers()[index].visible;
        self.document.set_visible(index, visible);
        self.select_layer_row(index);
    }

    pub(super) fn layer_history(&mut self, redo: bool) {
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

    pub(super) fn handle_layer_key(&mut self, code: KeyCode) -> bool {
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
                                .action_label("delete"),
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

    /// Replaces the source and resets image composition and preview navigation.
    /// A conflict with an export path leaves the current document open and sets a notice.
    pub fn open_image(
        &mut self,
        path: PathBuf,
        image: RgbaImage,
        original: Option<Arc<RgbaImage>>,
    ) {
        if let Err(cause) =
            crate::export::check_export_source(&path, &self.exports.protected_paths())
        {
            self.set_notice(format!("open: {cause}"));
            return;
        }
        self.set_image(LoadedSource::from_image(path, original), image.into());
        self.refresh(false);
        self.record_saved();
    }

    fn set_image(&mut self, source: LoadedSource, image: Arc<RgbaImage>) {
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
        self.pointer.clear();
        self.sessions.reset_for_new_document();
        self.source = Some(source);
        self.document = Document::new(image.width(), image.height());
        self.layers.invalidate();
        self.layers.select(row);
        self.grid_cache.set_source(image);
        self.view.reset_for_new_image();
        self.settings.reset_composition();
        self.preview.set_basis(self.current_viewport_basis());
    }

    pub(super) fn current_state(&self) -> SavedState {
        SavedState {
            revision: self.document.revision(),
            settings: self.settings.clone(),
            view: self.view.clone(),
            selected: self.document.selected(),
        }
    }

    /// Records the current document as the initial saved state.
    pub fn record_saved(&mut self) {
        let state = self.current_state();
        self.sessions.record_saved(state);
    }

    /// Whether document, processing or preview state differs from the last saved snapshot.
    pub fn modified(&self) -> bool {
        self.source.is_some()
            && self
                .sessions
                .modified(self.document.id(), || self.current_state())
    }

    /// Replaces source, settings and layers with a validated session and fresh history.
    /// A conflict with an export path leaves the current document open and sets a notice.
    pub fn open_session(&mut self, dir: PathBuf, (session, original): session::LoadedSession) {
        if let Err(error) =
            session::check_destinations(&dir, &session, &self.exports.protected_paths())
        {
            self.set_notice(format!("open: {error}"));
            return;
        }
        let row = self
            .layers
            .selected(self.document.layers().len())
            .unwrap_or(0);
        self.set_image(
            LoadedSource::from_session(session.source_path, original, session.original_path),
            session.source,
        );
        self.document = session.document;
        self.layers.select(row);
        self.settings = session.settings;
        self.view = session.view;
        self.preview.set_basis(self.current_viewport_basis());
        self.sessions.set_dir(dir);
        self.refresh(false);
        self.record_saved();
    }

    pub(super) fn request_session_save(&mut self) {
        let Some(source) = self.source_path() else {
            return;
        };
        let dir = self
            .sessions
            .dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| session::default_path(source));
        if session::nested(&dir) {
            self.set_notice("cannot save a session inside a session folder".into());
            return;
        }
        let own_pending = self.sessions.has_pending_save(&dir, self.document.id());
        if !own_pending && dir.exists() && !session::is_saveable(&dir) {
            self.set_notice(format!("save: not a session directory: {}", dir.display()));
        } else if !own_pending
            && self.sessions.dir().is_none()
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
                .action_label("overwrite"),
                Effect::SaveSession { dir },
            );
        } else {
            self.save_session(dir);
        }
    }

    pub(super) fn save_session(&mut self, dir: PathBuf) {
        let (Some(source_pixels), Some(loaded)) =
            (self.grid_cache.source.clone(), self.source.as_ref())
        else {
            return;
        };
        let source_path = loaded.path.clone();
        let original_path = loaded.original_path.clone();
        let token = self.outbox.next_token();
        let state = self.current_state();
        self.sessions
            .begin_save(token, self.document.id(), dir.clone(), state);
        self.set_notice(format!(
            "saving {}",
            dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy()
        ));
        let snapshot = Session {
            source_path,
            original_path,
            source: source_pixels,
            document: self.document.clone(),
            settings: self.settings.clone(),
            view: self.view.clone(),
        };
        let protect = self.exports.protected_paths();
        self.outbox.push(
            Job::Save {
                dir,
                write: Box::new(move |dir| {
                    session::check_exports(dir, &protect)?;
                    session::write(dir, snapshot)
                }),
            },
            token,
        );
    }

    /// Queues an image load and shows its file name while loading.
    pub(crate) fn request_open(&mut self, path: PathBuf, dir: Option<PathBuf>) {
        let resolved = rthid_io::path::resolve_entered(&path, dir.as_deref());
        if self.modified() && !(resolved.is_dir() && !session::is_session(&resolved)) {
            self.confirm(
                Confirm::new("Discard unsaved changes?")
                    .detail("Edits since the last Ctrl+S will be lost.")
                    .action_label("discard changes"),
                Effect::OpenConfirmed(path, dir),
            );
        } else {
            self.start_open(path, dir);
        }
    }

    pub(super) fn start_open(&mut self, path: PathBuf, dir: Option<PathBuf>) {
        let resolved = rthid_io::path::resolve_entered(&path, dir.as_deref());
        let routed = session::route(&resolved);
        let display = routed.as_ref().unwrap_or(&resolved);
        let token = self.outbox.next_token();
        let state = self.current_state();
        let dialog = self.dialog();
        self.sessions.begin_open(OpenRequest {
            state,
            token,
            dialog,
            label: format!(
                "Loading {}",
                display
                    .file_name()
                    .unwrap_or(resolved.as_os_str())
                    .to_string_lossy()
            ),
        });
        self.notice = None;
        let protect = self.exports.protected_paths();
        let job = if let Some(resolved) = routed {
            Job::load(resolved, move |dir| session::load(dir, &protect))
        } else {
            Job::Open { path, dir, protect }
        };
        self.outbox.push(job, token);
    }

    /// Queues a directory listing for the active file or export picker.
    pub(super) fn request_list(&mut self, path: PathBuf) {
        let tag = self.dialog().unwrap_or(0);
        let job = if let Some(draft) = self.export_draft_mut() {
            draft.begin_list(path.clone());
            Job::ListExports(path)
        } else {
            Job::List(path)
        };
        self.outbox.push(job, tag);
    }

    /// Starting directory for opening files or exporting relative to the current document.
    pub(super) fn picker_start_dir(&self) -> PathBuf {
        self.sessions
            .dir()
            .and_then(Path::parent)
            .or_else(|| self.source_path().and_then(Path::parent))
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    }
}
