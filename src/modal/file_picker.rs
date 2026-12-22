//! Shared file picker and export destination draft state.

use super::{Effect, Next, PATH_MAX_CHARS, Step};
use crate::input::{Key, KeyCode};
use crate::{Format, settings::Card};
use rthid_io::dir::Entry;
use rthid_widgets::{ListPicker, Outcome, TextInput};
use std::path::{Path, PathBuf};

/// Tracks whether an in-flight directory listing was user navigation or an export refresh.
enum PendingList {
    Browse(PathBuf),
    Refresh(PathBuf),
}

/// Format and resolution edited alongside the destination picker.
pub(crate) struct ExportDraft {
    /// Directory being listed while the previous entries are still visible.
    pending_list: Option<PendingList>,
    /// Current encoder.
    pub(crate) format: Format,
    /// Optional raster resolution.
    pub(crate) dpi: TextInput,
    /// Routes text editing to the resolution field.
    pub(crate) editing_dpi: bool,
    source: PathBuf,
    card: Card,
}

impl ExportDraft {
    /// Creates a draft initialized to PNG with no DPI override.
    pub(super) fn new(source: PathBuf, card: Card) -> Self {
        Self {
            pending_list: None,
            format: Format::Png,
            dpi: TextInput::new("", 32),
            editing_dpi: false,
            source,
            card,
        }
    }

    /// File name used for empty fields and directory destinations.
    pub(crate) fn filename(&self) -> PathBuf {
        self.format
            .filename(Some(&self.source), self.card, self.dpi.text().parse().ok())
    }

    /// Marks an in-flight user-initiated directory navigation.
    pub(crate) fn begin_list(&mut self, dir: PathBuf) {
        self.pending_list = Some(PendingList::Browse(dir));
    }

    /// Marks an in-flight background refresh after an export completes.
    pub(crate) fn begin_refresh(&mut self, dir: PathBuf) {
        self.pending_list = Some(PendingList::Refresh(dir));
    }

    /// Clears any pending listing state after completion or error.
    pub(crate) fn clear_pending_list(&mut self) {
        self.pending_list = None;
    }

    /// Whether the pending listing is an automatic refresh that should preserve notices.
    pub(crate) fn is_refreshing(&self) -> bool {
        matches!(self.pending_list, Some(PendingList::Refresh(_)))
    }

    /// Directory the picker is viewing or loading.
    pub(crate) fn active_dir<'a>(&'a self, current: &'a Path) -> &'a Path {
        match &self.pending_list {
            Some(PendingList::Browse(dir) | PendingList::Refresh(dir)) => dir,
            None => current,
        }
    }
}

/// Path field and directory selection for opening images or choosing an export path.
pub struct FilePicker {
    /// Export controls when selecting a destination.
    pub(crate) export: Option<ExportDraft>,
    /// Editable path submitted after a text edit.
    pub input: TextInput,
    /// Selected entry and retained scroll position.
    pub list: ListPicker,
    /// Directory containing the listed entries.
    pub dir: PathBuf,
    /// Visible directories and supported image files.
    pub entries: Vec<Entry>,
    /// Session flags computed when the listing arrives.
    pub sessions: Vec<bool>,
    /// Whether Enter submits the field instead of the selected entry.
    pub typed: bool,
    /// Number the app gave this dialog when it opened, matched against IO results.
    pub generation: u64,
}

impl FilePicker {
    /// Updates the entries, retaining the export destination on a same-directory refresh.
    pub fn set_listing(&mut self, dir: PathBuf, entries: Vec<Entry>) {
        self.update_destination(&dir, &entries);
        self.sessions = entries
            .iter()
            .map(|entry| entry.dir && crate::session::is_session(&dir.join(&entry.file_name)))
            .collect();
        self.dir = dir;
        self.entries = entries;
    }

    fn update_destination(&mut self, dir: &Path, entries: &[Entry]) {
        if let Some(export) = &mut self.export {
            export.clear_pending_list();
            if !crate::same_path(dir, &self.dir) {
                self.input = TextInput::new("", PATH_MAX_CHARS);
            } else if !self.typed
                && let Some(index) = self.selected_index_in(entries)
            {
                self.list.select(index);
                return;
            }
        } else {
            self.input = TextInput::new(dir.join("").to_string_lossy(), PATH_MAX_CHARS);
        }

        let skip_parent = entries.len() > 1 && entries[0].name == "..";
        self.list = ListPicker::new(usize::from(skip_parent));
        self.typed = self.export.is_some();
    }

    fn selected_index_in(&self, entries: &[Entry]) -> Option<usize> {
        let selected = self.list.selected(self.entries.len())?;
        let name = &self.entries[selected].file_name;
        entries.iter().position(|entry| &entry.file_name == name)
    }

    /// Destination shown in place of editable text for a suggestion or a selected row.
    pub(crate) fn export_placeholder(&self, export: &ExportDraft) -> Option<PathBuf> {
        if self.typed {
            self.input
                .text()
                .is_empty()
                .then(|| self.dir.join(export.filename()))
        } else {
            let index = self.list.selected(self.entries.len())?;
            Some(self.dir.join(&self.entries[index].file_name))
        }
    }

    fn submit(&self, path: &Path) -> Step {
        let Some(export) = &self.export else {
            return Step::effect(Next::Stay, Effect::Open(path.to_owned(), self.dir.clone()));
        };
        let dpi = if export.format == Format::Svg || export.dpi.text().is_empty() {
            None
        } else {
            match crate::settings::parse_dpi(export.dpi.text()) {
                Ok(value) => Some(value),
                Err(message) => return Step::notice(message.into()),
            }
        };
        let path = self
            .export_placeholder(export)
            .unwrap_or_else(|| rthid_io::path::resolve_entered(path, Some(&self.dir)));
        Step::effect(
            Next::Stay,
            Effect::Export {
                path,
                format: export.format,
                dpi,
            },
        )
    }

    pub(super) fn handle_key(&mut self, key: Key) -> Step {
        if let Some(export) = &mut self.export {
            if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
                export.format = export.format.cycle(key.code == KeyCode::BackTab);
                export.editing_dpi &= export.format != Format::Svg;
                return Step::stay();
            }
            if key.code == KeyCode::F(2) {
                export.editing_dpi = !export.editing_dpi && export.format != Format::Svg;
                return Step::stay();
            }
            if export.editing_dpi && !matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                let _ = export.dpi.handle_key(key.for_widget());
                return Step::stay();
            }
        }
        if matches!(key.code, KeyCode::Up | KeyCode::Down) {
            let _ = self.list.handle_key(key.for_widget(), self.entries.len());
            self.typed = false;
            return Step::stay();
        }
        match self.input.handle_key(key.for_widget()) {
            Outcome::Consumed => self.typed = true,
            Outcome::Cancel => return Step::close(),
            Outcome::Submit(()) if self.typed => {
                return self.submit(Path::new(self.input.text()));
            }
            Outcome::Submit(()) => {
                if let Some((index, entry)) = self
                    .list
                    .selected(self.entries.len())
                    .map(|i| (i, &self.entries[i]))
                {
                    if entry.dir && (self.export.is_some() || !self.sessions[index]) {
                        return Step::effect(
                            Next::Stay,
                            Effect::ListDir(self.dir.join(&entry.file_name)),
                        );
                    }
                    return self.submit(Path::new(&entry.file_name));
                }
            }
            Outcome::Ignored => {}
        }
        Step::stay()
    }
}
