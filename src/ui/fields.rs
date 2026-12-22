//! Terminal text fields retain cursors while the core receives complete values.

use rthid_app::{
    app::App,
    input::{Key, KeyCode, KeyKind},
    modal::FieldId,
};
use rthid_widgets::{Edit, TextInput};

/// Cursors for the main field and the optional resolution field.
#[derive(Default)]
pub(crate) struct TextFields {
    editors: [Option<(FieldId, TextInput)>; 2],
}

impl TextFields {
    /// Retains editors through confirmations and returns the active cursor.
    pub(crate) fn sync(&mut self, app: &App) -> Option<&mut TextInput> {
        let mut active = None;
        for (slot, field) in self.editors.iter_mut().zip(app.text_fields()) {
            let Some(field) = field else {
                *slot = None;
                continue;
            };
            if slot
                .as_ref()
                .is_none_or(|(id, input)| *id != field.id || input.text() != field.value)
            {
                *slot = Some((field.id, TextInput::new(field.value, field.max)));
            }
            if field.active {
                active = slot.as_mut().map(|(_, input)| input);
            }
        }
        active
    }

    /// Main dialog editor.
    pub(super) fn primary(&self) -> &TextInput {
        &self.editors[0].as_ref().unwrap().1
    }

    /// Export resolution editor.
    pub(super) fn dpi(&self) -> &TextInput {
        &self.editors[1].as_ref().unwrap().1
    }

    /// Sends the updated field to the dialog, including cursor only edits.
    pub(crate) fn key(&mut self, app: &mut App, key: Key) -> bool {
        if key.kind == KeyKind::Release || key.modifiers.command() {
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
        let Some(input) = self.sync(app) else {
            return false;
        };
        input.edit(edit);
        app.set_text(input.text().to_owned())
    }

    /// Inserts at the retained cursor or moves it to the end of a dropped path.
    pub(crate) fn paste(&mut self, app: &mut App, text: &str) -> bool {
        use rthid_app::app::Paste;
        match app.paste(text) {
            Paste::Handled(changed) => changed,
            Paste::Replaced => {
                self.sync(app).unwrap().edit(Edit::End);
                true
            }
            Paste::Insert => {
                let input = self.sync(app).unwrap();
                input.insert_str(text);
                app.set_pasted_text(input.text().to_owned())
            }
        }
    }
}
