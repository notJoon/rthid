//! Dialogs and palette drafts with cancel snapshots.
//!
//! Each dialog runs without direct I/O and returns a `Step` carrying its next state
//! and optional [`Effect`] for `App` to validate and execute.

mod dropdown;
mod editor;
mod file_picker;

#[cfg(test)]
mod tests;

pub use dropdown::Dropdown;
pub use editor::Editor;

pub(crate) use file_picker::ExportDraft;
pub use file_picker::FilePicker;

use crate::input::{Key, KeyCode, KeyKind, Modifiers};
use crate::selection::{ListHit, Outcome, Selection};
use crate::{
    Format,
    app::LoadedDocument,
    settings::{Palettes, Preset, Setting, Settings, Templates, validate_name},
    view::View,
};
use std::path::PathBuf;

/// Question and action retained until the user decides.
pub struct Confirm {
    message: String,
    /// Verb shown for an affirmative answer.
    pub action: &'static str,
    /// Optional context above the choices.
    pub detail: Option<String>,
}
impl Confirm {
    /// Opens a question with the default affirmative label.
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            action: "yes",
            detail: None,
        }
    }
    /// Names the affirmative action.
    pub(crate) fn action_label(mut self, label: &'static str) -> Self {
        self.action = label;
        self
    }
    /// Adds context to the question.
    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    /// Title of the pending question.
    pub fn message(&self) -> &str {
        &self.message
    }
    /// Only an unmodified lowercase y confirms.
    pub(crate) fn handle_key(&self, key: Key) -> Outcome<()> {
        match (key.kind, key.code, key.modifiers) {
            (KeyKind::Release, ..) => Outcome::Consumed,
            (_, KeyCode::Char('y'), Modifiers::NONE) => Outcome::Submit(()),
            _ => Outcome::Cancel,
        }
    }
}

/// Identity retained by a frontend while a text cursor is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    /// Path for this picker or listing.
    Path(u64),
    /// Resolution for this export.
    Dpi(u64),
    /// Name for this template list.
    Template(u64),
    /// Draft field at this editor row.
    Editor(u64, usize),
}

/// Current value and editing constraints for a frontend field.
pub struct TextField<'a> {
    /// Accepts text edits while focused.
    pub active: bool,
    /// Shows the field cursor even when a suggested value is displayed.
    pub show_cursor: bool,
    /// Suggested value drawn over the editable text.
    pub placeholder: Option<String>,
    /// Identity across draws.
    pub id: FieldId,
    /// Complete editable value.
    pub value: &'a str,
    /// Maximum number of printable characters.
    pub max: usize,
}

/// Character limit of the open dialog's path field.
pub const PATH_MAX_CHARS: usize = 4096;

