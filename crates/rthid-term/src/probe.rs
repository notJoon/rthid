//! Terminal environment detection, cell geometry, and stdio capability probing.

use std::{
    env,
    fmt::Write as _,
    io::{self, Write},
    num::NonZeroU16,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::escape::Passthrough;

/// Non-zero pixel dimensions of one terminal character cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSize {
    width: NonZeroU16,
    height: NonZeroU16,
}

impl CellSize {
    /// Creates a cell size, returning `None` if either axis is zero.
    #[must_use]
    pub const fn new(width: u16, height: u16) -> Option<Self> {
        let Some(width) = NonZeroU16::new(width) else {
            return None;
        };
        let Some(height) = NonZeroU16::new(height) else {
            return None;
        };
        Some(Self { width, height })
    }

    /// Cell width in pixels (or logical points where the terminal reports points).
    #[must_use]
    pub const fn width(self) -> u16 {
        self.width.get()
    }

    /// Cell height in pixels (or logical points where the terminal reports points).
    #[must_use]
    pub const fn height(self) -> u16 {
        self.height.get()
    }

    /// Cell height divided by width. Always positive and finite.
    #[must_use]
    pub fn aspect(self) -> f64 {
        f64::from(self.height.get()) / f64::from(self.width.get())
    }
}

/// Terminal emulator family recognized from environment variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    /// macOS Terminal.app, which supports no inline image protocol.
    AppleTerminal,
    /// iTerm2 (direct or behind tmux).
    Iterm2,
    /// WezTerm.
    WezTerm,
    /// KDE Konsole.
    Konsole,
    /// Any other terminal emulator.
    Other,
}

/// Environment-derived terminal identity and passthrough framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalEnv {
    kind: TerminalKind,
    passthrough: Passthrough,
    iterm2_hint: bool,
}

impl TerminalEnv {
    /// Inspects the current process environment.
    #[must_use]
    pub fn from_env() -> Self {
        let term = env::var("TERM").ok();
        let term_program = env::var("TERM_PROGRAM").ok();
        let lc_terminal = env::var("LC_TERMINAL").ok();
        let tmux = env::var("TMUX").ok();
        let iterm_session = env::var("ITERM_SESSION_ID").ok();
        let wezterm = env::var("WEZTERM_EXECUTABLE").ok();
        let konsole = env::var("KONSOLE_VERSION").ok();
        Self::detect(
            term.as_deref(),
            term_program.as_deref(),
            lc_terminal.as_deref(),
            tmux.as_deref(),
            iterm_session.as_deref(),
            wezterm.as_deref(),
            konsole.as_deref(),
        )
    }

    /// Classifies a terminal purely from supplied environment variable values.
    #[must_use]
    pub fn detect(
        term: Option<&str>,
        term_program: Option<&str>,
        lc_terminal: Option<&str>,
        tmux: Option<&str>,
        iterm_session: Option<&str>,
        wezterm_executable: Option<&str>,
        konsole_version: Option<&str>,
    ) -> Self {
        let is_tmux = tmux.is_some_and(|s| !s.is_empty())
            || term_program == Some("tmux")
            || term.is_some_and(|s| s.starts_with("tmux"));
        let is_wezterm = wezterm_executable.is_some_and(|s| !s.is_empty());
        let is_konsole = konsole_version.is_some_and(|s| !s.is_empty());
        let kind = match (term_program, lc_terminal) {
            (Some("Apple_Terminal"), _) => TerminalKind::AppleTerminal,
            (Some("iTerm.app"), _) | (_, Some("iTerm2")) => TerminalKind::Iterm2,
            _ if is_wezterm => TerminalKind::WezTerm,
            _ if is_konsole => TerminalKind::Konsole,
            _ => TerminalKind::Other,
        };
        let iterm2_hint = kind == TerminalKind::Iterm2
            || is_wezterm
            || is_konsole
            || iterm_session.is_some_and(|s| !s.is_empty())
            || term_program.is_some_and(|p| {
                p.contains("iTerm")
                    || p.contains("WezTerm")
                    || p.contains("mintty")
                    || p.contains("vscode")
                    || p.contains("Tabby")
                    || p.contains("Hyper")
                    || p.contains("rio")
                    || p.contains("Bobcat")
                    || p.contains("WarpTerminal")
            })
            || lc_terminal.is_some_and(|t| t.contains("iTerm"));
        Self {
            kind,
            passthrough: Passthrough::new(is_tmux),
            iterm2_hint,
        }
    }

