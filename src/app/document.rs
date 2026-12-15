//! Document and session lifecycle, layer management, and paint history.

use super::App;
use crate::{
    cells::View,
    document::{Document, Revision},
    modal::{Effect, Modal},
    session::{self, Session, ViewState},
    settings::Settings,
    viewport::Viewport,
};
use image::RgbaImage;
use ratatui::crossterm::event::KeyCode;
use rthid_io::io::Job;
use rthid_widgets::Confirm;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Snapshot of user-editable state compared against live state to detect unsaved edits.
#[derive(Clone, PartialEq)]
pub(super) struct SavedState {
    pub(super) revision: Revision,
    pub(super) settings: Settings,
    pub(super) view: ViewState,
    pub(super) selected: Option<usize>,
}

/// In-flight session directory write awaiting completion from the IO worker.
pub(super) struct SessionSave {
    pub(super) token: u64,
    pub(super) document: u64,
    pub(super) dir: PathBuf,
    pub(super) state: SavedState,
    pub(super) superseded: bool,
}

/// In-flight image or session open request awaiting completion from the IO worker.
pub(super) struct OpenRequest {
    pub(super) state: SavedState,
    /// Tag the result echoes, unique to this request.
    pub(super) token: u64,
    /// Generation of the dialog that asked, if any.
    pub(super) dialog: Option<u64>,
    /// Status label shown until this request finishes.
    pub(super) label: String,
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

    pub(super) fn current_state(&self) -> SavedState {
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

    pub(super) fn request_session_save(&mut self) {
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

    pub(super) fn save_session(&mut self, dir: PathBuf) {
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

    pub(super) fn start_open(&mut self, path: PathBuf, dir: Option<PathBuf>) {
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

    /// Queues a directory listing for the active file or export picker.
    pub(super) fn request_list(&mut self, path: PathBuf) {
        let tag = self.dialog().unwrap_or(0);
        let job = if let Some(draft) = self.export_draft_mut() {
            draft.begin_list(path.clone());
            Job::ListExports(path)
        } else {
            Job::List(path)
        };
        self.outbox.push((job, tag));
    }

    /// Starting directory for opening files or exporting relative to the current document.
    pub(super) fn picker_start_dir(&self) -> PathBuf {
        self.session
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.source_path().and_then(Path::parent))
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    }
}
