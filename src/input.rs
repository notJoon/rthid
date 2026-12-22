//! Keys, pointer input and pasted text delivered by a frontend.

/// Input dispatched by the frontend event loop.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Input {
    Key(Key),
    Pointer(Pointer),
    Paste(String),
    Resize(u16, u16),
}

/// A key and the modifiers held when its state changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    /// Logical key reported by the frontend.
    pub code: KeyCode,
    /// Modifier state at the time of the event.
    pub modifiers: Modifiers,
    /// Distinguishes held keys from releases.
    pub kind: KeyKind,
}

impl Key {
    /// Constructs an initial press.
    pub(crate) fn new(code: KeyCode, modifiers: Modifiers) -> Self {
        Self {
            code,
            modifiers,
            kind: KeyKind::Press,
        }
    }
}

/// Logical keys used by shortcuts and text editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyCode {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Delete,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    /// An unbound key can still dismiss a confirmation.
    Other,
}

/// Phase of a keyboard event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyKind {
    Press,
    Repeat,
    Release,
}

/// Held modifiers, including those that disqualify an exact shortcut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers {
    /// Whether Shift is held.
    pub shift: bool,
    /// Whether Control is held.
    pub control: bool,
    /// Whether Alt is held.
    pub alt: bool,
    /// Whether Super is held.
    pub super_key: bool,
    /// Whether Hyper is held.
    pub hyper: bool,
    /// Whether Meta is held.
    pub meta: bool,
}

impl Modifiers {
    /// A key or pointer action without modifiers.
    pub(crate) const NONE: Self = Self {
        shift: false,
        control: false,
        alt: false,
        super_key: false,
        hyper: false,
        meta: false,
    };

    /// Control held on its own.
    pub(crate) const CONTROL: Self = Self {
        control: true,
        ..Self::NONE
    };
}

/// Pointer input in the display coordinates of the preview surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pointer {
    /// Action reported at the current position.
    pub kind: PointerKind,
    /// Horizontal display offset from the left edge.
    pub column: u16,
    /// Vertical display offset from the top edge.
    pub row: u16,
    /// Keyboard modifiers held during this action.
    pub modifiers: Modifiers,
}

/// Button transitions, motion and scroll direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerKind {
    Down(PointerButton),
    Up(PointerButton),
    Drag(PointerButton),
    Moved,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
}

/// Button associated with a press, release or drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerButton {
    Left,
    Middle,
    Right,
}
