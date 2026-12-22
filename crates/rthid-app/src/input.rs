//! Keys, pointer input and pasted text delivered by a frontend.

/// Input dispatched by the frontend event loop.
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    /// Keyboard transition with its modifiers.
    Key(Key),
    /// Pointer motion or button transition.
    Pointer(Pointer),
    /// Text supplied in one paste.
    Paste(String),
    /// New display width and height.
    Resize(u16, u16),
}

/// A key and the modifiers held when its state changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Logical key reported by the frontend.
    pub code: KeyCode,
    /// Modifier state at the time of the event.
    pub modifiers: Modifiers,
    /// Distinguishes held keys from releases.
    pub kind: KeyKind,
}

impl Key {
    /// Constructs an initial press.
    pub fn new(code: KeyCode, modifiers: Modifiers) -> Self {
        Self {
            code,
            modifiers,
            kind: KeyKind::Press,
        }
    }
}

/// Logical keys used by shortcuts and text editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    /// Unicode character reported by the frontend.
    Char(char),
    /// Return or keypad enter.
    Enter,
    /// Escape key.
    Esc,
    /// Remove the preceding character in a field.
    Backspace,
    /// Remove the following character in a field.
    Delete,
    /// Forward tab.
    Tab,
    /// Reverse tab.
    BackTab,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Jump to the beginning.
    Home,
    /// Jump to the end.
    End,
    /// Navigate one page up.
    PageUp,
    /// Navigate one page down.
    PageDown,
    /// Function key number.
    F(u8),
    /// An unbound key can still dismiss a confirmation.
    Other,
}

/// Phase of a keyboard event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// Initial key press.
    Press,
    /// Repeated input while held.
    Repeat,
    /// Key lifted.
    Release,
}

/// Held modifiers, including those that disqualify an exact shortcut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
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
    pub const NONE: Self = Self {
        shift: false,
        control: false,
        alt: false,
        super_key: false,
        hyper: false,
        meta: false,
    };

    /// Control held on its own.
    pub const CONTROL: Self = Self {
        control: true,
        ..Self::NONE
    };
}

/// Pointer input in the display coordinates of the preview surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer {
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
pub enum PointerKind {
    /// Button pressed at the pointer.
    Down(PointerButton),
    /// Button released at the pointer.
    Up(PointerButton),
    /// Motion with the given button held.
    Drag(PointerButton),
    /// Motion without a button transition.
    Moved,
    /// Scroll toward the top.
    ScrollUp,
    /// Scroll toward the bottom.
    ScrollDown,
    /// Scroll toward the left.
    ScrollLeft,
    /// Scroll toward the right.
    ScrollRight,
}

/// Button associated with a press, release or drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    /// Primary button.
    Left,
    /// Middle button.
    Middle,
    /// Secondary button.
    Right,
}
