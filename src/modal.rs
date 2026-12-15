//! Component based dialogs and palette drafts with cancel snapshots.

use std::path::{Path, PathBuf};

use crate::Format;
use crate::cells::View;

use crate::app::LoadedDocument;

use crate::settings::{
    Dither, MAX_COLORS, MAX_NAME_CHARS, Palettes, Preset, Setting, Settings, Templates,
    build_palette, validate_name,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    text::{Line, Span},
    widgets::Block,
};
use rthid_dither::dither::Mode;
use rthid_io::dir::Entry;
use rthid_widgets::{Confirm, Dialog, Hint, ListPicker, Outcome, TextInput};

/// Character limit of the open dialog's path field.
pub const PATH_MAX_CHARS: usize = 4096;

/// Read access to the state needed for a modal decision.
pub struct Ctx<'a> {
    /// Available presets and their protection status.
    pub palettes: &'a Palettes,
    /// Saved settings available to apply or overwrite.
    pub templates: &'a Templates,
    /// Current preview settings.
    pub settings: &'a Settings,
    /// Preview selection to restore when editing is cancelled.
    pub view: View,
}

/// A modal transition and its optional application change.
pub struct Step {
    /// Transition to follow after the effect succeeds.
    pub next: Next,
    /// Change for App to validate and apply.
    pub effect: Option<Effect>,
}

impl Step {
    fn stay() -> Self {
        Self {
            next: Next::Stay,
            effect: None,
        }
    }
    fn close() -> Self {
        Self {
            next: Next::Close,
            effect: None,
        }
    }
    fn effect(next: Next, effect: Effect) -> Self {
        Self {
            next,
            effect: Some(effect),
        }
    }
    fn notice(message: String) -> Self {
        Self::effect(Next::Stay, Effect::Notice(message))
    }
}

/// The modal remains open if applying its effect fails.
pub enum Next {
    /// Keep the current dialog.
    Stay,
    /// Dismiss the current dialog.
    Close,
    /// Open a different dialog.
    Replace(Modal),
}

/// Changes applied by App after a modal handles input.
pub enum Effect {
    /// Apply a fixed setting choice with the panel preview rules.
    Choose(Setting, usize),
    /// Permanently remove a layer and its stroke history after confirmation.
    RemoveLayer {
        /// Layer captured when the confirmation opened.
        index: usize,
    },
    /// Exit after confirming unsaved changes.
    Quit,
    /// Continue an accepted source replacement.
    OpenConfirmed(PathBuf, Option<PathBuf>),
    /// Replace the document with a load accepted after intervening edits.
    OpenLoaded(Box<LoadedDocument>),
    /// Write a session after any overwrite confirmation.
    SaveSession {
        /// Destination captured when the confirmation opened.
        dir: PathBuf,
    },
    /// Validate and write the selected export.
    Export {
        /// Requested file or directory.
        path: PathBuf,
        /// Encoder selected by the user.
        format: Format,
        /// Physical resolution for raster output.
        dpi: Option<u32>,
    },
    /// Overwrite the destination accepted in the confirmation dialog.
    OverwriteExport(PathBuf, Format, Option<u32>),
    /// Request a source image relative to the supplied folder without closing the dialog.
    Open(PathBuf, PathBuf),
    /// Request the entries of a directory.
    ListDir(PathBuf),
    /// Report a validation error without leaving the dialog.
    Notice(String),
    /// Show settings in the dithered preview.
    Preview(Settings),
    /// Recover the preview captured before editing.
    Restore {
        /// Captured processing settings.
        settings: Settings,
        /// Captured preview selection.
        view: View,
    },
    /// Persist and select the draft using the captured base settings.
    SavePreset {
        /// Draft to validate and store.
        preset: Preset,
        /// Settings to retain outside the palette.
        base: Settings,
    },
    /// Remove a user preset and request persistence.
    RemovePreset(String),
    /// Capture current settings under this name and request persistence.
    SaveTemplate(String),
    /// Remove a saved snapshot and request persistence.
    RemoveTemplate(String),
}

/// Action held while a confirmation captures keys.
pub enum OnYes {
    /// Remove the selected user preset.
    RemovePreset(String),
    /// Remove the selected snapshot.
    RemoveTemplate(String),
    /// Save current settings under an existing name.
    OverwriteTemplate(String),
}

/// Dialogs that capture all input except quitting with Ctrl+C.
pub enum Modal {
    /// Fixed choices for the selected parameter without a live preview.
    Dropdown(Dropdown),
    /// Confirmation with the previous dialog retained for cancellation.
    Confirm {
        /// Question shown as the dialog title.
        question: Confirm,
        /// Action taken when accepted.
        action: Option<Box<Effect>>,
        /// Dialog restored when cancelled.
        back: Option<Box<Modal>>,
    },
    /// Shared path field and listing for opening images and exporting files.
    OpenFile(Box<FilePicker>),
    /// Palette selection and optional removal confirmation.
    Presets {
        /// Selection and retained scroll position.
        list: ListPicker,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Saved settings with a name prompt and optional confirmation.
    Templates {
        /// Selection and retained scroll position.
        list: ListPicker,
        /// Name retained through overwrite confirmation.
        prompt: Option<TextInput>,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Palette draft with an independent cancel snapshot.
    Editor(Box<Editor>),
}

/// Setting choices with section rows that never receive the cursor.
pub struct Dropdown {
    /// Parameter applied only on confirmation.
    pub setting: Setting,
    /// Cursor and scroll over labels and section headers.
    pub list: ListPicker,
}

impl Dropdown {
    /// Builds labels and optional choice indices from the settings lists.
    pub fn entries(&self) -> Vec<(Option<usize>, Line<'static>)> {
        let mut rows = Vec::new();
        let mut previous = None;
        for (index, label) in self.setting.choices().into_iter().enumerate() {
            if self.setting == Setting::Dither {
                let section = Dither::ALL[index].section();
                if previous != Some(section) {
                    rows.push((
                        None,
                        Line::styled(
                            section,
                            Style::default().add_modifier(ratatui::style::Modifier::DIM),
                        ),
                    ));
                    previous = Some(section);
                }
            }
            rows.push((Some(index), Line::raw(label)));
        }
        rows
    }

    fn outcome(
        &mut self,
        outcome: Outcome<usize>,
        before: usize,
        direction: i32,
        mouse_click: bool,
        settings: &Settings,
    ) -> Step {
        let entries = self.entries();
        let selected = self.list.selected(entries.len()).unwrap();
        if entries[selected].0.is_none() {
            let next = if mouse_click {
                before
            } else {
                let selectable = |index: &usize| entries[*index].0.is_some();
                if direction < 0 {
                    (0..selected).rev().find(selectable)
                } else {
                    (selected + 1..entries.len()).find(selectable)
                }
                .unwrap_or(before)
            };
            self.list.select(next);
            return Step::stay();
        }
        match outcome {
            Outcome::Cancel => Step::close(),
            Outcome::Submit(index) if entries[index].0 == self.setting.choice(settings) => {
                Step::close()
            }
            Outcome::Submit(index) => Step::effect(
                Next::Close,
                Effect::Choose(self.setting, entries[index].0.unwrap()),
            ),
            _ => Step::stay(),
        }
    }
}

/// Dialog regions shared by drawing and mouse input.
pub struct ModalLayout {
    /// Border and title rectangle.
    pub dialog: Rect,
    /// Active text field, when present.
    pub field: Option<Rect>,
    /// List content without a border, when present.
    pub list: Option<Rect>,
}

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
    card: crate::settings::Card,
}

impl ExportDraft {
    /// File name used for empty fields and directory destinations.
    pub(crate) fn filename(&self) -> PathBuf {
        self.format
            .filename(Some(&self.source), self.card, self.dpi.text().parse().ok())
    }

