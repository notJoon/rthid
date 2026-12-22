//! Terminal event translation at the frontend boundary.

use ratatui::crossterm::event as term;
use rthid_app::input::{Key, KeyCode, KeyKind, Modifiers, Pointer, PointerButton, PointerKind};

/// Input dispatched by the frontend event loop.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Input {
    /// Keyboard transition with its modifiers.
    Key(Key),
    /// Pointer motion or button transition.
    Pointer(Pointer),
    /// Text supplied in one paste.
    Paste(String),
    /// New display width and height.
    Resize(u16, u16),
}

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
                y: mouse.row,
                x: mouse.column,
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
            assert!(key.modifiers.control && key.modifiers.super_key);
        }
    }

    #[test]
    fn drag_preserves_the_button_cell_and_modifiers_for_the_frontend() {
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
        assert_eq!((pointer.x, pointer.y), (42, 7));
        assert!(pointer.modifiers.alt);
    }
}