    /// Recognized terminal family.
    #[must_use]
    pub const fn kind(self) -> TerminalKind {
        self.kind
    }

    /// Escape sequence framing required for this terminal.
    #[must_use]
    pub const fn passthrough(self) -> Passthrough {
        self.passthrough
    }

    /// Whether environment variables indicate support for the iTerm2 inline image protocol.
    #[must_use]
    pub const fn iterm2_hint(self) -> bool {
        self.iterm2_hint
    }
}

/// Controls which terminal capabilities [`probe_terminal`] queries over stdio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeOptions {
    /// Maximum time to wait for terminal query responses.
    pub timeout: Duration,
    /// Send a Kitty graphics query (`_Ga=q`).
    pub query_kitty: bool,
    /// Send a Primary Device Attributes query (`CSI c`) to check Sixel support.
    pub query_sixel: bool,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(200),
            query_kitty: true,
            query_sixel: true,
        }
    }
}

/// Raw graphics capabilities observed from terminal replies and environment hints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProbedGraphics {
    /// Terminal answered `OK` to the Kitty graphics query.
    pub kitty: bool,
    /// Terminal Primary Device Attributes reported Sixel support (`4`).
    pub sixel: bool,
    /// Environment variables hint at iTerm2 inline image protocol support.
    pub iterm2_hint: bool,
}

/// Complete terminal profile returned by [`probe_terminal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalProfile {
    /// Recognized terminal family.
    pub kind: TerminalKind,
    /// Escape framing required for this terminal.
    pub passthrough: Passthrough,
    /// Detected character cell size, if available from `CSI 16 t` or `TIOCGWINSZ`.
    pub cell_size: Option<CellSize>,
    /// Graphics capabilities reported by the terminal.
    pub graphics: ProbedGraphics,
}

/// Queries the terminal over stdio for cell size and graphics capabilities.
///
/// Enables `allow-passthrough` for the active tmux pane when running inside tmux.
/// Uses non-blocking `poll(2)` on stdin so timing out never leaves a background
/// reader thread blocking on future input.
#[must_use]
pub fn probe_terminal(options: ProbeOptions) -> TerminalProfile {
    let env = TerminalEnv::from_env();
    let passthrough = env.passthrough();
    if passthrough.is_tmux() {
        enable_tmux_passthrough();
    }
    let query = build_query(passthrough, options);
    let parsed = query_stdio(&query, options.timeout).unwrap_or_default();
    let cell_size = parsed.cell_size.or_else(winsize_cell_size);
    TerminalProfile {
        kind: env.kind(),
        passthrough,
        cell_size,
        graphics: ProbedGraphics {
            kitty: parsed.kitty,
            sixel: parsed.sixel,
            iterm2_hint: env.iterm2_hint(),
        },
    }
}

