//! List selection with scroll state retained through shared borrows.

use std::cell::Cell;

use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
    text::Line,
    widgets::{
        Block, List, ListState, Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget,
        Widget,
    },
};

use crate::Hint;

/// Output and styling shared by flat and grouped lists.
pub struct ListRender<'a> {
    /// Optional frame around the rows.
    pub block: Option<Block<'a>>,
    /// Style applied to the selected row.
    pub highlight: Style,
    /// Destination rectangle, including the block.
    pub area: Rect,
    /// Buffer to draw into.
    pub buf: &'a mut Buffer,
}

impl<'a> ListRender<'a> {
    /// Draw without a block or additional selection styling.
    pub fn new(area: Rect, buf: &'a mut Buffer) -> Self {
        Self {
            block: None,
            highlight: Style::default(),
            area,
            buf,
        }
    }
}

/// Scroll position and cell hits for a selection owned by the caller.
#[derive(Default)]
pub struct ListView {
    /// Group sizes from the most recent outline draw.
    pub(crate) group_lens: std::cell::RefCell<Option<Vec<usize>>>,
    offset: Cell<usize>,
    area: Cell<Rect>,
    rendered_len: Cell<usize>,
}

impl ListView {
    /// Up, Down, k and j move the selection.
    pub const MOVE: Hint = Hint::new("Up/Down k/j", "select");

    /// Enter chooses the selected item when the list is non-empty.
    pub const SUBMIT: Hint = Hint::new("Enter", "choose");

    /// Esc closes the picker.
    pub const CANCEL: Hint = Hint::new("Esc", "close");

    /// Clicking a row selects it.
    pub const CLICK: Hint = Hint::new("click", "select");

    /// Clicking the selected row chooses it.
    pub const CLICK_AGAIN: Hint = Hint::new("click again", "choose");

    /// Scrolling the wheel moves the selection.
    pub const WHEEL: Hint = Hint::new("wheel", "move");

    /// Screen row occupied by the supplied selection.
    pub fn selected_row(
        &self,
        selected: Option<usize>,
        area: Rect,
        block: Option<&Block<'_>>,
        len: usize,
    ) -> Option<Rect> {
        let (area, _) = content_area(area, block, len);
        let row = selected?
            .min(len.checked_sub(1)?)
            .checked_sub(self.offset.get())?;
        (area.width > 0 && row < usize::from(area.height))
            .then(|| Rect::new(area.x, area.y + row as u16, area.width, 1))
    }

    /// Discards hits until the next draw.
    pub fn invalidate(&self) {
        self.area.set(Rect::ZERO);
        self.group_lens.take();
    }

    /// Resolves a cell against the supplied layout.
    pub fn row_at_in(
        &self,
        position: Position,
        area: Rect,
        block: Option<&Block<'_>>,
        len: usize,
    ) -> Option<usize> {
        self.index_in(position, content_area(area, block, len).0, len)
    }

    /// Resolves a cell against the most recent draw.
    pub fn row_at(&self, position: Position, len: usize) -> Option<usize> {
        if self.rendered_len.get() != len {
            return None;
        }
        self.index_in(position, self.area.get(), len)
    }

    fn index_in(&self, position: Position, content: Rect, len: usize) -> Option<usize> {
        if !content.contains(position) {
            return None;
        }
        let index = self
            .offset
            .get()
            .saturating_add(usize::from(position.y - content.y));
        (index < len).then_some(index)
    }

    /// Starts the next list at the top.
    pub fn reset_scroll(&self) {
        self.offset.set(0);
        self.invalidate();
    }

    /// Index of the first displayed row.
    pub fn offset(&self) -> usize {
        self.offset.get()
    }

    /// Whether group sizes match the most recent outline draw.
    pub fn matches_groups(&self, lens: &[usize]) -> bool {
        self.group_lens.borrow().as_deref() == Some(lens)
    }

    /// Whether the cell is inside current content, including blank rows.
    pub fn contains(&self, position: Position, len: usize) -> bool {
        self.rendered_len.get() == len && self.area.get().contains(position)
    }
    /// Draws the preferred row with a selection mark, clamped to the available items.
    pub fn render<'a>(
        &self,
        selected: usize,
        items: impl IntoIterator<Item = Line<'a>>,
        target: ListRender<'_>,
    ) {
        self.render_with_symbol(selected, items, target, "> ");
    }

    /// Outline rows carry their own selection marks.
    pub(crate) fn render_with_symbol<'a>(
        &self,
        selected: usize,
        items: impl IntoIterator<Item = Line<'a>>,
        target: ListRender<'_>,
        highlight_symbol: &'static str,
    ) {
        let ListRender {
            block,
            highlight,
            area,
            buf,
        } = target;
        let items: Vec<_> = items.into_iter().collect();
        let len = items.len();
        let (list_area, scrollbar_area) = content_area(area, block.as_ref(), len);
        self.group_lens.take();
        self.area.set(list_area);
        self.rendered_len.set(len);
        let selected = len.checked_sub(1).map(|last| selected.min(last));
        let mut state = ListState::default()
            .with_selected(selected)
            .with_offset(self.offset.get());
        let list = List::new(items)
            .highlight_symbol(highlight_symbol)
            .highlight_style(highlight);
        if let Some(block) = block {
            Widget::render(block, area, buf);
        }
        StatefulWidget::render(list, list_area, buf, &mut state);
        self.offset.set(state.offset());
        if let Some(scrollbar_area) = scrollbar_area {
            let viewport = usize::from(list_area.height);
            let scroll_positions = len.saturating_sub(viewport).saturating_add(1);
            let mut scrollbar_state = ScrollbarState::new(scroll_positions)
                .position(state.offset())
                .viewport_content_length(viewport);
            StatefulWidget::render(
                Scrollbar::new(ScrollbarOrientation::VerticalRight),
                scrollbar_area,
                buf,
                &mut scrollbar_state,
            );
        }
    }
}

fn content_area(area: Rect, block: Option<&Block<'_>>, len: usize) -> (Rect, Option<Rect>) {
    let mut content = block.map_or(area, |block| block.inner(area));
    let scrollbar = len > usize::from(content.height) && content.height > 2 && area.width > 0;
    if !scrollbar {
        return (content, None);
    }
    let scrollbar_area = Rect::new(area.right() - 1, content.y, 1, content.height);
    if content.right() >= area.right() {
        content.width = content.width.saturating_sub(1);
    }
    (content, Some(scrollbar_area))
}

#[cfg(test)]
mod tests;
