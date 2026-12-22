//! Terminal text fields retain cursors while the core receives complete values.

use crate::{
    input::{Key, KeyCode, KeyKind},
    modal::{Modal, PATH_MAX_CHARS},
    settings::MAX_NAME_CHARS,
};
use rthid_widgets::{Edit, TextInput};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldId {
    Path(u64),
    Dpi(u64),
    Template(u64),
    Editor(u64, usize),
}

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
pub(crate) struct Fields {
    primary: Field,
    dpi: Field,
}

impl Fields {
    /// Retains editors across confirmations and focus changes.
    pub(crate) fn sync(&mut self, modal: Option<&Modal>) {
        match modal {
            Some(Modal::Confirm { back, .. }) => self.sync(back.as_deref()),
            Some(Modal::OpenFile(p)) => {
                self.primary.sync(
                    FieldId::Path(if p.export.is_some() {
                        p.generation
                    } else {
                        p.list.id
                    }),
                    &p.input,
                    PATH_MAX_CHARS,
                );
                if let Some(e) = &p.export {
                    self.dpi.sync(FieldId::Dpi(p.generation), &e.dpi, 32);
                }
            }
            Some(Modal::Templates {
                prompt: Some(s),
                list,
                ..
            }) => self
                .primary
                .sync(FieldId::Template(list.id), s, MAX_NAME_CHARS),
            Some(Modal::Editor(e)) if e.input.is_some() => self.primary.sync(
                FieldId::Editor(e.rows.id, e.rows.index()),
                e.input.as_ref().unwrap(),
                e.input_limit(),
            ),
            _ => *self = Self::default(),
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

    fn active(&mut self, modal: &mut Modal) -> Option<&mut TextInput> {
        self.sync(Some(modal));
        modal.text_input_mut()?;
        let slot = if matches!(modal, Modal::OpenFile(p) if p.export.as_ref().is_some_and(|e| e.editing_dpi))
        {
            &mut self.dpi
        } else {
            &mut self.primary
        };
        Some(&mut slot.editor.as_mut()?.1)
    }

    /// Sends the updated field to the dialog, including cursor only edits.
    pub(crate) fn key(&mut self, modal: &mut Modal, key: Key) -> bool {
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
        let Some(input) = self.active(modal) else {
            return false;
        };
        input.edit(edit);
        modal.set_text(input.text().to_owned());
        true
    }

    /// Replaces the path for a dropped file and inserts ordinary pasted text.
    pub(crate) fn paste(&mut self, modal: &mut Modal, text: &str) {
        let path =
            matches!(modal, Modal::OpenFile(p) if !p.export.as_ref().is_some_and(|e|e.editing_dpi));
        if let Some(input) = self.active(modal) {
            if path && let Some(path) = rthid_io::paste::dropped_path(text) {
                *input = TextInput::new(path.to_string_lossy(), PATH_MAX_CHARS);
            } else {
                input.insert_str(text);
            }
            modal.set_text(input.text().to_owned());
        }
    }
}