/// Printable initial value when opening a field on stored or filesystem text.
pub(crate) fn initial_text(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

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
pub(crate) struct Step {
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
pub(crate) enum Next {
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
        /// Current cursor selection.
        cursor: Selection,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Saved settings with a name prompt and optional confirmation.
    Templates {
        /// Current cursor selection.
        cursor: Selection,
        /// Name retained through overwrite confirmation.
        prompt: Option<String>,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Palette draft with an independent cancel snapshot.
    Editor(Box<Editor>),
}

impl Modal {
    /// Pending confirmation displayed over the dialog.
    pub fn question(&self) -> Option<&Confirm> {
        match self {
            Self::Confirm { question, .. }
            | Self::Presets {
                confirm: Some((question, _)),
                ..
            }
            | Self::Templates {
                confirm: Some((question, _)),
                ..
            } => Some(question),
            _ => None,
        }
    }

    /// Heading for the visible dialog or its pending question.
    pub fn title(&self) -> &str {
        if let Some(question) = self.question() {
            return question.message();
        }
        match self {
            Self::Dropdown(d) => d.setting.list_title().unwrap(),
            Self::OpenFile(p) if p.export.is_some() => "Export",
            Self::OpenFile(_) => "Open image",
            Self::Presets { .. } => "Presets",
            Self::Templates {
                prompt: Some(_), ..
            } => "Save template",
            Self::Templates { .. } => "Templates",
            Self::Editor(_) => "Preset editor",
            Self::Confirm { .. } => unreachable!(),
        }
    }

    /// Settings the palette editor restores when its draft is abandoned, looking under confirmations.
    pub(crate) fn editor_original(&self) -> Option<&Settings> {
        match self {
            Self::Confirm { back, .. } => back.as_deref()?.editor_original(),
            Self::Editor(editor) => Some(editor.original()),
            _ => None,
        }
    }

    /// Number of list rows available to the current dialog.
    pub fn row_count(&self, ctx: &Ctx<'_>) -> usize {
        match self {
            Self::Dropdown(dropdown) => dropdown.entries().len(),
            Self::Confirm { .. } => 0,
            Self::OpenFile(picker) => picker.entries.len(),
            Self::Presets { .. } => ctx.palettes.len(),
            Self::Templates { .. } => ctx.templates.len(),
            Self::Editor(editor) => editor.row_count(),
        }
    }

    /// Current cursor selection and whether the open path field is active.
    pub(crate) fn selection(&self, ctx: &Ctx<'_>) -> (Option<usize>, bool) {
        (
            self.cursor()
                .and_then(|cursor| cursor.selected(self.row_count(ctx))),
            matches!(self,Self::OpenFile(picker) if picker.typed),
        )
    }

    /// Cursor retained by the current dialog.
    pub fn cursor(&self) -> Option<&Selection> {
        match self {
            Self::Dropdown(d) => Some(&d.cursor),
            Self::OpenFile(p) => Some(&p.cursor),
            Self::Editor(e) => Some(&e.cursor),
            Self::Presets { cursor, .. } | Self::Templates { cursor, .. } => Some(cursor),
            Self::Confirm { .. } => None,
        }
    }

    /// Routes list hits through the same actions as keyboard input.
    pub(crate) fn handle_mouse(&mut self, action: Option<ListHit>, ctx: Ctx<'_>) -> Step {
        if let Self::Dropdown(dropdown) = self {
            let len = dropdown.entries().len();
            let before = dropdown.cursor.selected(len).unwrap();
            let outcome = dropdown.cursor.act(action, len);
            return dropdown.outcome(
                outcome,
                before,
                if action == Some(ListHit::Up) { -1 } else { 1 },
                matches!(action, Some(ListHit::Click(_))),
                ctx.settings,
            );
        }
        let rows = self.row_count(&ctx);
        let outcome = match self {
            Self::OpenFile(picker) => {
                let outcome = picker.cursor.act(action, rows);
                if matches!(outcome, Outcome::Consumed | Outcome::Submit(_)) {
                    picker.typed = false;
                }
                outcome
            }
            Self::Presets {
                cursor,
                confirm: None,
            } => cursor.act(action, rows),
            Self::Templates {
                cursor,
                prompt: None,
                confirm: None,
            } => cursor.act(action, rows),
            Self::Editor(editor) if editor.input.is_none() => editor.cursor.act(action, rows),
            _ => return Step::stay(),
        };
        match outcome {
            Outcome::Submit(_) => self.handle_key(Key::new(KeyCode::Enter, Modifiers::NONE), ctx),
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
    pub(crate) fn dropdown(setting: Setting, settings: &Settings) -> Option<Self> {
        let current = setting.choice(settings)?;
        if !setting.is_active(settings) {
            return None;
        }
        let mut dropdown = Dropdown {
            setting,
            cursor: Selection::new(0),
        };
        let row = dropdown
            .entries()
            .iter()
            .position(|(index, _)| *index == Some(current))
            .unwrap();
        dropdown.cursor.select(row);
        Some(Self::Dropdown(dropdown))
    }

    /// Opens a path field while the event loop loads the starting directory.
    /// `generation` tells this dialog apart from earlier ones for late IO results.
    pub(crate) fn open_file(start: PathBuf, generation: u64) -> Self {
        Self::file_picker(start, generation, None)
    }

    /// Opens the shared picker with a suggested export name.
    pub(crate) fn export_file(
        start: PathBuf,
        generation: u64,
        source: PathBuf,
        card: crate::settings::Card,
    ) -> Self {
        Self::file_picker(start, generation, Some(ExportDraft::new(source, card)))
    }

    fn file_picker(start: PathBuf, generation: u64, export: Option<ExportDraft>) -> Self {
        Self::OpenFile(Box::new(FilePicker {
            input: if export.is_some() {
                String::new()
            } else {
                FilePicker::directory_text(&start)
            },
            cursor: Selection::new(0),
            dir: start,
            entries: Vec::new(),
            sessions: Vec::new(),
            typed: export.is_some(),
            export,
            generation,
        }))
    }

    /// Main and optional resolution fields displayed by this dialog.
    pub fn fields(&self) -> [Option<TextField<'_>>; 2] {
        let (id, value, max) = match self {
            Self::Confirm {
                back: Some(back), ..
            } => {
                return back.fields().map(|field| {
                    field.map(|mut field| {
                        field.active = false;
                        field.show_cursor = false;
                        field
                    })
                });
            }
            Self::OpenFile(p) => {
                let id = if p.export.is_some() {
                    p.generation
                } else {
                    p.cursor.id
                };
                return [
                    Some(TextField {
                        active: !p.export.as_ref().is_some_and(|e| e.editing_dpi),
                        show_cursor: p.export.as_ref().is_none_or(|e| !e.editing_dpi && p.typed),
                        placeholder: p.export.as_ref().and_then(|e| {
                            p.export_placeholder(e)
                                .map(|path| path.display().to_string())
                                .or_else(|| (!p.typed).then(String::new))
                        }),
                        id: FieldId::Path(id),
                        value: &p.input,
                        max: PATH_MAX_CHARS,
                    }),
                    p.export.as_ref().map(|e| TextField {
                        active: e.editing_dpi,
                        show_cursor: e.editing_dpi,
                        placeholder: (!e.editing_dpi && e.dpi.is_empty()).then(|| "preview".into()),
                        id: FieldId::Dpi(p.generation),
                        value: &e.dpi,
                        max: 32,
                    }),
                ];
            }
            Self::Templates {
                cursor,
                prompt: Some(value),
                ..
            } => (
                FieldId::Template(cursor.id),
                value,
                crate::settings::MAX_NAME_CHARS,
            ),
            Self::Editor(e) if let Some(value) = &e.input => (
                FieldId::Editor(e.cursor.id, e.cursor.index()),
                value,
                e.input_limit(),
            ),
            _ => return [None, None],
        };
        [
            Some(TextField {
                id,
                value,
                max,
                active: self.question().is_none(),
                show_cursor: self.question().is_none(),
                placeholder: None,
            }),
            None,
        ]
    }

    /// Field that accepts edits in this dialog.
    pub(crate) fn text_field(&self) -> Option<TextField<'_>> {
        self.fields()
            .into_iter()
            .flatten()
            .find(|field| field.active)
    }

    /// Borrows the active field for an edit and marks a path as typed.
    pub(crate) fn text_input_mut(&mut self) -> Option<&mut String> {
        match (self.text_field()?.id, self) {
            (FieldId::Path(_), Self::OpenFile(p)) => {
                p.typed = true;
                Some(&mut p.input)
            }
            (FieldId::Dpi(_), Self::OpenFile(p)) => Some(&mut p.export.as_mut()?.dpi),
            (FieldId::Template(_), Self::Templates { prompt, .. }) => prompt.as_mut(),
            (FieldId::Editor(..), Self::Editor(e)) => e.input.as_mut(),
            _ => None,
        }
    }

    /// Replaces the active field with the complete edited value.
    pub(crate) fn set_text(&mut self, text: String) -> bool {
        let Some(value) = self.text_input_mut() else {
            return false;
        };
        *value = text;
        true
    }

    /// Opens on the current preset, or the first preset for detached colors.
    pub(crate) fn presets(settings: &Settings, palettes: &Palettes) -> Self {
        let cursor = Selection::new(palettes.find(settings.palette.name()).unwrap_or(0));

        Self::Presets {
            cursor,
            confirm: None,
        }
    }

    /// Opens the saved settings list at the first entry.
    pub(crate) fn templates() -> Self {
        let cursor = Selection::new(0);

        Self::Templates {
            cursor,
            prompt: None,
            confirm: None,
        }
    }

    /// Handles component outcomes without mutating application state.
    pub(crate) fn handle_key(&mut self, key: Key, ctx: Ctx<'_>) -> Step {
        // Releases must not change whether the file picker submits its field or selected entry.
        if key.kind == KeyKind::Release {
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
                let before = dropdown.cursor.selected(len).unwrap();
                let outcome = dropdown.cursor.handle_key(key, len);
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
            Self::Presets { cursor, confirm } => match cursor.handle_key(key, ctx.palettes.len()) {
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
                            let Some(preset) = cursor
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
                        let Some(preset) = cursor
                            .selected(ctx.palettes.len())
                            .and_then(|i| ctx.palettes.get(i))
                        else {
                            return Step::stay();
                        };
                        if preset.builtin {
                            return Step::notice("built-in presets cannot be removed".into());
                        }
                        *confirm = Some((
                            Confirm::new("Delete preset?").action_label("delete"),
                            OnYes::RemovePreset(preset.name.clone()),
                        ));
                    }
                    _ => {}
                },
                _ => {}
            },
            Self::Templates {
                cursor,
                prompt,
                confirm,
            } => {
                if let Some(input) = prompt {
                    match key.code {
                        KeyCode::Esc => *prompt = None,
                        KeyCode::Enter => {
                            if let Err(error) = validate_name(input, "template") {
                                return Step::notice(error);
                            }
                            if ctx.templates.find(input).is_some() {
                                *confirm = Some((
                                    Confirm::new("Overwrite template?").action_label("overwrite"),
                                    OnYes::OverwriteTemplate(input.clone()),
                                ));
                            } else {
                                return Step::effect(
                                    Next::Close,
                                    Effect::SaveTemplate(input.clone()),
                                );
                            }
                        }
                        _ => {}
                    }
                } else {
                    match cursor.handle_key(key, ctx.templates.len()) {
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
                            KeyCode::Char('n') => *prompt = Some(String::new()),
                            KeyCode::Char('x') => {
                                let Some(template) = cursor
                                    .selected(ctx.templates.len())
                                    .and_then(|i| ctx.templates.get(i))
                                else {
                                    return Step::stay();
                                };
                                *confirm = Some((
                                    Confirm::new("Delete template?").action_label("delete"),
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
