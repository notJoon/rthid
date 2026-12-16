//! Escape sequence framing for direct terminals and tmux DCS passthrough.
//!
//! Use [`Passthrough::write_framed`] with the scoped [`FrameWriter`] it passes to the closure so
//! raw escape sequences cannot accidentally be emitted with doubled `ESC` bytes outside a tmux
//! passthrough frame.
//!
//! ```
//! use std::fmt::Write as _;
//! use rthid_term::escape::Passthrough;
//!
//! let mut out = String::new();
//! Passthrough::Tmux.write_framed(&mut out, |frame| {
//!     let esc = frame.esc();
//!     let _ = write!(frame, "{esc}[5n");
//! });
//! assert_eq!(out, "\x1bPtmux;\x1b\x1b[5n\x1b\\");
//! ```

use std::fmt;

/// How escape sequences are framed for the outer terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Passthrough {
    /// Emit escape sequences directly to the terminal.
    #[default]
    Direct,
    /// Wrap escape sequences in tmux DCS passthrough (`ESC P tmux; ... ESC \`),
    /// doubling every inner `ESC`.
    Tmux,
}

impl Passthrough {
    /// Whether sequences are wrapped for tmux passthrough.
    #[must_use]
    pub const fn is_tmux(self) -> bool {
        matches!(self, Self::Tmux)
    }

    const fn prefix(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::Tmux => "\x1bPtmux;",
        }
    }

    const fn esc(self) -> &'static str {
        match self {
            Self::Direct => "\x1b",
            Self::Tmux => "\x1b\x1b",
        }
    }

    const fn suffix(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::Tmux => "\x1b\\",
        }
    }

    /// Writes one framed escape payload into `out`.
    ///
    /// In [`Passthrough::Tmux`] mode this wraps everything written through `body`'s
    /// [`FrameWriter`] in `ESC P tmux; ... ESC \`. In [`Passthrough::Direct`] mode no wrapper is
    /// added.
    pub fn write_framed(self, out: &mut String, body: impl FnOnce(&mut FrameWriter<'_>)) {
        out.push_str(self.prefix());
        let mut frame = FrameWriter {
            out,
            passthrough: self,
        };
        body(&mut frame);
        out.push_str(self.suffix());
    }
}

/// Scoped writer active inside [`Passthrough::write_framed`].
///
/// Guarantees that doubled `ESC` sequences are only written while a tmux DCS passthrough frame is
/// open.
pub struct FrameWriter<'a> {
    out: &'a mut String,
    passthrough: Passthrough,
}

impl FrameWriter<'_> {
    /// Active escape introducer for this frame (`\x1b` directly, `\x1b\x1b` inside tmux).
    #[must_use]
    pub const fn esc(&self) -> &'static str {
        self.passthrough.esc()
    }

    /// Appends the active escape introducer.
    pub fn push_esc(&mut self) {
        self.out.push_str(self.passthrough.esc());
    }

    /// Appends literal text containing no unescaped `ESC` bytes.
    pub fn push_str(&mut self, text: &str) {
        self.out.push_str(text);
    }

    /// Appends a single character.
    pub fn push_char(&mut self, ch: char) {
        self.out.push(ch);
    }

    /// Appends a raw escape sequence into the active frame, doubling every `ESC` byte when
    /// running under [`Passthrough::Tmux`].
    pub fn append_raw(&mut self, raw: &str) {
        match self.passthrough {
            Passthrough::Direct => self.out.push_str(raw),
            Passthrough::Tmux => {
                let mut parts = raw.split('\x1b');
                if let Some(first) = parts.next() {
                    self.out.push_str(first);
                    for part in parts {
                        self.out.push_str("\x1b\x1b");
                        self.out.push_str(part);
                    }
                }
            }
        }
    }

    /// Direct mutable access to the underlying buffer for zero-copy encoders (such as base64)
    /// whose output never contains `ESC` bytes.
    pub fn buffer_mut(&mut self) -> &mut String {
        self.out
    }
}

impl fmt::Write for FrameWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.out.push_str(s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    #[test]
    fn framing_matches_direct_and_tmux_conventions() {
        let mut direct = String::new();
        Passthrough::Direct.write_framed(&mut direct, |frame| {
            frame.push_esc();
            frame.push_str("[5n");
        });
        assert_eq!(direct, "\x1b[5n");

        let mut tmux = String::new();
        Passthrough::Tmux.write_framed(&mut tmux, |frame| {
            let esc = frame.esc();
            let _ = write!(frame, "{esc}[5n");
        });
        assert_eq!(tmux, "\x1bPtmux;\x1b\x1b[5n\x1b\\");
    }

    #[test]
    fn append_raw_doubles_every_escape_only_in_tmux() {
        let raw = "\x1bPq#0;2;0;0;0\x1b\\";
        let mut direct = String::new();
        Passthrough::Direct.write_framed(&mut direct, |frame| {
            frame.append_raw(raw);
        });
        assert_eq!(direct, raw);

        let mut tmux = String::new();
        Passthrough::Tmux.write_framed(&mut tmux, |frame| {
            frame.append_raw(raw);
        });
        assert_eq!(tmux, "\x1bPtmux;\x1b\x1bPq#0;2;0;0;0\x1b\x1b\\\x1b\\");
    }
}
