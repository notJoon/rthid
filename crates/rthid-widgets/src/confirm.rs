//! Styled actions and context for a pending confirmation.

use crate::Hint;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

/// Terminal presentation of a confirmation.
pub struct Confirm;

impl Confirm {
    /// An unmodified lowercase y confirms the action.
    ///
    /// ```
    /// use rthid_widgets::{Confirm, hint_line};
    ///
    /// let line = hint_line(&[Confirm::YES, Confirm::CANCEL], None, 80);
    /// assert_eq!(line.to_string(), "y: yes | Esc / any other key: cancel");
    /// ```
    pub const YES: Hint = Hint::new("y", "yes");

    /// Any key other than an unmodified lowercase y cancels the action.
    pub const CANCEL: Hint = Hint::new("Esc / any other key", "cancel");

    const LABEL_GAP: &str = "  ";
    const HINT_GAP: &str = "     ";

    fn choices_line(action: Hint, cancel: Hint) -> Line<'static> {
        let key = Style::default().add_modifier(Modifier::BOLD);

        Line::from(vec![
            Span::styled(action.key, key),
            Span::raw(Self::LABEL_GAP),
            Span::raw(action.label),
            Span::raw(Self::HINT_GAP),
            Span::styled(cancel.key, key),
            Span::raw(Self::LABEL_GAP),
            Span::raw(cancel.label),
        ])
    }

    /// Formats choices and context supplied by an external confirmation.
    pub fn body(action: &'static str, detail: Option<&str>) -> Vec<Line<'static>> {
        detail
            .into_iter()
            .map(str::to_owned)
            .map(Line::raw)
            .chain([
                Line::default(),
                Self::choices_line(Hint::new(Self::YES.key, action), Self::CANCEL),
            ])
            .collect()
    }
}
