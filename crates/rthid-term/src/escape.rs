//! Escape sequence framing for direct terminals and tmux DCS passthrough.

use std::fmt::Write as _;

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
    /// Selects tmux passthrough when `is_tmux` is true, otherwise direct framing.
    #[must_use]
    pub const fn new(is_tmux: bool) -> Self {
        if is_tmux { Self::Tmux } else { Self::Direct }
    }

    /// Whether sequences are wrapped for tmux passthrough.
    #[must_use]
    pub const fn is_tmux(self) -> bool {
        matches!(self, Self::Tmux)
    }

    /// Opening wrapper emitted before a passthrough-framed sequence.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::Tmux => "\x1bPtmux;",
        }
    }

    /// Escape introducer used inside a framed sequence.
    #[must_use]
    pub const fn esc(self) -> &'static str {
        match self {
            Self::Direct => "\x1b",
            Self::Tmux => "\x1b\x1b",
        }
    }

    /// Closing wrapper emitted after a passthrough-framed sequence.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Direct => "",
            Self::Tmux => "\x1b\\",
        }
    }

    /// Writes a framed sequence by supplying the active escape introducer to `body`.
    pub fn write_framed(self, out: &mut String, body: impl FnOnce(&mut String, &str)) {
        out.push_str(self.prefix());
        body(out, self.esc());
        out.push_str(self.suffix());
    }

    /// Appends a raw escape sequence into an already-opened frame, doubling every
    /// `ESC` byte when running inside tmux passthrough.
    pub fn append_raw(self, raw: &str, out: &mut String) {
        match self {
            Self::Direct => out.push_str(raw),
            Self::Tmux => {
                for (i, part) in raw.split('\x1b').enumerate() {
                    if i > 0 {
                        out.push_str("\x1b\x1b");
                    }
                    out.push_str(part);
                }
            }
        }
    }

    /// Erases a `width` by `height` cell rectangle starting at the cursor without
    /// moving the final cursor position.
    ///
    /// Uses ECH (`CSI n X`) and cursor down/up so transparent overlay images do not
    /// leave stale text behind in terminals where DECERA is unsupported.
    pub fn write_clear_area(self, out: &mut String, width: u16, height: u16) {
        if width == 0 || height == 0 {
            return;
        }
        let esc = self.esc();
        if height == 1 {
            let _ = write!(out, "{esc}[{width}X");
        } else {
            for _ in 0..height {
                let _ = write!(out, "{esc}[{width}X{esc}[1B");
            }
            let _ = write!(out, "{esc}[{height}A");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_matches_direct_and_tmux_conventions() {
        let mut direct = String::new();
        Passthrough::Direct.write_framed(&mut direct, |out, esc| {
            out.push_str(esc);
            out.push_str("[5n");
        });
        assert_eq!(direct, "\x1b[5n");

        let mut tmux = String::new();
        Passthrough::Tmux.write_framed(&mut tmux, |out, esc| {
            out.push_str(esc);
            out.push_str("[5n");
        });
        assert_eq!(tmux, "\x1bPtmux;\x1b\x1b[5n\x1b\\");
    }

    #[test]
    fn append_raw_doubles_every_escape_only_in_tmux() {
        let raw = "\x1bPq#0;2;0;0;0\x1b\\";
        let mut direct = String::new();
        Passthrough::Direct.append_raw(raw, &mut direct);
        assert_eq!(direct, raw);

        let mut tmux = String::new();
        Passthrough::Tmux.append_raw(raw, &mut tmux);
        assert_eq!(tmux, "\x1b\x1bPq#0;2;0;0;0\x1b\x1b\\");
    }

    #[test]
    fn clear_area_handles_empty_single_row_and_multi_row() {
        let mut out = String::new();
        Passthrough::Direct.write_clear_area(&mut out, 0, 3);
        Passthrough::Direct.write_clear_area(&mut out, 3, 0);
        assert!(out.is_empty());

        Passthrough::Direct.write_clear_area(&mut out, 5, 1);
        assert_eq!(out, "\x1b[5X");

        out.clear();
        Passthrough::Tmux.write_clear_area(&mut out, 4, 2);
        assert_eq!(
            out,
            "\x1b\x1b[4X\x1b\x1b[1B\x1b\x1b[4X\x1b\x1b[1B\x1b\x1b[2A"
        );
    }
}