    pub(crate) fn begin_list(&mut self, dir: PathBuf) {
        self.pending_list = Some(PendingList::Browse(dir));
    }

    pub(crate) fn begin_refresh(&mut self, dir: PathBuf) {
        self.pending_list = Some(PendingList::Refresh(dir));
    }

    pub(crate) fn clear_pending_list(&mut self) {
        self.pending_list = None;
    }

    pub(crate) fn is_refreshing(&self) -> bool {
        matches!(self.pending_list, Some(PendingList::Refresh(_)))
    }

    pub(crate) fn active_dir<'a>(&'a self, current: &'a Path) -> &'a Path {
        match &self.pending_list {
            Some(PendingList::Browse(dir) | PendingList::Refresh(dir)) => dir,
            None => current,
        }
    }
}

/// Path field and directory selection for opening an image.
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

    fn handle_key(&mut self, key: KeyEvent) -> Step {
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
                export.dpi.handle_key(key);
                return Step::stay();
            }
        }
        if matches!(key.code, KeyCode::Up | KeyCode::Down) {
            self.list.handle_key(key, self.entries.len());
            self.typed = false;
            return Step::stay();
        }
        match self.input.handle_key(key) {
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

/// Editable palette and the settings it temporarily replaces.
pub struct Editor {
    /// Palette applied to the live preview.
    pub draft: Preset,
    /// Name, colors, then optional mode.
    pub rows: ListPicker,
    /// Uncommitted name or hex text.
    pub input: Option<TextInput>,
    original: Settings,
    view: View,
}

impl Editor {
    /// Captures the preview before showing an editable draft.
    pub(crate) fn new(ctx: &Ctx<'_>, draft: Preset) -> Self {
        let rows = ListPicker::new(0);
        rows.reset_scroll();
        Self {
            draft,
            rows,
            input: None,
            original: ctx.settings.clone(),
            view: ctx.view,
        }
    }

    /// Rows in the editor list: the name, one per color and the mode.
    fn row_count(&self) -> usize {
        self.draft.colors.len() + 2
    }

    /// Selected editor row, if any.
    pub(crate) fn selected_row(&self) -> Option<usize> {
        self.rows.selected(self.row_count())
    }

    pub(crate) fn on_mode_row(&self) -> bool {
        self.selected_row() == Some(self.row_count() - 1)
    }

    pub(crate) fn can_add(&self) -> bool {
        self.draft.colors.len() < MAX_COLORS
    }

    pub(crate) fn can_remove(&self) -> bool {
        self.selected_row()
            .is_some_and(|row| row > 0 && row < self.row_count() - 1 && self.draft.colors.len() > 1)
    }

    /// Text shown in a name or color row, including any uncommitted edit.
    fn row_text(&self, row: usize) -> &str {
        if let Some(input) = &self.input
            && self.selected_row() == Some(row)
        {
            input.text()
        } else if row == 0 {
            &self.draft.name
        } else {
            &self.draft.colors[row - 1]
        }
    }

    /// Whether the active hex edit can be committed.
    pub fn invalid_hex(&self) -> bool {
        self.selected_row()
            .is_some_and(|row| row > 0 && row <= self.draft.colors.len())
            && self
                .input
                .as_ref()
                .is_some_and(|input| build_palette(&[input.text()]).is_err())
    }

    /// Color for a draft row, including any uncommitted hex edit.
    pub fn swatch_rgb(&self, row: usize) -> Option<[u8; 3]> {
        if !(1..=self.draft.colors.len()).contains(&row) {
            return None;
        }
        build_palette(&[self.row_text(row)])
            .ok()
            .map(|palette| palette[0].rgb)
    }

    // Uses committed values only. The field's own swatch shows the typed color, so partial
    // values such as #123 on the way to #123456 never start a dither.
    fn preview(&self) -> Settings {
        self.original.with_preset(&self.draft)
    }

    fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx<'_>) -> Step {
        let row = self.selected_row().unwrap();
        if let Some(input) = &mut self.input {
            match input.handle_key(key) {
                Outcome::Cancel => {
                    self.input = None;
                    return Step::effect(Next::Stay, Effect::Preview(self.preview()));
                }
                Outcome::Submit(()) => {
                    if row == 0 {
                        if let Err(error) = ctx.palettes.check_name(input.text()) {
                            return Step::notice(error);
                        }
                        self.draft.name = input.text().into();
                    } else if build_palette(&[input.text()]).is_ok() {
                        self.draft.colors[row - 1] = input.text().into();
                    } else {
                        return Step::stay();
                    }
                    self.input = None;
                    return Step::effect(Next::Stay, Effect::Preview(self.preview()));
                }
                Outcome::Consumed => return Step::stay(),
                // An open field keeps every key, so row moves and commands cannot drop or misplace the edit.
                Outcome::Ignored => return Step::stay(),
            }
        }
        let mode_row = self.draft.colors.len() + 1;
        match self.rows.handle_key(key, mode_row + 1) {
            Outcome::Cancel => {
                return Step::effect(
                    Next::Close,
                    Effect::Restore {
                        settings: self.original.clone(),
                        view: self.view,
                    },
                );
            }
            Outcome::Submit(_) if row < mode_row => self.open_input(),
            Outcome::Consumed => self.input = None,
            Outcome::Ignored => match key.code {
                KeyCode::Char('e') if row < mode_row => self.open_input(),
                KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') if self.on_mode_row() => {
                    self.draft.mode = match (
                        self.draft.mode,
                        matches!(key.code, KeyCode::Left | KeyCode::Char('h')),
                    ) {
                        (None, false) | (Some(Mode::Color), true) => Some(Mode::Tone),
                        (Some(Mode::Tone), false) | (None, true) => Some(Mode::Color),
                        _ => None,
                    };
                }
                KeyCode::Char('a') if self.can_add() => {
                    let index = row.min(self.draft.colors.len());
                    self.draft.colors.insert(index, "#888888".into());
                    self.rows = ListPicker::new(index + 1);
                }
                KeyCode::Char('x') if self.can_remove() => {
                    self.draft.colors.remove(row - 1);
                    self.rows = ListPicker::new(row.min(self.draft.colors.len()));
                }
                KeyCode::Char('s') => {
                    return Step::effect(
                        Next::Close,
                        Effect::SavePreset {
                            preset: self.draft.clone(),
                            base: self.original.clone(),
                        },
                    );
                }
                _ => {}
            },
            _ => {}
        }
        Step::effect(Next::Stay, Effect::Preview(self.preview()))
    }

    fn open_input(&mut self) {
        let row = self.selected_row().unwrap();
        self.input = Some(TextInput::new(
            self.row_text(row).to_owned(),
            if row == 0 { MAX_NAME_CHARS } else { 7 },
        ));
    }
}

