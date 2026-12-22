//! Dialog layout, row styles and key hints for the terminal.

use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::Block,
};
use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};
use rthid_app::{
    Format,
    modal::Confirm,
    modal::{Ctx, Editor, Modal},
};
use rthid_widgets::{Dialog, Hint, ListView, TextInput};

/// Dialog and content rectangles used by the terminal.
pub struct ModalLayout<'a> {
    /// Heading shared by layout and painting.
    pub(super) title: &'a str,
    /// Styled content used to measure and paint the dialog.
    pub(super) rows: Vec<Line<'static>>,
    /// Border and title rectangle.
    pub dialog: Rect,
    /// Active text field, when present.
    pub field: Option<Rect>,
    /// List content without a border, when present.
    pub list: Option<Rect>,
}

/// Computes dialog and content rectangles without changing selection or scroll.
pub(super) fn modal_layout<'a>(
    modal: &'a Modal,
    preview: Rect,
    screen: Rect,
    ctx: &Ctx<'_>,
    view: &ListView,
) -> ModalLayout<'a> {
    let title = modal.title();
    let rows = if let Some(question) = modal.question() {
        confirm_lines(question)
    } else {
        match modal {
            Modal::Dropdown(d) => dropdown_rows(d),
            Modal::Editor(e) => editor_rows(e),
            Modal::Presets { .. } => ctx
                .palettes
                .iter()
                .map(|p| Line::raw(p.label(ctx.settings)))
                .collect(),
            Modal::Templates {
                prompt: Some(input),
                ..
            } => vec![Line::raw(format!("Name: {input}"))],
            Modal::Templates { .. } if ctx.templates.is_empty() => {
                vec![Line::raw("n: save current settings")]
            }
            Modal::Templates { .. } => ctx.templates.iter().map(|t| Line::raw(t.label())).collect(),
            Modal::OpenFile(p) => p.labels().map(Line::raw).collect(),
            Modal::Confirm { .. } => unreachable!(),
        }
    };
    let mut width = rows.iter().map(Line::width).max().unwrap_or(0);
    let mut height = rows.len();
    if matches!(modal, Modal::Dropdown(_)) {
        let visible = screen.height.saturating_sub(2);
        let scrollbar = height > usize::from(visible) && visible > 2;
        let dialog = Dialog {
            title,
            min_width: 0,
        }
        .anchored_area(
            preview,
            screen,
            (
                (width as u16).saturating_add(u16::from(scrollbar)),
                height as u16,
            ),
        );
        return ModalLayout {
            title,
            rows,
            dialog,
            field: None,
            list: Some(Block::bordered().inner(dialog)),
        };
    }
    if let Modal::OpenFile(picker) = modal {
        let [Some(path), _] = modal.fields() else {
            unreachable!()
        };
        width = width
            .max(Line::raw(path.value).width())
            .max(Line::raw(path.placeholder.unwrap_or_default()).width());
        height = height.saturating_add(if picker.export.is_some() { 2 } else { 1 });
    }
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
            _ if modal.question().is_some() => (None, None),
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
                let field = editor_field(editor, inner, view);
                (field, Some(inner))
            }
            _ => (None, Some(inner)),
        };
        (dialog, field, list)
    };
    let (mut dialog, mut field, mut list) = lay_out(width);
    if list.is_some_and(|area| modal.row_count(ctx) > usize::from(area.height) && area.height > 2) {
        (dialog, field, list) = lay_out(width.saturating_add(1));
    }
    ModalLayout {
        title,
        rows,
        dialog,
        field,
        list,
    }
}

/// Field on the selected editor row at the current scroll offset.
pub(super) fn editor_field(editor: &Editor, inner: Rect, view: &ListView) -> Option<Rect> {
    editor.input.as_ref().and_then(|_| {
        let row = view.selected_row(editor.selected_row(), inner, None, editor.row_count())?;
        (row.width > 2).then(|| Rect::new(row.x + 2, row.y, row.width - 2, 1))
    })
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
            .map_or("keep", rthid_app::settings::mode_label)
    )));
    rows
}

/// Key descriptions for the component currently receiving input.
pub(super) fn modal_hints(modal: &Modal, ctx: &Ctx<'_>) -> Vec<Hint> {
    if let Some(question) = modal.question() {
        return confirm_hints(question).to_vec();
    }
    match modal {
        Modal::Dropdown(_) => vec![ListView::MOVE, ListView::SUBMIT, ListView::CANCEL],
        Modal::Confirm { .. } => unreachable!(),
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
                if modal.fields()[0].as_ref().is_some_and(|path| path.active)
                    && !picker.entries.is_empty()
                {
                    hints.push(Hint::new("Up/Down", "select"));
                }
                return hints;
            }
            let listed = !picker.entries.is_empty();
            [
                picker.can_open().then_some(Hint::new("Enter", "open")),
                Some(ListView::CANCEL),
                listed.then_some(Hint::new("Up/Down", "select")),
                Some(TextInput::CURSOR),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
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
pub(super) fn dropdown_rows(dropdown: &rthid_app::modal::Dropdown) -> Vec<Line<'static>> {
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
