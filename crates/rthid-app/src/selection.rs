//! List navigation and group visibility.

use crate::input::{Key, KeyCode, KeyKind, Modifiers};
use std::sync::atomic::{AtomicU64, Ordering};

/// How an interaction affects its enclosing dialog.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome<T> {
    /// Available to the enclosing shortcut handler.
    Ignored,
    /// Used without submitting a value.
    Consumed,
    /// Offers the current value for validation.
    Submit(T),
    /// Requests dismissal.
    Cancel,
}

/// Pointer action resolved against the displayed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListHit {
    /// Left click on a visible row.
    Click(usize),
    /// Left drag over a visible row.
    Drag(usize),
    /// Scroll toward the first row.
    Up,
    /// Scroll toward the last row.
    Down,
}

/// Cursor over rows supplied by the caller.
pub struct Selection {
    selected: usize,
    /// Identifies a replacement list, even between consecutive input events.
    pub id: u64,
    /// Changes when positions acquire a different meaning.
    pub revision: u64,
}
impl Selection {
    /// Starts a fresh list at the preferred index.
    pub fn new(selected: usize) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            selected,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            revision: 0,
        }
    }
    /// Marks rows that changed order.
    pub fn invalidate(&mut self) {
        self.revision += 1;
    }
    /// Preferred row before clamping to available items.
    pub fn index(&self) -> usize {
        self.selected
    }

    /// Clamps the cursor to the available rows.
    pub fn selected(&self, len: usize) -> Option<usize> {
        len.checked_sub(1).map(|last| self.selected.min(last))
    }

    /// Sets the preferred row.
    pub fn select(&mut self, index: usize) {
        self.selected = index;
    }

    /// Navigates, submits or cancels using the current row count.
    pub fn handle_key(&mut self, key: Key, len: usize) -> Outcome<usize> {
        if key.kind == KeyKind::Release {
            return Outcome::Consumed;
        }
        if key.modifiers.command() {
            return Outcome::Ignored;
        }
        let last = len.saturating_sub(1);
        self.selected = self.selected.min(last);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = self.selected.saturating_add(1).min(last)
            }
            KeyCode::Enter if len > 0 => return Outcome::Submit(self.selected),
            KeyCode::Enter => {}
            KeyCode::Esc => return Outcome::Cancel,
            _ => return Outcome::Ignored,
        }
        Outcome::Consumed
    }

    /// A second click on the selected row activates it.
    pub fn act(&mut self, action: Option<ListHit>, len: usize) -> Outcome<usize> {
        match action {
            Some(ListHit::Click(i)) if i < len => {
                let selected = self.selected(len);
                self.select(i);
                if selected == Some(i) {
                    Outcome::Submit(i)
                } else {
                    Outcome::Consumed
                }
            }
            Some(ListHit::Up) => self.handle_key(Key::new(KeyCode::Up, Modifiers::NONE), len),
            Some(ListHit::Down) => self.handle_key(Key::new(KeyCode::Down, Modifiers::NONE), len),
            _ => Outcome::Ignored,
        }
    }
}
/// A row of an outline: a group header or an item, by flat item index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// A group header, by group index.
    Header(usize),
    /// An item, numbered across all groups whether they are collapsed or not.
    Item(usize),
}

/// Visible groups and their shared cursor.
pub struct Outline {
    /// Cursor in flattened display order.
    pub cursor: Selection,
    lens: &'static [usize],
    collapsed: Vec<bool>,
}
impl Outline {
    /// Creates an outline with every group expanded.
    ///
    /// The cursor starts on the first item when group zero has items, or the
    /// first header otherwise.
    pub fn new(lens: &'static [usize]) -> Self {
        Self {
            cursor: Selection::new(usize::from(lens.first().is_some_and(|&len| len > 0))),
            lens,
            collapsed: vec![false; lens.len()],
        }
    }

    /// Selected row in visible display order.
    pub fn selected(&self) -> Option<Row> {
        let count = self.rows().count();
        self.cursor
            .selected(count)
            .and_then(|index| self.rows().nth(index))
    }

    /// Selects `row`, clamping a missing row to the last visible row.
    ///
    /// Selecting an item inside a collapsed group expands that group first.
    pub fn select(&mut self, row: Row) {
        if let Row::Item(item) = row
            && let Some(group) = item_group(item, self.lens)
        {
            self.set_collapsed(group, false);
        }
        let index = self
            .rows()
            .position(|candidate| candidate == row)
            .unwrap_or_else(|| self.rows().count().saturating_sub(1));
        self.cursor.select(index);
    }

    /// Returns whether `group` is collapsed.
    pub fn is_collapsed(&self, group: usize) -> bool {
        self.collapsed[group]
    }

    /// Handles keyboard input for visible rows.
    ///
    /// Navigation, cancellation, releases, and modifier handling match
    /// [`Selection::handle_key`]. Enter submits a selected item by its flat
    /// index, while Enter, Left/h, and Right/l toggle, collapse, and expand a
    /// selected header. Enter on an outline with no groups is consumed.
    pub fn handle_key(&mut self, key: Key) -> Outcome<usize> {
        let count = self.rows().count();
        match self.cursor.handle_key(key, count) {
            Outcome::Submit(index) => self.activate_index(index),
            Outcome::Ignored if !key.modifiers.command() => {
                let Some(Row::Header(group)) =
                    self.cursor.selected(count).and_then(|i| self.rows().nth(i))
                else {
                    return Outcome::Ignored;
                };
                match key.code {
                    KeyCode::Left | KeyCode::Char('h') => self.set_collapsed(group, true),
                    KeyCode::Right | KeyCode::Char('l') => self.set_collapsed(group, false),
                    _ => return Outcome::Ignored,
                }
                Outcome::Consumed
            }
            outcome => outcome,
        }
    }

    /// Headers toggle on the first click.
    pub fn act(&mut self, action: Option<ListHit>) -> Outcome<usize> {
        let count = self.rows().count();
        let outcome = self.cursor.act(action, count);
        if let Some(ListHit::Click(index)) = action
            && outcome != Outcome::Ignored
            && matches!(self.rows().nth(index), Some(Row::Header(_)))
        {
            return self.activate_index(index);
        }
        match outcome {
            Outcome::Submit(i) => self.activate_index(i),
            other => other,
        }
    }
    /// Toggles a header or submits an item.
    fn activate_index(&mut self, index: usize) -> Outcome<usize> {
        let row = self.rows().nth(index).expect("selected visible row");
        match row {
            Row::Header(group) => {
                self.set_collapsed(group, !self.collapsed[group]);
                Outcome::Consumed
            }
            Row::Item(item) => Outcome::Submit(item),
        }
    }

    fn set_collapsed(&mut self, group: usize, collapsed: bool) {
        if self.collapsed[group] != collapsed {
            self.collapsed[group] = collapsed;
            self.cursor.invalidate();
        }
    }

    /// Headers and expanded items in display order.
    pub fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        let mut first = 0usize;
        self.lens.iter().enumerate().flat_map(move |(group, &len)| {
            let start = first;
            first = first.saturating_add(len);
            let end = if self.is_collapsed(group) {
                start
            } else {
                first
            };
            std::iter::once(Row::Header(group)).chain((start..end).map(Row::Item))
        })
    }
}

fn item_group(item: usize, lens: &[usize]) -> Option<usize> {
    let mut first = 0usize;
    for (group, &len) in lens.iter().enumerate() {
        if (first..first + len).contains(&item) {
            return Some(group);
        }
        first += len;
    }
    None
}

#[cfg(test)]
mod tests;
