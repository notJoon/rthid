//! Terminal event translation at the frontend boundary.

use super::*;
use ratatui::crossterm::event as term;

/// Focus events only request a redraw in the terminal loop.
pub(crate) fn from_event(event: term::Event) -> Option<Input> {
    match event {
        term::Event::Key(key) => Some(Input::Key(Key {
            code: match key.code {
                term::KeyCode::Char(c) => KeyCode::Char(c),
                term::KeyCode::F(n) => KeyCode::F(n),
                term::KeyCode::Enter => KeyCode::Enter,
                term::KeyCode::Esc => KeyCode::Esc,
                term::KeyCode::Backspace => KeyCode::Backspace,
                term::KeyCode::Delete => KeyCode::Delete,
                term::KeyCode::Tab => KeyCode::Tab,
                term::KeyCode::BackTab => KeyCode::BackTab,
                term::KeyCode::Up => KeyCode::Up,
                term::KeyCode::Down => KeyCode::Down,
                term::KeyCode::Left => KeyCode::Left,
                term::KeyCode::Right => KeyCode::Right,
                term::KeyCode::Home => KeyCode::Home,
                term::KeyCode::End => KeyCode::End,
                term::KeyCode::PageUp => KeyCode::PageUp,
                term::KeyCode::PageDown => KeyCode::PageDown,
                _ => KeyCode::Other,
            },
            modifiers: modifiers(key.modifiers),
            kind: match key.kind {
                term::KeyEventKind::Press => KeyKind::Press,
                term::KeyEventKind::Repeat => KeyKind::Repeat,
                term::KeyEventKind::Release => KeyKind::Release,
            },
        })),
        term::Event::Mouse(mouse) => {
            let button = |button| match button {
                term::MouseButton::Left => PointerButton::Left,
                term::MouseButton::Middle => PointerButton::Middle,
                term::MouseButton::Right => PointerButton::Right,
            };
            Some(Input::Pointer(Pointer {
                kind: match mouse.kind {
                    term::MouseEventKind::Down(b) => PointerKind::Down(button(b)),
                    term::MouseEventKind::Up(b) => PointerKind::Up(button(b)),
                    term::MouseEventKind::Drag(b) => PointerKind::Drag(button(b)),
                    term::MouseEventKind::Moved => PointerKind::Moved,
                    term::MouseEventKind::ScrollUp => PointerKind::ScrollUp,
                    term::MouseEventKind::ScrollDown => PointerKind::ScrollDown,
                    term::MouseEventKind::ScrollLeft => PointerKind::ScrollLeft,
                    term::MouseEventKind::ScrollRight => PointerKind::ScrollRight,
                },
                row: mouse.row,
                column: mouse.column,
                modifiers: modifiers(mouse.modifiers),
            }))
        }
        term::Event::Paste(text) => Some(Input::Paste(text)),
        term::Event::Resize(width, height) => Some(Input::Resize(width, height)),
        term::Event::FocusGained | term::Event::FocusLost => None,
    }
}

fn modifiers(flags: term::KeyModifiers) -> Modifiers {
    Modifiers {
        shift: flags.contains(term::KeyModifiers::SHIFT),
        control: flags.contains(term::KeyModifiers::CONTROL),
        alt: flags.contains(term::KeyModifiers::ALT),
        super_key: flags.contains(term::KeyModifiers::SUPER),
        hyper: flags.contains(term::KeyModifiers::HYPER),
        meta: flags.contains(term::KeyModifiers::META),
    }
}