fn enable_tmux_passthrough() {
    let _ = Command::new("tmux")
        .args(["set", "-p", "allow-passthrough", "on"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Builds the combined terminal capability and cell-size query string.
fn build_query(passthrough: Passthrough, options: ProbeOptions) -> String {
    let mut query = String::with_capacity(96);
    passthrough.write_framed(&mut query, |buf, esc| {
        if options.query_kitty {
            let _ = write!(buf, "{esc}_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA{esc}\\");
        }
        if options.query_sixel {
            let _ = write!(buf, "{esc}[c");
        }
        // Cell size in pixels (`CSI 16 t`) followed by DSR (`CSI 5 n`) terminator.
        let _ = write!(buf, "{esc}[16t{esc}[5n");
    });
    query
}

#[derive(Default, Debug, PartialEq, Eq)]
struct ParsedReplies {
    kitty: bool,
    sixel: bool,
    cell_size: Option<CellSize>,
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseState {
    Ground,
    Esc,
    Csi,
    Apc,
    ApcEsc,
}

/// Pure incremental parser for Kitty APC, DA1 Sixel, `CSI 16 t`, and `CSI 5 n` replies.
struct ResponseParser {
    state: ParseState,
    buf: String,
    replies: ParsedReplies,
}

impl ResponseParser {
    fn new() -> Self {
        Self {
            state: ParseState::Ground,
            buf: String::new(),
            replies: ParsedReplies::default(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            let ch = char::from(byte);
            match self.state {
                ParseState::Ground => {
                    if byte == 0x1b {
                        self.state = ParseState::Esc;
                    }
                }
                ParseState::Esc => match byte {
                    b'[' => {
                        self.buf.clear();
                        self.state = ParseState::Csi;
                    }
                    b'_' => {
                        self.buf.clear();
                        self.state = ParseState::Apc;
                    }
                    0x1b => {}
                    _ => self.state = ParseState::Ground,
                },
                ParseState::Csi => {
                    if (0x40..=0x7E).contains(&byte) {
                        self.handle_csi(ch);
                        self.buf.clear();
                        self.state = ParseState::Ground;
                    } else if byte == 0x1b {
                        self.buf.clear();
                        self.state = ParseState::Esc;
                    } else if self.buf.len() < 128 {
                        self.buf.push(ch);
                    }
                }
                ParseState::Apc => {
                    if byte == 0x1b {
                        self.state = ParseState::ApcEsc;
                    } else if byte == 0x07 {
                        self.handle_apc();
                        self.buf.clear();
                        self.state = ParseState::Ground;
                    } else if self.buf.len() < 128 {
                        self.buf.push(ch);
                    }
                }
                ParseState::ApcEsc => {
                    if byte == b'\\' {
                        self.handle_apc();
                        self.buf.clear();
                        self.state = ParseState::Ground;
                    } else {
                        self.buf.clear();
                        self.state = if byte == b'[' {
                            ParseState::Csi
                        } else if byte == b'_' {
                            ParseState::Apc
                        } else {
                            ParseState::Ground
                        };
                    }
                }
            }
        }
    }

    fn handle_csi(&mut self, final_byte: char) {
        match final_byte {
            // Device Status Report: `ESC [ 0 n` or `ESC [ 3 n`
            'n' if matches!(self.buf.as_str(), "0" | "3") => {
                self.replies.done = true;
            }
            // Primary Device Attributes: `ESC [ ? ... ; 4 ; ... c`
            'c' => {
                if let Some(params) = self.buf.strip_prefix('?')
                    && params.split(';').any(|param| param == "4")
                {
                    self.replies.sixel = true;
                }
            }
            // Cell size report: `ESC [ 6 ; <height> ; <width> t`
            't' => {
                let mut parts = self.buf.split(';');
                if parts.next() == Some("6")
                    && let (Some(h), Some(w), None) = (parts.next(), parts.next(), parts.next())
                    && let (Ok(h), Ok(w)) = (h.parse::<u16>(), w.parse::<u16>())
                {
                    self.replies.cell_size = CellSize::new(w, h);
                }
            }
            _ => {}
        }
    }

    fn handle_apc(&mut self) {
        // Kitty query response: `Gi=31;OK`
        if let Some(rest) = self.buf.strip_prefix('G')
            && let Some((params, status)) = rest.split_once(';')
            && status == "OK"
            && params.split(',').any(|p| p == "i=31")
        {
            self.replies.kitty = true;
        }
    }
}

#[cfg(unix)]
struct RawProbeGuard {
    fd: libc::c_int,
    original: libc::termios,
}

#[cfg(unix)]
impl RawProbeGuard {
    fn enter(fd: libc::c_int) -> io::Result<Self> {
        let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: `tcgetattr` initializes `original` on success for a valid tty fd.
        if unsafe { libc::tcgetattr(fd, original.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: initialized by `tcgetattr` above.
        let original = unsafe { original.assume_init() };
        let mut raw = original;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO);
        // SAFETY: `raw` is a valid termios copy for `fd`.
        if unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd, original })
    }
}

#[cfg(unix)]
impl Drop for RawProbeGuard {
    fn drop(&mut self) {
        // SAFETY: restores the original termios saved in `enter`.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

#[cfg(unix)]
fn query_stdio(query: &str, timeout: Duration) -> io::Result<ParsedReplies> {
    let stdin_fd = libc::STDIN_FILENO;
    let _guard = RawProbeGuard::enter(stdin_fd)?;
    {
        let mut stdout = io::stdout().lock();
        stdout.write_all(query.as_bytes())?;
        stdout.flush()?;
    }

    let deadline = Instant::now() + timeout;
    let mut parser = ResponseParser::new();
    let mut buf = [0u8; 256];
    while !parser.replies.done {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let wait_ms = remaining.as_millis().min(i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: stdin_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` points to one valid `pollfd` entry.
        let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
        if ready < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if ready == 0 {
            break;
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            break;
        }
        // SAFETY: `buf` is valid writable memory of `buf.len()` bytes.
        let n = unsafe { libc::read(stdin_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            break;
        }
        parser.feed(&buf[..n as usize]);
    }
    Ok(parser.replies)
}

#[cfg(not(unix))]
fn query_stdio(_query: &str, _timeout: Duration) -> io::Result<ParsedReplies> {
    Ok(ParsedReplies::default())
}

#[cfg(unix)]
fn winsize_cell_size() -> Option<CellSize> {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCGWINSZ` writes a `libc::winsize` struct to `&mut ws`.
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc != 0 || ws.ws_col == 0 || ws.ws_row == 0 || ws.ws_xpixel == 0 || ws.ws_ypixel == 0 {
        return None;
    }
    CellSize::new(ws.ws_xpixel / ws.ws_col, ws.ws_ypixel / ws.ws_row)
}

#[cfg(not(unix))]
fn winsize_cell_size() -> Option<CellSize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_size_rejects_zero_axes_and_computes_aspect() {
        assert_eq!(CellSize::new(0, 20), None);
        assert_eq!(CellSize::new(10, 0), None);
        let cell = CellSize::new(10, 20).unwrap();
        assert_eq!((cell.width(), cell.height()), (10, 20));
        assert_eq!(cell.aspect(), 2.0);
    }

    #[test]
    fn terminal_env_classifies_emulators_and_tmux() {
        let apple = TerminalEnv::detect(
            Some("xterm-256color"),
            Some("Apple_Terminal"),
            Some("iTerm2"),
            None,
            None,
            None,
            None,
        );
        assert_eq!(apple.kind(), TerminalKind::AppleTerminal);
        assert!(!apple.passthrough().is_tmux());

        let iterm_tmux = TerminalEnv::detect(
            Some("tmux-256color"),
            Some("tmux"),
            Some("iTerm2"),
            Some("/tmp/tmux-501/default,1,0"),
            Some("w0t0p0"),
            None,
            None,
        );
        assert_eq!(iterm_tmux.kind(), TerminalKind::Iterm2);
        assert!(iterm_tmux.passthrough().is_tmux());
        assert!(iterm_tmux.iterm2_hint());

        let wez = TerminalEnv::detect(
            Some("xterm-256color"),
            Some("WezTerm"),
            None,
            None,
            None,
            Some("/usr/bin/wezterm"),
            None,
        );
        assert_eq!(wez.kind(), TerminalKind::WezTerm);
        assert!(wez.iterm2_hint());

        let konsole = TerminalEnv::detect(
            Some("xterm-256color"),
            None,
            None,
            None,
            None,
            None,
            Some("240800"),
        );
        assert_eq!(konsole.kind(), TerminalKind::Konsole);
        assert!(konsole.iterm2_hint());

        let other = TerminalEnv::detect(Some("xterm-kitty"), None, None, None, None, None, None);
        assert_eq!(other.kind(), TerminalKind::Other);
        assert!(!other.iterm2_hint());
    }

    #[test]
    fn response_parser_extracts_kitty_sixel_cell_size_and_done() {
        let mut parser = ResponseParser::new();
        let stream = b"\x1b_Gi=31;OK\x1b\\\x1b[?62;1;4;22c\x1b[6;18;9t\x1b[0n";
        // Feed one byte at a time to exercise incremental transitions.
        for byte in stream {
            parser.feed(std::slice::from_ref(byte));
        }
        assert_eq!(
            parser.replies,
            ParsedReplies {
                kitty: true,
                sixel: true,
                cell_size: CellSize::new(9, 18),
                done: true,
            }
        );
    }

    #[test]
    fn response_parser_ignores_non_matching_da1_and_error_kitty() {
        let mut parser = ResponseParser::new();
        parser.feed(b"\x1b_Gi=31;EINVAL:bad\x1b\\\x1b[?62;1;14;22c\x1b[6;0;10t\x1b[0n");
        assert_eq!(
            parser.replies,
            ParsedReplies {
                kitty: false,
                sixel: false,
                cell_size: None,
                done: true,
            }
        );
    }

    #[test]
    fn build_query_omits_disabled_probes_and_wraps_tmux() {
        let minimal = build_query(
            Passthrough::Direct,
            ProbeOptions {
                timeout: Duration::from_millis(50),
                query_kitty: false,
                query_sixel: false,
            },
        );
        assert_eq!(minimal, "\x1b[16t\x1b[5n");

        let full_tmux = build_query(Passthrough::Tmux, ProbeOptions::default());
        assert!(full_tmux.starts_with("\x1bPtmux;"));
        assert!(full_tmux.ends_with("\x1b\\"));
        assert!(full_tmux.contains("\x1b\x1b_Gi=31,"));
        assert!(full_tmux.contains("\x1b\x1b[c"));
        assert!(full_tmux.contains("\x1b\x1b[16t\x1b\x1b[5n"));
    }
}
