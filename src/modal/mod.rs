//! Component-based dialogs and palette drafts with cancel snapshots.
//!
//! Each dialog runs without direct I/O and returns a [`Step`](crate::modal::Step) carrying its next state
//! and optional [`Effect`](crate::modal::Effect) for `App` to validate and execute.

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
use crate::selection::{Confirm, ListAction, Outcome, Selection};
use crate::{
    Format,
    app::LoadedDocument,
    settings::{Palettes, Preset, Setting, Settings, Templates, validate_name},
    view::View,
};
use std::path::PathBuf;

/// Character limit of the open dialog's path field.
pub const PATH_MAX_CHARS: usize = 4096;

/// Printable initial value when opening a field on stored or filesystem text.
fn initial_text(text: &str, max: usize) -> String {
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
        /// Current list selection.
        list: Selection,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Saved settings with a name prompt and optional confirmation.
    Templates {
        /// Current list selection.
        list: Selection,
        /// Name retained through overwrite confirmation.
        prompt: Option<String>,
        /// Pending question and accepted action.
        confirm: Option<(Confirm, OnYes)>,
    },
    /// Palette draft with an independent cancel snapshot.
    Editor(Box<Editor>),
}

impl Modal {
    /// Settings the palette editor restores when its draft is abandoned, looking under confirmations.
    pub(crate) fn editor_original(&self) -> Option<&Settings> {
        match self {
            Self::Confirm { back, .. } => back.as_deref()?.editor_original(),
            Self::Editor(editor) => Some(editor.original()),
            _ => None,
        }
    }

    /// Number of list rows available to the current dialog.
    pub(crate) fn rows(&self, ctx: &Ctx<'_>) -> usize {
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
        (
            self.list().and_then(|list| list.selected(self.rows(ctx))),
            matches!(self,Self::OpenFile(picker) if picker.typed),
        )
    }

    /// Cursor retained by the current dialog.
    pub(crate) fn list(&self) -> Option<&Selection> {
        match self {
            Self::Dropdown(d) => Some(&d.list),
            Self::OpenFile(p) => Some(&p.list),
            Self::Editor(e) => Some(&e.rows),
            Self::Presets { list, .. } | Self::Templates { list, .. } => Some(list),
            Self::Confirm { .. } => None,
        }
    }

    /// Routes list mouse outcomes through the same actions as keyboard input.
    pub fn handle_mouse(&mut self, action: Option<ListAction>, ctx: Ctx<'_>) -> Step {
        if let Self::Dropdown(dropdown) = self {
            let len = dropdown.entries().len();
            let before = dropdown.list.selected(len).unwrap();
            let outcome = dropdown.list.act(action, len);
            return dropdown.outcome(
                outcome,
                before,
                if action == Some(ListAction::Up) {
                    -1
                } else {
                    1
                },
                matches!(action, Some(ListAction::Click(_))),
                ctx.settings,
            );
        }
        let rows = self.rows(&ctx);
        let outcome = match self {
            Self::OpenFile(picker) => {
                let outcome = picker.list.act(action, rows);
                if matches!(outcome, Outcome::Consumed | Outcome::Submit(_)) {
                    picker.typed = false;
                }
                outcome
            }
            Self::Presets {
                list,
                confirm: None,
            } => list.act(action, rows),
            Self::Templates {
                list,
                prompt: None,
                confirm: None,
            } => list.act(action, rows),
            Self::Editor(editor) if editor.input.is_none() => editor.rows.act(action, rows),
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
    pub fn dropdown(setting: Setting, settings: &Settings) -> Option<Self> {
        let current = setting.choice(settings)?;
        if !setting.is_active(settings) {
            return None;
        }
        let mut dropdown = Dropdown {
            setting,
            list: Selection::new(0),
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
        Self::file_picker(start, generation, Some(ExportDraft::new(source, card)))
    }

    fn file_picker(start: PathBuf, generation: u64, export: Option<ExportDraft>) -> Self {
        Self::OpenFile(Box::new(FilePicker {
            input: if export.is_some() {
                String::new()
            } else {
                FilePicker::directory_text(&start)
            },
            list: Selection::new(0),
            dir: start,
            entries: Vec::new(),
            sessions: Vec::new(),
            typed: export.is_some(),
            export,
            generation,
        }))
    }

    /// Active text field, excluding prompts behind a confirmation.
    pub fn text_input_mut(&mut self) -> Option<&mut String> {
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

    /// Replaces the active field with the complete edited value.
    pub fn set_text(&mut self, text: String) {
        if let Self::OpenFile(picker) = self
            && !picker.export.as_ref().is_some_and(|e| e.editing_dpi)
        {
            picker.typed = true;
        }
        if let Some(value) = self.text_input_mut() {
            *value = text;
        }
    }

    /// Opens on the current preset, or the first preset for detached colors.
    pub fn presets(settings: &Settings, palettes: &Palettes) -> Self {
        let list = Selection::new(palettes.find(settings.palette.name()).unwrap_or(0));

        Self::Presets {
            list,
            confirm: None,
        }
    }

    /// Opens the saved settings list at the first entry.
    pub fn templates() -> Self {
        let list = Selection::new(0);

        Self::Templates {
            list,
            prompt: None,
            confirm: None,
        }
    }

    /// Handles component outcomes without mutating application state.
    pub fn handle_key(&mut self, key: Key, ctx: Ctx<'_>) -> Step {
        // Releases must not change whether the file picker submits its field or list.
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
                            Confirm::new("Delete preset?").action_label("delete"),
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
                            KeyCode::Char('n') => *prompt = Some(String::new()),
                            KeyCode::Char('x') => {
                                let Some(template) = list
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
