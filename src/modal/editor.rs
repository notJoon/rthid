//! Palette draft editing and commit validation.

use super::{Ctx, Effect, Next, Step};
use crate::input::{Key, KeyCode};
use crate::selection::{Outcome, Selection};
use crate::{
    settings::{MAX_COLORS, Preset, Settings, build_palette},
    view::View,
};
use rthid_dither::dither::Mode;

/// Editable palette and the settings it temporarily replaces.
pub struct Editor {
    /// Palette applied to the live preview.
    pub draft: Preset,
    /// Name, colors, then optional mode.
    pub rows: Selection,
    /// Uncommitted name or hex text.
    pub input: Option<String>,
    original: Settings,
    view: View,
}

impl Editor {
    /// Captures the preview before showing an editable draft.
    pub(crate) fn new(ctx: &Ctx<'_>, draft: Preset) -> Self {
        let rows = Selection::new(0);

        Self {
            draft,
            rows,
            input: None,
            original: ctx.settings.clone(),
            view: ctx.view,
        }
    }

    /// Original settings captured when this draft opened.
    pub(super) fn original(&self) -> &Settings {
        &self.original
    }

    /// Rows in the editor list: the name, one per color and the mode.
    pub(crate) fn row_count(&self) -> usize {
        self.draft.colors.len() + 2
    }

    /// Selected editor row, if any.
    pub(crate) fn selected_row(&self) -> Option<usize> {
        self.rows.selected(self.row_count())
    }

    /// Whether the selected row cycles the palette mode.
    pub(crate) fn on_mode_row(&self) -> bool {
        self.selected_row() == Some(self.row_count() - 1)
    }

    /// Whether the draft has room for another color.
    pub(crate) fn can_add(&self) -> bool {
        self.draft.colors.len() < MAX_COLORS
    }

    /// Whether the selected color can be removed.
    pub(crate) fn can_remove(&self) -> bool {
        self.selected_row()
            .is_some_and(|row| row > 0 && row < self.row_count() - 1 && self.draft.colors.len() > 1)
    }

    /// Text shown in a name or color row, including any uncommitted edit.
    pub(crate) fn row_text(&self, row: usize) -> &str {
        if let Some(input) = &self.input
            && self.selected_row() == Some(row)
        {
            input.as_str()
        } else if row == 0 {
            &self.draft.name
        } else {
            &self.draft.colors[row - 1]
        }
    }

    /// Names use the settings limit and hex fields fit a full RGB color.
    pub(crate) fn input_limit(&self) -> usize {
        if self.selected_row() == Some(0) {
            crate::settings::MAX_NAME_CHARS
        } else {
            7
        }
    }

    /// Whether the active hex edit can be committed.
    pub fn invalid_hex(&self) -> bool {
        self.selected_row()
            .is_some_and(|row| row > 0 && row <= self.draft.colors.len())
            && self
                .input
                .as_ref()
                .is_some_and(|input| build_palette(&[input.as_str()]).is_err())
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
    pub(super) fn preview(&self) -> Settings {
        self.original.with_preset(&self.draft)
    }

    /// Applies editing commands to the draft.
    pub(super) fn handle_key(&mut self, key: Key, ctx: &Ctx<'_>) -> Step {
        let row = self.selected_row().unwrap();
        if let Some(input) = &mut self.input {
            match key.code {
                KeyCode::Esc => {
                    self.input = None;
                    return Step::effect(Next::Stay, Effect::Preview(self.preview()));
                }
                KeyCode::Enter => {
                    if row == 0 {
                        if let Err(error) = ctx.palettes.check_name(input) {
                            return Step::notice(error);
                        }
                        self.draft.name = input.clone();
                    } else if build_palette(&[input.as_str()]).is_ok() {
                        self.draft.colors[row - 1] = input.clone();
                    } else {
                        return Step::stay();
                    }
                    self.input = None;
                    return Step::effect(Next::Stay, Effect::Preview(self.preview()));
                }
                _ => return Step::stay(),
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
                    self.rows = Selection::new(index + 1);
                }
                KeyCode::Char('x') if self.can_remove() => {
                    self.draft.colors.remove(row - 1);
                    self.rows = Selection::new(row.min(self.draft.colors.len()));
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
        self.input = Some(super::initial_text(self.row_text(row), self.input_limit()));
    }
}