/// Preset labels shared by dialog measurement and drawing.
pub(crate) fn preset_rows(ctx: &Ctx<'_>) -> Vec<Line<'static>> {
    ctx.palettes
        .iter()
        .map(|preset| {
            Line::raw(format!(
                "{}{}{}",
                if ctx.settings.uses(preset) {
                    "* "
                } else {
                    "  "
                },
                preset.name,
                if preset.builtin { " (built-in)" } else { "" }
            ))
        })
        .collect()
}

/// Template labels or the empty hint shared by dialog measurement and drawing.
pub(crate) fn template_rows(ctx: &Ctx<'_>) -> Vec<Line<'static>> {
    if ctx.templates.is_empty() {
        vec![Line::raw("n: save current settings")]
    } else {
        ctx.templates
            .iter()
            .map(|template| {
                let mut row = format!(
                    "{} | {} | {} | {} | {} {:.2} mm",
                    template.name,
                    template.palette_name,
                    crate::settings::mode_label(template.mode),
                    template.dither.label(),
                    template.card.label,
                    f64::from(template.dot) / 100.0
                );
                if template.margin != 0 {
                    row += &format!(" +{:.1} mm margin", f64::from(template.margin) / 10.0);
                }
                if template.bleed != 0 {
                    row += &format!(" +{} mm bleed", template.bleed);
                }
                Line::raw(row)
            })
            .collect()
    }
}

/// Label before a preset editor row: the name row first, then numbered colors.
pub(crate) fn editor_prefix(row: usize) -> String {
    if row == 0 {
        "Name: ".into()
    } else {
        format!("{row}: ")
    }
}

/// Color sample drawn after a preset editor row.
pub(crate) fn swatch_span([r, g, b]: [u8; 3], style: Style) -> Span<'static> {
    Span::styled("  ██", style.fg(Color::Rgb(r, g, b)))
}

/// Preset editor rows shared by dialog measurement and drawing.
pub(crate) fn editor_rows(editor: &Editor) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    for row in 0..=editor.draft.colors.len() {
        let mut spans = vec![
            Span::raw(editor_prefix(row)),
            Span::raw(editor.row_text(row).to_owned()),
        ];
        if let Some(rgb) = editor.swatch_rgb(row) {
            spans.push(swatch_span(rgb, Style::default()));
        }
        rows.push(Line::from(spans));
    }
    rows.push(Line::raw(format!(
        "Mode: {}",
        editor
            .draft
            .mode
            .map_or("keep", crate::settings::mode_label)
    )));
    rows
}

impl Modal {
    /// Settings the palette editor restores when its draft is abandoned, looking under confirmations.
    pub(crate) fn editor_original(&self) -> Option<&Settings> {
        match self {
            Self::Confirm { back, .. } => back.as_deref()?.editor_original(),
            Self::Editor(editor) => Some(&editor.original),
            _ => None,
        }
    }

