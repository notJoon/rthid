//! Fixed choice parameter dropdowns with non selectable section headers.

use super::{Effect, Next, Step};
use crate::selection::{Outcome, Selection};
use crate::settings::{Dither, Setting, Settings};

/// Setting choices with section rows that never receive the cursor.
pub struct Dropdown {
    /// Parameter applied only on confirmation.
    pub setting: Setting,
    /// Cursor over labels and section headers.
    pub cursor: Selection,
}

impl Dropdown {
    /// Builds labels and optional choice indices from the settings lists.
    pub fn entries(&self) -> Vec<(Option<usize>, &'static str)> {
        let mut rows = Vec::new();
        let mut previous = None;
        for (index, label) in self.setting.choices().into_iter().enumerate() {
            if self.setting == Setting::Dither {
                let section = Dither::ALL[index].section();
                if previous != Some(section) {
                    rows.push((None, section));
                    previous = Some(section);
                }
            }
            rows.push((Some(index), label));
        }
        rows
    }

    /// Maps a picker outcome to a modal step, skipping section header rows.
    pub(super) fn outcome(
        &mut self,
        outcome: Outcome<usize>,
        before: usize,
        direction: i32,
        mouse_click: bool,
        settings: &Settings,
    ) -> Step {
        let entries = self.entries();
        let selected = self.cursor.selected(entries.len()).unwrap();
        if entries[selected].0.is_none() {
            let next = if mouse_click {
                before
            } else {
                let selectable = |index: &usize| entries[*index].0.is_some();
                if direction < 0 {
                    (0..selected).rev().find(selectable)
                } else {
                    (selected + 1..entries.len()).find(selectable)
                }
                .unwrap_or(before)
            };
            self.cursor.select(next);
            return Step::stay();
        }
        match outcome {
            Outcome::Cancel => Step::close(),
            Outcome::Submit(index) if entries[index].0 == self.setting.choice(settings) => {
                Step::close()
            }
            Outcome::Submit(index) => Step::effect(
                Next::Close,
                Effect::Choose(self.setting, entries[index].0.unwrap()),
            ),
            _ => Step::stay(),
        }
    }
}