// Step 3 removes these adapters when widgets accept frontend neutral input.
impl Key {
    /// Reconstructs the fields read by terminal widgets.
    pub(crate) fn for_widget(self) -> term::KeyEvent {
        let code = match self.code {
            KeyCode::Char(c) => term::KeyCode::Char(c),
            KeyCode::F(n) => term::KeyCode::F(n),
            KeyCode::Enter => term::KeyCode::Enter,
            KeyCode::Esc => term::KeyCode::Esc,
            KeyCode::Backspace => term::KeyCode::Backspace,
            KeyCode::Delete => term::KeyCode::Delete,
            KeyCode::Tab => term::KeyCode::Tab,
            KeyCode::BackTab => term::KeyCode::BackTab,
            KeyCode::Up => term::KeyCode::Up,
            KeyCode::Down => term::KeyCode::Down,
            KeyCode::Left => term::KeyCode::Left,
            KeyCode::Right => term::KeyCode::Right,
            KeyCode::Home => term::KeyCode::Home,
            KeyCode::End => term::KeyCode::End,
            KeyCode::PageUp => term::KeyCode::PageUp,
            KeyCode::PageDown => term::KeyCode::PageDown,
            KeyCode::Other => term::KeyCode::Null,
        };
        let kind = match self.kind {
            KeyKind::Press => term::KeyEventKind::Press,
            KeyKind::Repeat => term::KeyEventKind::Repeat,
            KeyKind::Release => term::KeyEventKind::Release,
        };
        term::KeyEvent::new_with_kind(code, widget_modifiers(self.modifiers), kind)
    }
}

impl Pointer {
    /// Preserves the position and button for terminal widget hit testing.
    pub(crate) fn for_widget(self) -> term::MouseEvent {
        let button = |button| match button {
            PointerButton::Left => term::MouseButton::Left,
            PointerButton::Middle => term::MouseButton::Middle,
            PointerButton::Right => term::MouseButton::Right,
        };
        term::MouseEvent {
            kind: match self.kind {
                PointerKind::Down(b) => term::MouseEventKind::Down(button(b)),
                PointerKind::Up(b) => term::MouseEventKind::Up(button(b)),
                PointerKind::Drag(b) => term::MouseEventKind::Drag(button(b)),
                PointerKind::Moved => term::MouseEventKind::Moved,
                PointerKind::ScrollUp => term::MouseEventKind::ScrollUp,
                PointerKind::ScrollDown => term::MouseEventKind::ScrollDown,
                PointerKind::ScrollLeft => term::MouseEventKind::ScrollLeft,
                PointerKind::ScrollRight => term::MouseEventKind::ScrollRight,
            },
            column: self.column,
            row: self.row,
            modifiers: widget_modifiers(self.modifiers),
        }
    }
}

fn widget_modifiers(modifiers: Modifiers) -> term::KeyModifiers {
    let mut flags = term::KeyModifiers::NONE;
    flags.set(term::KeyModifiers::SHIFT, modifiers.shift);
    flags.set(term::KeyModifiers::CONTROL, modifiers.control);
    flags.set(term::KeyModifiers::ALT, modifiers.alt);
    flags.set(term::KeyModifiers::SUPER, modifiers.super_key);
    flags.set(term::KeyModifiers::HYPER, modifiers.hyper);
    flags.set(term::KeyModifiers::META, modifiers.meta);
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbound_keys_keep_their_phase_and_modifiers() {
        let modifiers = term::KeyModifiers::CONTROL | term::KeyModifiers::SUPER;
        for (phase, kind) in [
            (term::KeyEventKind::Press, KeyKind::Press),
            (term::KeyEventKind::Repeat, KeyKind::Repeat),
            (term::KeyEventKind::Release, KeyKind::Release),
        ] {
            let raw = term::KeyEvent::new_with_kind(term::KeyCode::Insert, modifiers, phase);
            let Some(Input::Key(key)) = from_event(term::Event::Key(raw)) else {
                panic!("expected a key");
            };
            assert_eq!(key.code, KeyCode::Other);
            assert_eq!(key.kind, kind);
            assert_ne!(key.modifiers, Modifiers::CONTROL);
            assert_eq!(key.for_widget().modifiers, modifiers);
            assert_eq!(key.for_widget().kind, phase);
        }
    }

    #[test]
    fn drag_preserves_the_button_cell_and_modifiers_for_widgets() {
        let raw = term::MouseEvent {
            kind: term::MouseEventKind::Drag(term::MouseButton::Middle),
            column: 42,
            row: 7,
            modifiers: term::KeyModifiers::ALT,
        };
        let Some(Input::Pointer(pointer)) = from_event(term::Event::Mouse(raw)) else {
            panic!("expected a pointer");
        };
        assert_eq!(pointer.kind, PointerKind::Drag(PointerButton::Middle));
        assert_eq!((pointer.column, pointer.row), (42, 7));
        assert!(pointer.modifiers.alt);
        assert_eq!(pointer.for_widget(), raw);
    }
}