    /// Computes dialog and content rectangles without changing selection or scroll.
    pub fn layout(&self, preview: Rect, screen: Rect, ctx: &Ctx<'_>) -> ModalLayout {
        if let Self::Dropdown(dropdown) = self {
            let entries = dropdown.entries();
            let width = entries
                .iter()
                .map(|(_, line)| line.width())
                .max()
                .unwrap_or(0) as u16;
            let visible = screen.height.saturating_sub(2);
            let scrollbar = entries.len() > usize::from(visible) && visible > 2;
            let dialog = Dialog {
                title: dropdown.setting.list_title().unwrap(),
                min_width: 0,
            }
            .anchored_area(
                preview,
                screen,
                (
                    width.saturating_add(u16::from(scrollbar)),
                    entries.len() as u16,
                ),
            );
            return ModalLayout {
                dialog,
                field: None,
                list: Some(Block::bordered().inner(dialog)),
            };
        }
        let (title, width, height) = match self {
            Self::Dropdown(_) => unreachable!(),
            Self::Confirm { question, .. }
            | Self::Presets {
                confirm: Some((question, _)),
                ..
            }
            | Self::Templates {
                confirm: Some((question, _)),
                ..
            } => {
                let lines = question.lines();
                (
                    question.message(),
                    lines.iter().map(Line::width).max().unwrap_or(0),
                    lines.len(),
                )
            }
            Self::OpenFile(picker) => (
                if picker.export.is_some() {
                    "Export"
                } else {
                    "Open image"
                },
                picker
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        Line::raw(&entry.name).width()
                            + if picker.sessions[index] {
                                " [session]".len()
                            } else {
                                usize::from(entry.dir)
                            }
                    })
                    .chain([Line::raw(picker.input.text()).width()])
                    .chain(
                        picker
                            .export
                            .as_ref()
                            .and_then(|export| picker.export_placeholder(export))
                            .map(|path| Line::raw(path.to_string_lossy()).width()),
                    )
                    .max()
                    .unwrap_or(0),
                picker
                    .entries
                    .len()
                    .saturating_add(if picker.export.is_some() { 2 } else { 1 }),
            ),
            Self::Presets { confirm, .. } => (
                confirm
                    .as_ref()
                    .map_or("Presets", |(question, _)| question.message()),
                preset_rows(ctx).iter().map(Line::width).max().unwrap_or(0),
                ctx.palettes.len(),
            ),
            Self::Templates {
                prompt, confirm, ..
            } => (
                confirm.as_ref().map_or(
                    if prompt.is_some() {
                        "Save template"
                    } else {
                        "Templates"
                    },
                    |(question, _)| question.message(),
                ),
                prompt.as_ref().map_or_else(
                    || {
                        template_rows(ctx)
                            .iter()
                            .map(Line::width)
                            .max()
                            .unwrap_or(0)
                    },
                    |input| Line::raw(format!("Name: {}", input.text())).width(),
                ),
                if prompt.is_some() {
                    1
                } else {
                    ctx.templates.len().max(1)
                },
            ),
            Self::Editor(editor) => {
                let width = editor_rows(editor)
                    .iter()
                    .map(Line::width)
                    .max()
                    .unwrap_or(0);
                ("Preset editor", width, editor.row_count())
            }
        };
        let lay_out = |width: usize| {
            let dialog = Dialog {
                title,
                min_width: 28,
            }
            .area(
                preview,
                screen,
                (
                    width.min(u16::MAX as usize) as u16,
                    height.min(u16::MAX as usize) as u16,
                ),
            );
            let inner = Block::bordered().inner(dialog);
            let (field, list) = match self {
                Self::Confirm { .. }
                | Self::Presets {
                    confirm: Some(_), ..
                }
                | Self::Templates {
                    confirm: Some(_), ..
                } => (None, None),
                Self::OpenFile(picker) => {
                    let [field, list] = Layout::vertical([
                        Constraint::Length(if picker.export.is_some() { 2 } else { 1 }),
                        Constraint::Min(0),
                    ])
                    .areas(inner);
                    (Some(field), Some(list))
                }
                Self::Templates {
                    prompt: Some(_), ..
                } => (
                    (inner.width > 2 && inner.height > 0)
                        .then(|| Rect::new(inner.x + 2, inner.y, inner.width - 2, 1)),
                    None,
                ),
                Self::Editor(editor) => {
                    let field = editor.input.as_ref().and_then(|_| {
                        let row = editor.rows.selected_row(inner, None, editor.row_count())?;
                        (row.width > 2).then(|| Rect::new(row.x + 2, row.y, row.width - 2, 1))
                    });
                    (field, Some(inner))
                }
                _ => (None, Some(inner)),
            };
            ModalLayout {
                dialog,
                field,
                list,
            }
        };
        let layout = lay_out(width);
        // Mirrors ListPicker's scrollbar rule so the scrollbar column does not clip text.
        if layout
            .list
            .is_some_and(|list| self.rows(ctx) > usize::from(list.height) && list.height > 2)
        {
            lay_out(width.saturating_add(1))
        } else {
            layout
        }
    }

    fn rows(&self, ctx: &Ctx<'_>) -> usize {
        match self {
            Self::Dropdown(dropdown) => dropdown.entries().len(),
            Self::Confirm { .. } => 0,
            Self::OpenFile(picker) => picker.entries.len(),
            Self::Presets { .. } => ctx.palettes.len(),
            Self::Templates { .. } => ctx.templates.len(),
            Self::Editor(editor) => editor.row_count(),
        }
    }

    /// Current list selection and whether the open path field is active.
    pub(crate) fn selection(&self, ctx: &Ctx<'_>) -> (Option<usize>, bool) {
        let rows = self.rows(ctx);
        match self {
            Self::Dropdown(dropdown) => (dropdown.list.selected(rows), false),
            Self::Confirm { .. } => (None, false),
            Self::OpenFile(picker) => (picker.list.selected(rows), picker.typed),
            Self::Presets { list, .. } | Self::Templates { list, .. } => {
                (list.selected(rows), false)
            }
            Self::Editor(editor) => (editor.rows.selected(rows), false),
        }
    }

    /// Routes list mouse outcomes through the same actions as keyboard input.
    pub fn handle_mouse(&mut self, mouse: MouseEvent, ctx: Ctx<'_>) -> Step {
        if let Self::Dropdown(dropdown) = self {
            let len = dropdown.entries().len();
            let before = dropdown.list.selected(len).unwrap();
            let outcome = dropdown.list.handle_mouse(mouse, len);
            return dropdown.outcome(
                outcome,
                before,
                if mouse.kind == ratatui::crossterm::event::MouseEventKind::ScrollUp {
                    -1
                } else {
                    1
                },
                matches!(
                    mouse.kind,
                    ratatui::crossterm::event::MouseEventKind::Down(_)
                ),
                ctx.settings,
            );
        }
        let rows = self.rows(&ctx);
        let outcome = match self {
            Self::OpenFile(picker) => {
                let outcome = picker.list.handle_mouse(mouse, rows);
                if matches!(outcome, Outcome::Consumed | Outcome::Submit(_)) {
                    picker.typed = false;
                }
                outcome
            }
            Self::Presets {
                list,
                confirm: None,
            } => list.handle_mouse(mouse, rows),
            Self::Templates {
                list,
                prompt: None,
                confirm: None,
            } => list.handle_mouse(mouse, rows),
            Self::Editor(editor) if editor.input.is_none() => editor.rows.handle_mouse(mouse, rows),
            _ => return Step::stay(),
        };
        match outcome {
            Outcome::Submit(_) => {
                self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), ctx)
            }
            Outcome::Consumed => {
                if let Self::Editor(editor) = self {
                    Step::effect(Next::Stay, Effect::Preview(editor.preview()))
                } else {
                    Step::stay()
                }
            }
            _ => Step::stay(),
        }
    }

    /// Opens fixed choices with the cursor on the current value.
    pub fn dropdown(setting: Setting, settings: &Settings) -> Option<Self> {
        let current = setting.choice(settings)?;
        if !setting.is_active(settings) {
            return None;
        }
        let mut dropdown = Dropdown {
            setting,
            list: ListPicker::new(0),
        };
        let row = dropdown
            .entries()
            .iter()
            .position(|(index, _)| *index == Some(current))
            .unwrap();
        dropdown.list.select(row);
        Some(Self::Dropdown(dropdown))
    }

    /// Opens a path field while the event loop loads the starting directory.
    /// `generation` tells this dialog apart from earlier ones for late IO results.
    pub fn open_file(start: PathBuf, generation: u64) -> Self {
        Self::file_picker(start, generation, None)
    }

    /// Opens the shared picker with a suggested export name.
    pub(crate) fn export_file(
        start: PathBuf,
        generation: u64,
        source: PathBuf,
        card: crate::settings::Card,
    ) -> Self {
        Self::file_picker(
            start,
            generation,
            Some(ExportDraft {
                pending_list: None,
                format: Format::Png,
                dpi: TextInput::new("", 32),
                editing_dpi: false,
                source,
                card,
            }),
        )
    }

    fn file_picker(start: PathBuf, generation: u64, export: Option<ExportDraft>) -> Self {
        Self::OpenFile(Box::new(FilePicker {
            input: TextInput::new(
                if export.is_some() {
                    String::new()
                } else {
                    start.join("").display().to_string()
                },
                PATH_MAX_CHARS,
            ),
            list: ListPicker::new(0),
            dir: start,
            entries: Vec::new(),
            sessions: Vec::new(),
            typed: export.is_some(),
            export,
            generation,
        }))
    }

    /// Active text field, excluding prompts behind a confirmation.
    pub fn text_input_mut(&mut self) -> Option<&mut TextInput> {
        match self {
            Self::OpenFile(picker) => match &mut picker.export {
                Some(export) if export.editing_dpi => Some(&mut export.dpi),
                _ => Some(&mut picker.input),
            },
            Self::Templates {
                prompt,
                confirm: None,
                ..
            } => prompt.as_mut(),
            Self::Editor(editor) => editor.input.as_mut(),
            _ => None,
        }
    }

    /// Inserts pasted text into the active field, recognizing dropped paths.
    pub fn paste(&mut self, text: &str) {
        if let Self::OpenFile(picker) = self
            && !picker.export.as_ref().is_some_and(|e| e.editing_dpi)
        {
            picker.typed = true;
            if let Some(path) = rthid_io::paste::dropped_path(text) {
                picker.input = TextInput::new(path.to_string_lossy(), PATH_MAX_CHARS);
                return;
            }
        }
        if let Some(input) = self.text_input_mut() {
            input.insert_str(text);
        }
    }

    /// Opens on the current preset, or the first preset for detached colors.
    pub fn presets(settings: &Settings, palettes: &Palettes) -> Self {
        let list = ListPicker::new(palettes.find(settings.palette.name()).unwrap_or(0));
        list.reset_scroll();
        Self::Presets {
            list,
            confirm: None,
        }
    }

    /// Opens the saved settings list at the first entry.
    pub fn templates() -> Self {
        let list = ListPicker::new(0);
        list.reset_scroll();
        Self::Templates {
            list,
            prompt: None,
            confirm: None,
        }
    }

    /// Key descriptions for the component currently receiving input.
    pub fn hints(&self, ctx: &Ctx<'_>) -> Vec<Hint> {
        match self {
            Self::Dropdown(_) => vec![ListPicker::MOVE, ListPicker::SUBMIT, ListPicker::CANCEL],
            Self::Confirm { question, .. } => question.hints().to_vec(),
            Self::OpenFile(picker) => {
                if let Some(export) = &picker.export {
                    let mut hints = vec![
                        Hint::new("Enter", "export"),
                        ListPicker::CANCEL,
                        Hint::new("Tab/BackTab", "format"),
                    ];
                    if export.format != Format::Svg {
                        hints.push(Hint::new("F2", "path/DPI"));
                    }
                    if !export.editing_dpi && !picker.entries.is_empty() {
                        hints.push(Hint::new("Up/Down", "select"));
                    }
                    return hints;
                }
                let listed = !picker.entries.is_empty();
                [
                    (picker.typed || listed).then_some(Hint::new("Enter", "open")),
                    Some(ListPicker::CANCEL),
                    listed.then_some(Hint::new("Up/Down", "select")),
                    Some(TextInput::CURSOR),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Self::Presets {
                confirm: Some((question, _)),
                ..
            }
            | Self::Templates {
                confirm: Some((question, _)),
                ..
            } => question.hints().to_vec(),
            Self::Presets { .. } => vec![
                Hint {
                    label: "apply",
                    ..ListPicker::SUBMIT
                },
                ListPicker::CANCEL,
                ListPicker::MOVE,
                Hint::new("n", "new"),
                Hint::new("e", "edit"),
                Hint::new("x", "delete"),
            ],
            Self::Templates {
                prompt: Some(_), ..
            } => vec![
                Hint {
                    label: "save",
                    ..TextInput::SUBMIT
                },
                Hint {
                    label: "back",
                    ..TextInput::CANCEL
                },
                TextInput::CURSOR,
            ],
            Self::Templates { .. } => {
                let listed = !ctx.templates.is_empty();
                [
                    listed.then_some(Hint {
                        label: "apply",
                        ..ListPicker::SUBMIT
                    }),
                    Some(ListPicker::CANCEL),
                    listed.then_some(ListPicker::MOVE),
                    Some(Hint::new("n", "save current")),
                    listed.then_some(Hint::new("x", "delete")),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Self::Editor(editor) if editor.input.is_some() => vec![
                Hint {
                    label: "commit",
                    ..TextInput::SUBMIT
                },
                Hint {
                    label: "cancel edit",
                    ..TextInput::CANCEL
                },
                TextInput::CURSOR,
            ],
            Self::Editor(editor) => [
                (!editor.on_mode_row()).then_some(Hint::new("Enter/e", "edit")),
                Some(Hint {
                    label: "cancel",
                    ..ListPicker::CANCEL
                }),
                editor
                    .on_mode_row()
                    .then_some(Hint::new("Left/Right h/l", "mode")),
                Some(Hint::new("s", "save")),
                Some(Hint {
                    label: "row",
                    ..ListPicker::MOVE
                }),
                editor.can_add().then_some(Hint::new("a", "add")),
                editor.can_remove().then_some(Hint::new("x", "remove")),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }

    // TODO: Route keys to an open text field here for every dialog once more fields exist.
    // The editor and the template prompt each implement that capture today.
    /// Handles component outcomes without mutating application state.
    pub fn handle_key(&mut self, key: KeyEvent, ctx: Ctx<'_>) -> Step {
        // Releases must not change whether the file picker submits its field or list.
        if key.kind == KeyEventKind::Release {
            return Step::stay();
        }
        if let Self::Confirm {
            question,
            action,
            back,
        } = self
        {
            return match question.handle_key(key) {
                Outcome::Submit(()) => Step::effect(
                    back.take()
                        .map_or(Next::Close, |modal| Next::Replace(*modal)),
                    *action.take().unwrap(),
                ),
                Outcome::Cancel => Step {
                    next: back
                        .take()
                        .map_or(Next::Close, |modal| Next::Replace(*modal)),
                    effect: None,
                },
                _ => Step::stay(),
            };
        }
        let confirm = match self {
            Self::Dropdown(dropdown) => {
                let len = dropdown.entries().len();
                let before = dropdown.list.selected(len).unwrap();
                let outcome = dropdown.list.handle_key(key, len);
                return dropdown.outcome(
                    outcome,
                    before,
                    if matches!(key.code, KeyCode::Up | KeyCode::Char('k')) {
                        -1
                    } else {
                        1
                    },
                    false,
                    ctx.settings,
                );
            }
            Self::OpenFile(picker) => return picker.handle_key(key),
            Self::Presets { confirm, .. } | Self::Templates { confirm, .. } => confirm,
            Self::Editor(editor) => return editor.handle_key(key, &ctx),
            Self::Confirm { .. } => unreachable!(),
        };
        if let Some((question, _)) = confirm {
            match question.handle_key(key) {
                Outcome::Submit(()) => {
                    let (_, action) = confirm.take().unwrap();
                    return match action {
                        OnYes::RemovePreset(i) => Step::effect(Next::Stay, Effect::RemovePreset(i)),
                        OnYes::RemoveTemplate(i) => {
                            Step::effect(Next::Stay, Effect::RemoveTemplate(i))
                        }
                        OnYes::OverwriteTemplate(name) => {
                            Step::effect(Next::Close, Effect::SaveTemplate(name))
                        }
                    };
                }
                Outcome::Cancel => *confirm = None,
                _ => {}
            }
            return Step::stay();
        }
        match self {
            Self::Presets { list, confirm } => match list.handle_key(key, ctx.palettes.len()) {
                Outcome::Cancel => {
                    return Step::close();
                }
                Outcome::Submit(i) => {
                    return Step::effect(
                        Next::Close,
                        Effect::Preview(ctx.settings.with_preset(ctx.palettes.get(i).unwrap())),
                    );
                }
                Outcome::Ignored => match key.code {
                    KeyCode::Char('n' | 'e') => {
                        let draft = if key.code == KeyCode::Char('n') {
                            Preset {
                                name: String::new(),
                                colors: ctx.settings.palette.hex().to_vec(),
                                mode: None,
                                builtin: false,
                            }
                        } else {
                            let Some(preset) = list
                                .selected(ctx.palettes.len())
                                .and_then(|i| ctx.palettes.get(i))
                            else {
                                return Step::stay();
                            };
                            let mut preset = preset.clone();
                            if preset.builtin {
                                preset.name.push_str(" copy");
                            }
                            preset.builtin = false;
                            preset
                        };
                        let editor = Editor::new(&ctx, draft);
                        let preview = editor.preview();
                        return Step::effect(
                            Next::Replace(Self::Editor(Box::new(editor))),
                            Effect::Preview(preview),
                        );
                    }
                    KeyCode::Char('x') => {
                        let Some(preset) = list
                            .selected(ctx.palettes.len())
                            .and_then(|i| ctx.palettes.get(i))
                        else {
                            return Step::stay();
                        };
                        if preset.builtin {
                            return Step::notice("built-in presets cannot be removed".into());
                        }
                        *confirm = Some((
                            Confirm::new("Delete preset?").yes_label("delete"),
                            OnYes::RemovePreset(preset.name.clone()),
                        ));
                    }
                    _ => {}
                },
                _ => {}
            },
            Self::Templates {
                list,
                prompt,
                confirm,
            } => {
                if let Some(input) = prompt {
                    match input.handle_key(key) {
                        Outcome::Cancel => *prompt = None,
                        Outcome::Submit(()) => {
                            if let Err(error) = validate_name(input.text(), "template") {
                                return Step::notice(error);
                            }
                            if ctx.templates.find(input.text()).is_some() {
                                *confirm = Some((
                                    Confirm::new("Overwrite template?").yes_label("overwrite"),
                                    OnYes::OverwriteTemplate(input.text().into()),
                                ));
                            } else {
                                return Step::effect(
                                    Next::Close,
                                    Effect::SaveTemplate(input.text().into()),
                                );
                            }
                        }
                        _ => {}
                    }
                } else {
                    match list.handle_key(key, ctx.templates.len()) {
                        Outcome::Cancel => {
                            return Step::close();
                        }
                        Outcome::Submit(i) => {
                            return match ctx.templates.get(i).unwrap().apply(ctx.settings) {
                                Ok(settings) => {
                                    Step::effect(Next::Close, Effect::Preview(settings))
                                }
                                Err(error) => Step::notice(error),
                            };
                        }
                        Outcome::Ignored => match key.code {
                            KeyCode::Char('n') => {
                                *prompt = Some(TextInput::new("", MAX_NAME_CHARS))
                            }
                            KeyCode::Char('x') => {
                                let Some(template) = list
                                    .selected(ctx.templates.len())
                                    .and_then(|i| ctx.templates.get(i))
                                else {
                                    return Step::stay();
                                };
                                *confirm = Some((
                                    Confirm::new("Delete template?").yes_label("delete"),
                                    OnYes::RemoveTemplate(template.name.clone()),
                                ));
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            Self::Dropdown(_) | Self::Editor(_) | Self::OpenFile(_) | Self::Confirm { .. } => {
                unreachable!()
            }
        }
        Step::stay()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{settings::Template, test_support::key};
    use ratatui::crossterm::event::KeyModifiers;

    fn mouse(kind: ratatui::crossterm::event::MouseEventKind, area: Rect, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column: area.x,
            row: area.y + row,
            modifiers: KeyModifiers::NONE,
        }
    }

    struct Harness {
        palettes: Palettes,
        templates: Templates,
        settings: Settings,
    }

    impl Default for Harness {
        fn default() -> Self {
            Self {
                palettes: Palettes::builtin(),
                templates: Templates::default(),
                settings: Settings::default(),
            }
        }
    }

    impl Harness {
        fn ctx(&self) -> Ctx<'_> {
            Ctx {
                palettes: &self.palettes,
                templates: &self.templates,
                settings: &self.settings,
                view: View::Original,
            }
        }

        fn press(&self, modal: &mut Modal, code: KeyCode) -> Step {
            modal.handle_key(key(code), self.ctx())
        }
    }

    #[test]
    fn dropdown_skips_headers_and_mouse_never_selects_them() {
        use ratatui::{
            buffer::Buffer,
            crossterm::event::{MouseButton, MouseEventKind},
        };
        let harness = Harness::default();
        let settings = &harness.settings;
        let context = || harness.ctx();
        let mut modal = Modal::dropdown(Setting::Dither, settings).unwrap();
        let selected = |modal: &Modal| {
            let Modal::Dropdown(dropdown) = modal else {
                panic!("dropdown expected")
            };
            dropdown.entries()[dropdown.list.selected(dropdown.entries().len()).unwrap()]
                .0
                .unwrap()
        };
        assert_eq!(selected(&modal), 0);
        modal.handle_key(key(KeyCode::Up), context());
        assert_eq!(selected(&modal), 0);
        for expected in 1..Dither::ALL.len() {
            let step = modal.handle_key(key(KeyCode::Char('j')), context());
            assert!(step.effect.is_none());
            assert_eq!(selected(&modal), expected);
        }
        modal.handle_key(key(KeyCode::Down), context());
        assert_eq!(selected(&modal), Dither::ALL.len() - 1);
        for expected in (0..Dither::ALL.len() - 1).rev() {
            modal.handle_key(key(KeyCode::Char('k')), context());
            assert_eq!(selected(&modal), expected);
        }
        let area = Rect::new(0, 0, 25, 12);
        let Modal::Dropdown(dropdown) = &modal else {
            unreachable!()
        };
        dropdown.list.render(
            dropdown.entries().into_iter().map(|(_, line)| line),
            None,
            Style::default(),
            area,
            &mut Buffer::empty(area),
        );
        let click = |row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(modal.handle_mouse(click(6), context()).effect.is_none());
        assert_eq!(selected(&modal), 0);
        assert!(modal.handle_mouse(click(7), context()).effect.is_none());
        assert_eq!(selected(&modal), 5);
        assert!(matches!(
            modal.handle_mouse(click(7), context()).effect,
            Some(Effect::Choose(Setting::Dither, 5))
        ));
        let outside = modal.handle_mouse(click(20), context());
        assert!(outside.effect.is_none() && matches!(outside.next, Next::Stay));
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            ..click(7)
        };
        assert!(modal.handle_mouse(wheel, context()).effect.is_none());
        assert_eq!(selected(&modal), 4);
    }

    #[test]
    fn dropdown_confirming_current_value_closes_without_effect() {
        use ratatui::{
            buffer::Buffer,
            crossterm::event::{MouseButton, MouseEventKind},
        };
        let harness = Harness::default();
        let settings = &harness.settings;
        let context = || harness.ctx();
        for setting in [Setting::Dither, Setting::Card, Setting::Mode] {
            let mut modal = Modal::dropdown(setting, settings).unwrap();
            let step = modal.handle_key(key(KeyCode::Enter), context());
            assert!(matches!(step.next, Next::Close));
            assert!(step.effect.is_none());
            let Modal::Dropdown(dropdown) = &modal else {
                unreachable!()
            };
            let entries = dropdown.entries();
            let selected = dropdown.list.selected(entries.len()).unwrap();
            let area = Rect::new(0, 0, 25, 16);
            dropdown.list.render(
                entries.into_iter().map(|(_, line)| line),
                None,
                Style::default(),
                area,
                &mut Buffer::empty(area),
            );
            let step = modal.handle_mouse(
                mouse(
                    MouseEventKind::Down(MouseButton::Left),
                    area,
                    selected as u16,
                ),
                context(),
            );
            assert!(matches!(step.next, Next::Close));
            assert!(step.effect.is_none());
        }
    }

    #[test]
    fn session_directories_open_on_enter_and_click() {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let temp = tempfile::tempdir().unwrap();
        let session = temp.path().join("photo.rthid");
        std::fs::create_dir(&session).unwrap();
        std::fs::write(session.join("manifest.toml"), "version = 1").unwrap();
        let harness = Harness::default();
        let context = || harness.ctx();
        let mut modal = Modal::open_file(temp.path().to_path_buf(), 1);
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.set_listing(
            temp.path().to_path_buf(),
            vec![Entry {
                file_name: "photo.rthid".into(),
                name: "photo.rthid".into(),
                dir: true,
            }],
        );
        std::fs::remove_file(session.join("manifest.toml")).unwrap();
        assert_eq!(picker.sessions, [true]);
        let step = modal.handle_key(key(KeyCode::Enter), context());
        assert!(
            matches!(step.effect, Some(Effect::Open(path, _)) if path == std::path::Path::new("photo.rthid"))
        );
        let area = modal
            .layout(
                Rect::new(0, 0, 80, 24),
                Rect::new(0, 0, 100, 30),
                &context(),
            )
            .list
            .unwrap();
        let Modal::OpenFile(picker) = &modal else {
            unreachable!()
        };
        picker.list.render(
            [Line::raw("photo.rthid [session]")],
            None,
            Style::default(),
            area,
            &mut ratatui::buffer::Buffer::empty(area),
        );
        let step = modal.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), area, 0),
            context(),
        );
        assert!(
            matches!(step.effect, Some(Effect::Open(path, _)) if path == std::path::Path::new("photo.rthid"))
        );
    }

    #[test]
    fn open_mouse_selects_submits_and_scrolls() {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let harness = Harness::default();
        let context = || harness.ctx();
        let mut modal = Modal::open_file("/images".into(), 1);
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.set_listing(
            "/images".into(),
            vec![
                Entry {
                    file_name: "album".into(),
                    name: "album".into(),
                    dir: true,
                },
                Entry {
                    file_name: "photo.png".into(),
                    name: "photo.png".into(),
                    dir: false,
                },
            ],
        );
        picker.typed = true;
        let layout = modal.layout(
            Rect::new(0, 0, 80, 24),
            Rect::new(0, 0, 100, 30),
            &context(),
        );
        let area = layout.list.unwrap();
        let Modal::OpenFile(picker) = &modal else {
            unreachable!()
        };
        picker.list.render(
            picker.entries.iter().map(|entry| Line::raw(&entry.name)),
            None,
            Style::default(),
            area,
            &mut ratatui::buffer::Buffer::empty(area),
        );
        let click = |row| mouse(MouseEventKind::Down(MouseButton::Left), area, row);
        assert!(modal.handle_mouse(click(1), context()).effect.is_none());
        assert!(
            matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(1) && !p.typed)
        );
        let step = modal.handle_mouse(click(1), context());
        assert!(
            matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
        );
        modal.handle_mouse(mouse(MouseEventKind::ScrollUp, area, 0), context());
        assert!(
            matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(0))
        );
        assert!(
            matches!(modal.handle_mouse(click(0), context()).effect, Some(Effect::ListDir(path)) if path == std::path::Path::new("/images/album"))
        );
        modal.handle_mouse(mouse(MouseEventKind::ScrollDown, area, 0), context());
        assert!(
            matches!(&modal, Modal::OpenFile(p) if p.list.selected(p.entries.len()) == Some(1))
        );
        let outside = mouse(MouseEventKind::Down(MouseButton::Left), layout.dialog, 0);
        assert!(modal.handle_mouse(outside, context()).effect.is_none());
    }

    #[test]
    fn preset_mouse_click_again_applies_selection() {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let harness = Harness::default();
        let (palettes, settings) = (&harness.palettes, &harness.settings);
        let context = || harness.ctx();
        let mut modal = Modal::presets(settings, palettes);
        let layout = modal.layout(
            Rect::new(0, 0, 80, 24),
            Rect::new(0, 0, 100, 30),
            &context(),
        );
        let area = layout.list.unwrap();
        let Modal::Presets { list, .. } = &modal else {
            unreachable!()
        };
        list.render(
            (0..palettes.len()).map(|_| Line::default()),
            None,
            Style::default(),
            area,
            &mut ratatui::buffer::Buffer::empty(area),
        );
        let click = mouse(MouseEventKind::Down(MouseButton::Left), area, 1);
        assert!(modal.handle_mouse(click, context()).effect.is_none());
        let step = modal.handle_mouse(click, context());
        assert!(matches!(step.next, Next::Close));
        assert!(
            matches!(step.effect, Some(Effect::Preview(s)) if s == settings.with_preset(palettes.get(1).unwrap()))
        );
        let Modal::Presets { confirm, .. } = &mut modal else {
            unreachable!()
        };
        *confirm = Some((
            Confirm::new("Delete preset?").yes_label("delete"),
            OnYes::RemovePreset("Paper".into()),
        ));
        let step = modal.handle_mouse(click, context());
        assert!(step.effect.is_none());
        assert!(matches!(step.next, Next::Stay));
        assert!(matches!(
            modal,
            Modal::Presets {
                confirm: Some(_),
                ..
            }
        ));
    }

    fn listed_open_file() -> (Harness, Modal) {
        let harness = Harness::default();
        let mut modal = Modal::open_file(PathBuf::from("/images"), 1);
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.set_listing(
            PathBuf::from("/images"),
            vec![
                Entry {
                    file_name: "..".into(),
                    name: "..".into(),
                    dir: true,
                },
                Entry {
                    file_name: "album".into(),
                    name: "album".into(),
                    dir: true,
                },
                Entry {
                    file_name: "photo.png".into(),
                    name: "photo.png".into(),
                    dir: false,
                },
            ],
        );
        (harness, modal)
    }

    #[test]
    fn open_file_ignores_key_releases() {
        let (harness, mut modal) = listed_open_file();
        let Modal::OpenFile(picker) = &modal else {
            unreachable!()
        };
        assert_eq!(picker.list.selected(picker.entries.len()), Some(1));
        assert_eq!(picker.input.text(), "/images/");
        let mut release = key(KeyCode::Char('a'));
        release.kind = KeyEventKind::Release;
        modal.handle_key(release, harness.ctx());
        assert!(matches!(&modal, Modal::OpenFile(picker) if !picker.typed));
    }

    #[test]
    fn open_file_routes_selected_directories_and_files() {
        let (harness, mut modal) = listed_open_file();
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(matches!(step.next, Next::Stay));
        assert!(
            matches!(step.effect, Some(Effect::ListDir(path)) if path == std::path::Path::new("/images/album"))
        );
        modal.handle_key(key(KeyCode::Down), harness.ctx());
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(
            matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
        );
        modal.handle_key(key(KeyCode::Up), harness.ctx());
        modal.handle_key(key(KeyCode::Char('j')), harness.ctx());
        let Modal::OpenFile(picker) = &modal else {
            unreachable!()
        };
        assert_eq!(picker.list.selected(picker.entries.len()), Some(1));
        assert_eq!(picker.input.text(), "/images/j");
    }

    #[test]
    fn open_file_routes_typed_text_then_returns_to_selection() {
        let (harness, mut modal) = listed_open_file();
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.input = TextInput::new("~/raw path.png", PATH_MAX_CHARS);
        picker.typed = true;
        let mut release = key(KeyCode::Down);
        release.kind = KeyEventKind::Release;
        modal.handle_key(release, harness.ctx());
        assert!(matches!(&modal, Modal::OpenFile(picker) if picker.typed));
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(matches!(step.next, Next::Stay));
        assert!(
            matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("~/raw path.png") && dir == std::path::Path::new("/images"))
        );
        modal.handle_key(key(KeyCode::Down), harness.ctx());
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(
            matches!(step.effect, Some(Effect::Open(path, dir)) if path == std::path::Path::new("photo.png") && dir == std::path::Path::new("/images"))
        );
    }

    #[test]
    fn open_file_handles_parent_only_and_empty_listings() {
        let (harness, mut modal) = listed_open_file();
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.set_listing(
            PathBuf::from("/empty"),
            vec![Entry {
                file_name: "..".into(),
                name: "..".into(),
                dir: true,
            }],
        );
        assert_eq!(picker.list.selected(picker.entries.len()), Some(0));
        picker.set_listing(PathBuf::from("/empty"), vec![]);
        assert_eq!(picker.list.selected(picker.entries.len()), None);
        assert_eq!(picker.list.offset(), 0);
        assert!(!picker.typed);
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(matches!(step.next, Next::Stay));
        assert!(step.effect.is_none());
        assert!(matches!(
            modal.handle_key(key(KeyCode::Esc), harness.ctx()).next,
            Next::Close
        ));
    }

    #[test]
    #[cfg(unix)]
    fn open_file_preserves_non_utf8_file_names() {
        use std::os::unix::ffi::OsStringExt;
        let harness = Harness::default();
        let file_name = std::ffi::OsString::from_vec(b"photo-\xff.png".to_vec());
        let mut modal = Modal::open_file("/images".into(), 1);
        let Modal::OpenFile(picker) = &mut modal else {
            unreachable!()
        };
        picker.set_listing(
            "/images".into(),
            vec![Entry {
                name: file_name.to_string_lossy().into_owned(),
                file_name: file_name.clone(),
                dir: false,
            }],
        );
        let step = modal.handle_key(key(KeyCode::Enter), harness.ctx());
        assert!(
            matches!(step.effect, Some(Effect::Open(path, _)) if path.as_os_str() == file_name)
        );
    }

    #[test]
    fn editor_rejects_invalid_input_previews_colors_and_restores_snapshot() {
        let mut harness = Harness::default();
        harness.settings.tone.brightness = 0.2;
        let original = harness.settings.clone();
        let mut modal = Modal::presets(&harness.settings, &harness.palettes);
        let step = modal.handle_key(key(KeyCode::Char('n')), harness.ctx());
        let Next::Replace(mut modal) = step.next else {
            panic!("expected editor")
        };
        harness.press(&mut modal, KeyCode::Enter);
        assert!(matches!(
            harness.press(&mut modal, KeyCode::Enter).effect,
            Some(Effect::Notice(_))
        ));
        assert!(matches!(&modal, Modal::Editor(e) if e.input.is_some()));
        for c in "Paper".chars() {
            harness.press(&mut modal, KeyCode::Char(c));
        }
        harness.press(&mut modal, KeyCode::Enter);
        harness.press(&mut modal, KeyCode::Down);
        harness.press(&mut modal, KeyCode::Char('e'));
        for _ in 0..4 {
            harness.press(&mut modal, KeyCode::Backspace);
        }
        for c in "oops".chars() {
            harness.press(&mut modal, KeyCode::Char(c));
        }
        harness.press(&mut modal, KeyCode::Enter);
        assert!(
            matches!(&modal, Modal::Editor(e) if e.invalid_hex() && e.input.is_some() && e.draft.colors[0] == "#000")
        );
        for _ in 0..4 {
            harness.press(&mut modal, KeyCode::Backspace);
        }
        // Typing previews nothing until the value is committed.
        for c in "#123456".chars() {
            let step = harness.press(&mut modal, KeyCode::Char(c));
            assert!(step.effect.is_none());
        }
        // Row moves and commands must not drop or misplace an open edit.
        harness.press(&mut modal, KeyCode::Down);
        modal.handle_key(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            harness.ctx(),
        );
        assert!(
            matches!(&modal, Modal::Editor(e) if e.rows.selected(e.draft.colors.len() + 2) == Some(1) && e.draft.colors.len() == 2 && e.input.as_ref().is_some_and(|i| i.text() == "#123456"))
        );
        let step = harness.press(&mut modal, KeyCode::Enter);
        assert!(matches!(step.effect, Some(Effect::Preview(s)) if s.palette.hex()[0] == "#123456"));
        assert!(
            matches!(&modal, Modal::Editor(e) if e.input.is_none() && e.draft.colors[0] == "#123456")
        );
        harness.press(&mut modal, KeyCode::Enter);
        harness.press(&mut modal, KeyCode::Esc);
        assert!(matches!(&modal, Modal::Editor(e) if e.input.is_none()));
        let step = harness.press(&mut modal, KeyCode::Esc);
        assert!(matches!(step.next, Next::Close));
        assert!(
            matches!(step.effect, Some(Effect::Restore { settings, view: View::Original }) if settings == original)
        );
    }

    #[test]
    fn editor_keeps_color_bounds_and_cycles_mode() {
        let harness = Harness::default();
        let mut editor = Editor::new(&harness.ctx(), harness.palettes.get(0).unwrap().clone());
        for _ in 0..20 {
            editor.handle_key(key(KeyCode::Char('a')), &harness.ctx());
        }
        assert_eq!(editor.draft.colors.len(), MAX_COLORS);
        for _ in 0..20 {
            editor.handle_key(key(KeyCode::Char('x')), &harness.ctx());
        }
        assert_eq!(editor.draft.colors, ["#888888"]);
        editor.handle_key(key(KeyCode::Down), &harness.ctx());
        for expected in [Some(Mode::Tone), Some(Mode::Color), None] {
            editor.handle_key(key(KeyCode::Char('l')), &harness.ctx());
            assert_eq!(editor.draft.mode, expected);
        }
        editor.handle_key(key(KeyCode::Char('h')), &harness.ctx());
        assert_eq!(editor.draft.mode, Some(Mode::Color));
    }

    #[test]
    fn preset_confirmation_protects_builtins_and_retains_selection() {
        let mut harness = Harness::default();
        let index = harness
            .palettes
            .upsert(Preset {
                name: "Paper".into(),
                colors: vec!["#123".into()],
                mode: None,
                builtin: false,
            })
            .unwrap();
        let mut modal = Modal::presets(&harness.settings, &harness.palettes);
        assert!(
            matches!(harness.press(&mut modal, KeyCode::Char('x')).effect, Some(Effect::Notice(message)) if message.contains("built-in"))
        );
        for _ in 0..index {
            harness.press(&mut modal, KeyCode::Down);
        }
        harness.press(&mut modal, KeyCode::Char('x'));
        let mut release = key(KeyCode::Char('y'));
        release.kind = KeyEventKind::Release;
        assert!(modal.handle_key(release, harness.ctx()).effect.is_none());
        harness.press(&mut modal, KeyCode::Char('k'));
        assert!(
            matches!(&modal, Modal::Presets { list, confirm: None } if list.selected(harness.palettes.len()) == Some(index))
        );
        harness.press(&mut modal, KeyCode::Char('x'));
        assert!(
            matches!(harness.press(&mut modal, KeyCode::Char('y')).effect, Some(Effect::RemovePreset(name)) if name == "Paper")
        );
    }

    #[test]
    fn template_overwrite_cancel_retains_text_cursor_and_list_selection() {
        let mut harness = Harness::default();
        for name in ["First", "Zine"] {
            harness
                .templates
                .upsert(Template::capture(name.into(), &harness.settings))
                .unwrap();
        }
        let mut modal = Modal::templates();
        harness.press(&mut modal, KeyCode::Down);
        harness.press(&mut modal, KeyCode::Char('n'));
        assert!(matches!(
            harness.press(&mut modal, KeyCode::Enter).effect,
            Some(Effect::Notice(_))
        ));
        for c in "Zine".chars() {
            harness.press(&mut modal, KeyCode::Char(c));
        }
        harness.press(&mut modal, KeyCode::Left);
        harness.press(&mut modal, KeyCode::Left);
        harness.press(&mut modal, KeyCode::Enter);
        assert!(matches!(
            &modal,
            Modal::Templates {
                confirm: Some(_),
                ..
            }
        ));
        harness.press(&mut modal, KeyCode::Esc);
        assert!(
            matches!(&modal, Modal::Templates { list, prompt: Some(input), confirm: None } if input.text() == "Zine" && list.selected(harness.templates.len()) == Some(1))
        );
        harness.press(&mut modal, KeyCode::Char('!'));
        assert!(
            matches!(&modal, Modal::Templates { prompt: Some(input), .. } if input.text() == "Zi!ne")
        );
        harness.press(&mut modal, KeyCode::Backspace);
        harness.press(&mut modal, KeyCode::Enter);
        let step = harness.press(&mut modal, KeyCode::Char('y'));
        assert!(matches!(step.next, Next::Close));
        assert!(matches!(step.effect, Some(Effect::SaveTemplate(name)) if name == "Zine"));
        harness.press(&mut modal, KeyCode::Esc);
        harness.press(&mut modal, KeyCode::Char('x'));
        harness.press(&mut modal, KeyCode::Esc);
        assert!(
            matches!(&modal, Modal::Templates { list, prompt: None, confirm: None } if list.selected(harness.templates.len()) == Some(1))
        );
        harness.press(&mut modal, KeyCode::Char('x'));
        assert!(matches!(
            harness.press(&mut modal, KeyCode::Char('y'))
            .effect,
            Some(Effect::RemoveTemplate(name)) if name == "Zine"
        ));
    }
}
