//! Terminal text fields retain cursors while the core receives complete values.

use crate::{
    app::App,
    input::{Key, KeyCode, KeyKind},
    modal::{FieldId, TextField},
};
use rthid_widgets::{Edit, TextInput};

#[derive(Default)]
struct Field {
    editor: Option<(FieldId, TextInput)>,
}

impl Field {
    fn sync(&mut self, id: FieldId, value: &str, max: usize) {
        if !self
            .editor
            .as_ref()
            .is_some_and(|(old, input)| *old == id && input.text() == value)
        {
            self.editor = Some((id, TextInput::new(value, max)));
        }
    }
    fn input(&self) -> &TextInput {
        &self.editor.as_ref().expect("field synchronized").1
    }
}

/// Cursors for a modal prompt and its optional resolution field.
#[derive(Default)]
pub(crate) struct TextFields {
    primary: Field,
    dpi: Field,
}

impl TextFields {
    /// Retains editors across confirmations and focus changes.
    pub(crate) fn sync(&mut self, app: &App) {
        let fields = app.text_fields();
        for (slot, field) in [&mut self.primary, &mut self.dpi].into_iter().zip(fields) {
            if let Some(field) = field {
                slot.sync(field.id, field.value, field.max);
            } else {
                slot.editor = None;
            }
        }
    }

    /// Main field for the current dialog.
    pub(super) fn primary(&self) -> &TextInput {
        self.primary.input()
    }
    /// Resolution field for the current export.
    pub(super) fn dpi(&self) -> &TextInput {
        self.dpi.input()
    }

    fn active(&mut self, field: TextField<'_>) -> &mut TextInput {
        let slot = if matches!(field.id, FieldId::Dpi(_)) {
            &mut self.dpi
        } else {
            &mut self.primary
        };
        slot.sync(field.id, field.value, field.max);
        &mut slot.editor.as_mut().unwrap().1
    }

    /// Sends the updated field to the dialog, including cursor only edits.
    pub(crate) fn key(&mut self, app: &mut App, key: Key) -> bool {
        if key.kind == KeyKind::Release || key.modifiers.control || key.modifiers.alt {
            return false;
        }
        let edit = match key.code {
            KeyCode::Char(c) if !c.is_control() => Edit::Insert(c),
            KeyCode::Left => Edit::Left,
            KeyCode::Right => Edit::Right,
            KeyCode::Home => Edit::Home,
            KeyCode::End => Edit::End,
            KeyCode::Backspace => Edit::Backspace,
            KeyCode::Delete => Edit::Delete,
            _ => return false,
        };
        let Some(field) = app.text_field() else {
            return false;
        };
        let input = self.active(field);
        input.edit(edit);
        app.set_text(input.text().to_owned())
    }

    /// Replaces the path for a dropped file and inserts ordinary pasted text.
    pub(crate) fn pasted(&mut self, field: TextField<'_>, text: &str) -> String {
        let path = matches!(field.id, FieldId::Path(_));
        let max = field.max;
        let input = self.active(field);
        if path && let Some(path) = rthid_io::paste::dropped_path(text) {
            *input = TextInput::new(path.to_string_lossy(), max);
        } else {
            input.insert_str(text);
        }
        input.text().to_owned()
    }
}
