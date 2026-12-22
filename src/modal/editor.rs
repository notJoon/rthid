//! Palette preset draft editor and shared list row formatting.

use super::{Ctx, Effect, Next, Step};
use crate::input::{Key, KeyCode};
use crate::{
    settings::{MAX_COLORS, MAX_NAME_CHARS, Preset, Settings, build_palette},
    view::View,
};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use rthid_dither::dither::Mode;
use rthid_widgets::{ListPicker, Outcome, TextInput};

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

    /// Original settings captured when this draft opened.
    pub(super) fn original(&self) -> &Settings {
        &self.original
    }

    /// Rows in the editor list: the name, one per color and the mode.
    pub(super) fn row_count(&self) -> usize {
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
    pub(super) fn preview(&self) -> Settings {
        self.original.with_preset(&self.draft)
    }

    pub(super) fn handle_key(&mut self, key: Key, ctx: &Ctx<'_>) -> Step {
        let row = self.selected_row().unwrap();
        if let Some(input) = &mut self.input {
            match input.handle_key(key.for_widget()) {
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
        match self.rows.handle_key(key.for_widget(), mode_row + 1) {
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
