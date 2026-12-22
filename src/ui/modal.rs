//! Dialog layout, row styles and key hints for the terminal.

use crate::{
    Format,
    modal::Confirm,
    modal::{Ctx, Editor, Modal},
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::Block,
};
use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};
use rthid_widgets::{Dialog, Hint, ListView, TextInput};

/// Dialog and content rectangles used by the terminal.
pub struct ModalLayout {
    /// Border and title rectangle.
    pub dialog: Rect,
    /// Active text field, when present.
    pub field: Option<Rect>,
    /// List content without a border, when present.
    pub list: Option<Rect>,
}

/// Computes dialog and content rectangles without changing selection or scroll.
pub(super) fn modal_layout(
    modal: &Modal,
    preview: Rect,
    screen: Rect,
    ctx: &Ctx<'_>,
    view: &ListView,
) -> ModalLayout {
    if let Modal::Dropdown(dropdown) = modal {
        let entries = dropdown.entries();
        let width = entries
            .iter()
            .map(|(_, line)| Line::raw(*line).width())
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
    let (title, width, height) = match modal {
        Modal::Dropdown(_) => unreachable!(),
        Modal::Confirm { question, .. }
        | Modal::Presets {
            confirm: Some((question, _)),
            ..
        }
        | Modal::Templates {
            confirm: Some((question, _)),
            ..
        } => {
            let lines = confirm_lines(question);
            (
                question.message(),
                lines.iter().map(Line::width).max().unwrap_or(0),
                lines.len(),
            )
        }
        Modal::OpenFile(picker) => (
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
                .chain([Line::raw(picker.input.as_str()).width()])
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
        Modal::Presets { confirm, .. } => (
            confirm
                .as_ref()
                .map_or("Presets", |(question, _)| question.message()),
            preset_rows(ctx).iter().map(Line::width).max().unwrap_or(0),
            ctx.palettes.iter().len(),
        ),
        Modal::Templates {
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
                |input| Line::raw(format!("Name: {}", input.as_str())).width(),
            ),
            if prompt.is_some() {
                1
            } else {
                ctx.templates.len().max(1)
            },
        ),
        Modal::Editor(editor) => {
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
        let (field, list) = match modal {
            Modal::Confirm { .. }
            | Modal::Presets {
                confirm: Some(_), ..
            }
            | Modal::Templates {
                confirm: Some(_), ..
            } => (None, None),
            Modal::OpenFile(picker) => {
                let [field, list] = Layout::vertical([
                    Constraint::Length(if picker.export.is_some() { 2 } else { 1 }),
                    Constraint::Min(0),
                ])
                .areas(inner);
                (Some(field), Some(list))
            }
            Modal::Templates {
                prompt: Some(_), ..
            } => (
                (inner.width > 2 && inner.height > 0)
                    .then(|| Rect::new(inner.x + 2, inner.y, inner.width - 2, 1)),
                None,
            ),
            Modal::Editor(editor) => {
                let field = editor.input.as_ref().and_then(|_| {
                    let row =
                        view.selected_row(editor.selected_row(), inner, None, editor.row_count())?;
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
    // Reserve the scrollbar width so the scrollbar column does not clip text.
    if layout
        .list
        .is_some_and(|list| modal.row_count(ctx) > usize::from(list.height) && list.height > 2)
    {
        lay_out(width.saturating_add(1))
    } else {
        layout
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

/// Key descriptions for the component currently receiving input.
pub(super) fn modal_hints(modal: &Modal, ctx: &Ctx<'_>) -> Vec<Hint> {
    match modal {
        Modal::Dropdown(_) => vec![ListView::MOVE, ListView::SUBMIT, ListView::CANCEL],
        Modal::Confirm { question, .. } => confirm_hints(question).to_vec(),
        Modal::OpenFile(picker) => {
            if let Some(export) = &picker.export {
                let mut hints = vec![
                    Hint::new("Enter", "export"),
                    ListView::CANCEL,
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
                Some(ListView::CANCEL),
                listed.then_some(Hint::new("Up/Down", "select")),
                Some(TextInput::CURSOR),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        Modal::Presets {
            confirm: Some((question, _)),
            ..
        }
        | Modal::Templates {
            confirm: Some((question, _)),
            ..
        } => confirm_hints(question).to_vec(),
        Modal::Presets { .. } => vec![
            Hint {
                label: "apply",
                ..ListView::SUBMIT
            },
            ListView::CANCEL,
            ListView::MOVE,
            Hint::new("n", "new"),
            Hint::new("e", "edit"),
            Hint::new("x", "delete"),
        ],
        Modal::Templates {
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
        Modal::Templates { .. } => {
            let listed = !ctx.templates.is_empty();
            [
                listed.then_some(Hint {
                    label: "apply",
                    ..ListView::SUBMIT
                }),
                Some(ListView::CANCEL),
                listed.then_some(ListView::MOVE),
                Some(Hint::new("n", "save current")),
                listed.then_some(Hint::new("x", "delete")),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        Modal::Editor(editor) if editor.input.is_some() => vec![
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
        Modal::Editor(editor) => [
            (!editor.on_mode_row()).then_some(Hint::new("Enter/e", "edit")),
            Some(Hint {
                label: "cancel",
                ..ListView::CANCEL
            }),
            editor
                .on_mode_row()
                .then_some(Hint::new("Left/Right h/l", "mode")),
            Some(Hint::new("s", "save")),
            Some(Hint {
                label: "row",
                ..ListView::MOVE
            }),
            editor.can_add().then_some(Hint::new("a", "add")),
            editor.can_remove().then_some(Hint::new("x", "remove")),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }
}

/// Keys shown alongside the pending action.
pub(super) fn confirm_hints(question: &Confirm) -> [Hint; 2] {
    [
        Hint::new(rthid_widgets::Confirm::YES.key, question.action),
        rthid_widgets::Confirm::CANCEL,
    ]
}
/// Styled confirmation body.
pub(super) fn confirm_lines(question: &Confirm) -> Vec<Line<'static>> {
    rthid_widgets::Confirm::body(question.action, question.detail.as_deref())
}

/// Styles dropdown section headers separately from choices.
pub(super) fn dropdown_rows(dropdown: &crate::modal::Dropdown) -> Vec<Line<'static>> {
    dropdown
        .entries()
        .into_iter()
        .map(|(index, label)| {
            if index.is_some() {
                Line::raw(label)
            } else {
                Line::styled(label, Style::default().add_modifier(Modifier::DIM))
            }
        })
        .collect()
}
