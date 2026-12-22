//! Group headers and indented item rows for a terminal list.

use crate::{Hint, ListRender, ListView};
use ratatui::text::{Line, Span};

impl ListView {
    /// Right or l expands the selected group header.
    pub const EXPAND: Hint = Hint::new("Right/l", "expand");

    /// Left or h collapses the selected group header.
    pub const COLLAPSE: Hint = Hint::new("Left/h", "collapse");

    /// Enter toggles the selected group header.
    pub const TOGGLE: Hint = Hint::new("Enter", "toggle");
}

/// Draws groups with collapse flags and a cursor in visible row order.
pub fn render_outline<'a, I: ExactSizeIterator<Item = Line<'a>>>(
    view: &crate::ListView,
    selected: usize,
    groups: impl IntoIterator<Item = (Line<'a>, I, bool)>,
    target: ListRender<'_>,
) {
    let mut lens = Vec::new();
    let lines: Vec<_> = groups
        .into_iter()
        .flat_map(|(mut title, items, collapsed)| {
            lens.push(items.len());
            title
                .spans
                .insert(0, Span::raw(if collapsed { "▸ " } else { "▾ " }));
            let visible = if collapsed { 0 } else { items.len() };
            std::iter::once((title, false)).chain(items.take(visible).map(|item| (item, true)))
        })
        .collect();
    let selected = lines.len().checked_sub(1).map(|last| selected.min(last));
    let lines = lines
        .into_iter()
        .enumerate()
        .map(|(index, (mut line, item))| {
            if item {
                line.spans.insert(
                    0,
                    Span::raw(if selected == Some(index) { "> " } else { "  " }),
                );
            }
            line
        });
    view.render_with_symbol(selected.unwrap_or(0), lines, target, "");
    view.group_lens.replace(Some(lens));
}
