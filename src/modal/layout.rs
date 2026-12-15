//! Dialog rectangle measurement shared by rendering and mouse hit testing.

use super::{Ctx, Modal, editor_rows, preset_rows, template_rows};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    text::Line,
    widgets::Block,
};
use rthid_widgets::Dialog;

/// Dialog regions shared by drawing and mouse input.
pub struct ModalLayout {
    /// Border and title rectangle.
    pub dialog: Rect,
    /// Active text field, when present.
    pub field: Option<Rect>,
    /// List content without a border, when present.
    pub list: Option<Rect>,
}

impl Modal {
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
}
