//! List navigation, group visibility and confirmation decisions.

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
pub enum ListAction {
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
    pub(crate) id: u64,
    /// Changes when positions acquire a different meaning.
    pub(crate) revision: u64,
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
    pub(crate) fn index(&self) -> usize {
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
        if key.modifiers.control || key.modifiers.alt {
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
    pub fn act(&mut self, action: Option<ListAction>, len: usize) -> Outcome<usize> {
        match action {
            Some(ListAction::Click(i)) if i < len => {
                let selected = self.selected(len);
                self.select(i);
                if selected == Some(i) {
                    Outcome::Submit(i)
                } else {
                    Outcome::Consumed
                }
            }
            Some(ListAction::Up) => self.handle_key(Key::new(KeyCode::Up, Modifiers::NONE), len),
            Some(ListAction::Down) => {
                self.handle_key(Key::new(KeyCode::Down, Modifiers::NONE), len)
            }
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
    pub(crate) picker: Selection,
    collapsed: Vec<bool>,
}
impl Outline {
    /// Creates an outline with every group expanded.
    ///
    /// The cursor starts on the first item when group zero has items, or the
    /// first header otherwise.
    pub fn new(lens: &[usize]) -> Self {
        Self {
            picker: Selection::new(usize::from(lens.first().is_some_and(|&len| len > 0))),
            collapsed: Vec::new(),
        }
    }

    /// Returns the selected visible row, clamped to the rows described by `lens`.
    ///
    /// `lens[g]` is group `g`'s item count. Items are numbered flat across
    /// groups. Returns `None` only when there are no groups. The cursor keeps its visible position when group sizes change.
    pub fn selected(&self, lens: &[usize]) -> Option<Row> {
        let count = self.rows(lens).count();
        self.picker
            .selected(count)
            .and_then(|index| self.rows(lens).nth(index))
    }

    /// Selects `row`, clamping a missing row to the last visible row.
    ///
    /// Selecting an item inside a collapsed group expands that group first.
    pub fn select(&mut self, row: Row, lens: &[usize]) {
        self.resize(lens);
        if let Row::Item(item) = row
            && let Some(group) = item_group(item, lens)
        {
            self.set_collapsed(group, false);
        }
        let index = self
            .rows(lens)
            .position(|candidate| candidate == row)
            .unwrap_or_else(|| self.rows(lens).count().saturating_sub(1));
        self.picker.select(index);
    }

    /// Returns whether `group` is collapsed.
    ///
    /// Groups not yet observed in an input length slice are expanded.
    pub fn is_collapsed(&self, group: usize) -> bool {
        self.collapsed.get(group).copied().unwrap_or(false)
    }

    /// Handles keyboard input for the rows described by `lens`.
    ///
    /// Navigation, cancellation, releases, and modifier handling match
    /// [`Selection::handle_key`]. Enter submits a selected item by its flat
    /// index, while Enter, Left/h, and Right/l toggle, collapse, and expand a
    /// selected header. Enter on an outline with no groups is consumed.
    pub fn handle_key(&mut self, key: Key, lens: &[usize]) -> Outcome<usize> {
        self.resize(lens);
        let count = self.rows(lens).count();
        match self.picker.handle_key(key, count) {
            Outcome::Submit(index) => self.activate_index(index, lens),
            Outcome::Ignored if !(key.modifiers.control || key.modifiers.alt) => {
                let Some(Row::Header(group)) = self
                    .picker
                    .selected(count)
                    .and_then(|i| self.rows(lens).nth(i))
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
    pub fn act(&mut self, action: Option<ListAction>, lens: &[usize]) -> Outcome<usize> {
        self.resize(lens);
        let count = self.rows(lens).count();
        let outcome = self.picker.act(action, count);
        if let Some(ListAction::Click(index)) = action
            && outcome != Outcome::Ignored
            && matches!(self.rows(lens).nth(index), Some(Row::Header(_)))
        {
            return self.activate_index(index, lens);
        }
        match outcome {
            Outcome::Submit(i) => self.activate_index(i, lens),
            other => other,
        }
    }
    /// Toggles a header or submits an item.
    fn activate_index(&mut self, index: usize, lens: &[usize]) -> Outcome<usize> {
        let row = self.rows(lens).nth(index).expect("selected visible row");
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
            self.picker.invalidate();
        }
    }

    fn resize(&mut self, lens: &[usize]) {
        if lens.len() > self.collapsed.len() {
            self.collapsed.resize(lens.len(), false);
        }
    }

    /// Headers and expanded items in display order.
    pub(crate) fn rows<'a>(&'a self, lens: &'a [usize]) -> impl Iterator<Item = Row> + 'a {
        let mut first = 0usize;
        lens.iter().enumerate().flat_map(move |(group, &len)| {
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

/// Question and action retained until the user decides.
pub struct Confirm {
    message: String,
    /// Verb shown for an affirmative answer.
    pub(crate) action: &'static str,
    /// Optional context above the choices.
    pub(crate) detail: Option<String>,
}
impl Confirm {
    /// Opens a question with the default affirmative label.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            action: "yes",
            detail: None,
        }
    }
    /// Names the affirmative action.
    pub fn action_label(mut self, label: &'static str) -> Self {
        self.action = label;
        self
    }
    /// Adds context to the question.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    /// Title of the pending question.
    pub fn message(&self) -> &str {
        &self.message
    }
    /// Only an unmodified lowercase y confirms.
    pub fn handle_key(&self, key: Key) -> Outcome<()> {
        match (key.kind, key.code, key.modifiers) {
            (KeyKind::Release, ..) => Outcome::Consumed,
            (_, KeyCode::Char('y'), Modifiers::NONE) => Outcome::Submit(()),
            _ => Outcome::Cancel,
        }
    }
}

#[cfg(test)]
mod tests;
