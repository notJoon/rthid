//! Terminal environment detection, cell geometry, and stdio capability probing.
//!
//! Call [`probe_terminal`] for the default 200 ms probe, or [`probe_terminal_with_options`] /
//! [`TerminalEnv::probe`] to customize queries and timeout.
//!
//! Pure classification without reading process environment variables or touching stdio:
//!
//! ```
//! use rthid_term::probe::{TerminalEnv, TerminalEnvVars, TerminalKind};
//!
//! let env = TerminalEnv::from_vars(
//!     TerminalEnvVars::default()
//!         .term("tmux-256color")
//!         .term_program("tmux")
//!         .lc_terminal("iTerm2")
//!         .tmux("/tmp/tmux-501/default,1,0"),
//! );
//! assert_eq!(env.kind(), TerminalKind::Iterm2);
//! assert!(env.passthrough().is_tmux());
//! assert!(env.iterm2_hint());
//! ```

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
#[non_exhaustive]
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

/// Snapshot of terminal-identifying environment variables for pure classification via
/// [`TerminalEnv::from_vars`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TerminalEnvVars<'a> {
    /// Value of `TERM`.
    pub term: Option<&'a str>,
    /// Value of `TERM_PROGRAM`.
    pub term_program: Option<&'a str>,
    /// Value of `LC_TERMINAL`.
    pub lc_terminal: Option<&'a str>,
    /// Value of `TMUX`.
    pub tmux: Option<&'a str>,
    /// Value of `ITERM_SESSION_ID`.
    pub iterm_session_id: Option<&'a str>,
    /// Value of `WEZTERM_EXECUTABLE`.
    pub wezterm_executable: Option<&'a str>,
    /// Value of `KONSOLE_VERSION`.
    pub konsole_version: Option<&'a str>,
}

impl<'a> TerminalEnvVars<'a> {
    /// Sets `TERM`.
    #[must_use]
    pub const fn term(mut self, value: &'a str) -> Self {
        self.term = Some(value);
        self
    }

    /// Sets `TERM_PROGRAM`.
    #[must_use]
    pub const fn term_program(mut self, value: &'a str) -> Self {
        self.term_program = Some(value);
        self
    }

    /// Sets `LC_TERMINAL`.
    #[must_use]
    pub const fn lc_terminal(mut self, value: &'a str) -> Self {
        self.lc_terminal = Some(value);
        self
    }

    /// Sets `TMUX`.
    #[must_use]
    pub const fn tmux(mut self, value: &'a str) -> Self {
        self.tmux = Some(value);
        self
    }

    /// Sets `ITERM_SESSION_ID`.
    #[must_use]
    pub const fn iterm_session_id(mut self, value: &'a str) -> Self {
        self.iterm_session_id = Some(value);
        self
    }

    /// Sets `WEZTERM_EXECUTABLE`.
    #[must_use]
    pub const fn wezterm_executable(mut self, value: &'a str) -> Self {
        self.wezterm_executable = Some(value);
        self
    }

    /// Sets `KONSOLE_VERSION`.
    #[must_use]
    pub const fn konsole_version(mut self, value: &'a str) -> Self {
        self.konsole_version = Some(value);
        self
    }
}

/// Environment-derived terminal identity and passthrough framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalEnv {
    kind: TerminalKind,
    passthrough: Passthrough,
    iterm2_hint: bool,
}

impl TerminalEnv {
    /// Inspects the current process environment (`TERM`, `TERM_PROGRAM`, `LC_TERMINAL`, `TMUX`,
    /// `ITERM_SESSION_ID`, `WEZTERM_EXECUTABLE`, and `KONSOLE_VERSION`).
    #[must_use]
    pub fn from_env() -> Self {
        let term = env::var("TERM").ok();
        let term_program = env::var("TERM_PROGRAM").ok();
        let lc_terminal = env::var("LC_TERMINAL").ok();
        let tmux = env::var("TMUX").ok();
        let iterm_session_id = env::var("ITERM_SESSION_ID").ok();
        let wezterm_executable = env::var("WEZTERM_EXECUTABLE").ok();
        let konsole_version = env::var("KONSOLE_VERSION").ok();
        Self::from_vars(TerminalEnvVars {
            term: term.as_deref(),
            term_program: term_program.as_deref(),
            lc_terminal: lc_terminal.as_deref(),
            tmux: tmux.as_deref(),
            iterm_session_id: iterm_session_id.as_deref(),
            wezterm_executable: wezterm_executable.as_deref(),
            konsole_version: konsole_version.as_deref(),
        })
    }

    /// Classifies a terminal purely from supplied environment variable values.
    ///
    /// Precedence for [`TerminalKind`]: `TERM_PROGRAM=Apple_Terminal` >
    /// `TERM_PROGRAM=iTerm.app` / `LC_TERMINAL=iTerm2` > non-empty `WEZTERM_EXECUTABLE` >
    /// non-empty `KONSOLE_VERSION` > [`TerminalKind::Other`].
    #[must_use]
    pub fn from_vars(vars: TerminalEnvVars<'_>) -> Self {
        let is_tmux = vars.tmux.is_some_and(|s| !s.is_empty())
            || vars.term_program == Some("tmux")
            || vars.term.is_some_and(|s| s.starts_with("tmux"));
        let is_wezterm = vars.wezterm_executable.is_some_and(|s| !s.is_empty());
        let is_konsole = vars.konsole_version.is_some_and(|s| !s.is_empty());
        let kind = match (vars.term_program, vars.lc_terminal) {
            (Some("Apple_Terminal"), _) => TerminalKind::AppleTerminal,
            (Some("iTerm.app"), _) | (_, Some("iTerm2")) => TerminalKind::Iterm2,
            _ if is_wezterm => TerminalKind::WezTerm,
            _ if is_konsole => TerminalKind::Konsole,
            _ => TerminalKind::Other,
        };
        let iterm2_hint = kind == TerminalKind::Iterm2
            || is_wezterm
            || is_konsole
            || vars.iterm_session_id.is_some_and(|s| !s.is_empty())
            || vars.term_program.is_some_and(|p| {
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
            || vars.lc_terminal.is_some_and(|t| t.contains("iTerm"));
        Self {
            kind,
            passthrough: if is_tmux {
                Passthrough::Tmux
            } else {
                Passthrough::Direct
            },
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

    /// Queries the terminal over stdio using this pre-classified environment and `options`.
    ///
    /// # Side effects
    ///
    /// - When [`Passthrough::Tmux`] is active and [`ProbeOptions::enable_tmux_passthrough`] is
    ///   `true`, runs `tmux set -p allow-passthrough on`.
    /// - On Unix, temporarily clears `ICANON` and `ECHO` on `stdin` (restored on exit), writes
    ///   capability and cell-size escape queries to `stdout`, and polls `stdin` for up to
    ///   [`ProbeOptions::timeout`]. Any unrelated bytes arriving on `stdin` during the probe
    ///   window are consumed and discarded.
    /// - Falls back to `TIOCGWINSZ` on `stdout` if the terminal does not answer `CSI 16 t`.
    /// - On non-Unix platforms or when `stdin` is not a TTY, stdio probing is skipped and
    ///   [`TerminalProfile::status`] is [`ProbeStatus::Unavailable`].
    #[must_use]
    pub fn probe(self, options: ProbeOptions) -> TerminalProfile {
        if self.passthrough.is_tmux() && options.enable_tmux_passthrough {
            enable_tmux_passthrough();
        }
        let query = build_query(self.passthrough, options);
        let (parsed, status) = match query_stdio(&query, options.timeout) {
            Ok(replies) => {
                let status = if replies.done {
                    ProbeStatus::Completed
                } else {
                    ProbeStatus::TimedOut
                };
                (replies, status)
            }
            Err(_) => (ParsedReplies::default(), ProbeStatus::Unavailable),
        };
        let (cell_size, cell_size_source) = match parsed.cell_size {
            Some(size) => (Some(size), Some(CellSizeSource::TerminalQuery)),
            None => match winsize_cell_size() {
                Some(size) => (Some(size), Some(CellSizeSource::IoCtl)),
                None => (None, None),
            },
        };
        TerminalProfile {
            env: self,
            cell_size,
            cell_size_source,
            graphics: ProbedGraphics {
                kitty: parsed.kitty,
                sixel: parsed.sixel,
                iterm2_hint: self.iterm2_hint,
            },
            status,
        }
    }
}

/// Controls which terminal capabilities [`probe_terminal_with_options`] queries over stdio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProbeOptions {
    /// Maximum time to wait for terminal query responses. Defaults to 200 ms.
    pub timeout: Duration,
    /// Send a Kitty graphics query (`_Ga=q`). Defaults to `true`.
    pub query_kitty: bool,
    /// Send a Primary Device Attributes query (`CSI c`) to check Sixel support. Defaults to `true`.
    pub query_sixel: bool,
    /// Run `tmux set -p allow-passthrough on` when running inside tmux. Defaults to `true`.
    pub enable_tmux_passthrough: bool,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(200),
            query_kitty: true,
            query_sixel: true,
            enable_tmux_passthrough: true,
        }
    }
}

impl ProbeOptions {
    /// Overrides the stdio response timeout.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Enables or disables the Kitty graphics query (`_Ga=q`).
    #[must_use]
    pub const fn with_query_kitty(mut self, enabled: bool) -> Self {
        self.query_kitty = enabled;
        self
    }

    /// Enables or disables the Primary Device Attributes (`CSI c`) Sixel query.
    #[must_use]
    pub const fn with_query_sixel(mut self, enabled: bool) -> Self {
        self.query_sixel = enabled;
        self
    }

    /// Enables or disables running `tmux set -p allow-passthrough on` before querying in tmux.
    #[must_use]
    pub const fn with_enable_tmux_passthrough(mut self, enabled: bool) -> Self {
        self.enable_tmux_passthrough = enabled;
        self
    }
}

/// Outcome of the stdio query phase of [`probe_terminal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProbeStatus {
    /// The terminal answered the DSR terminator (`CSI 5 n`) before the timeout.
    Completed,
    /// The timeout expired before the DSR terminator arrived; partial replies may still be set.
    TimedOut,
    /// Stdio could not be queried (non-TTY stdin, I/O error, or non-Unix platform).
    Unavailable,
}

/// Where [`TerminalProfile::cell_size`] was obtained from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CellSizeSource {
    /// Reported by the terminal via `CSI 16 t`.
    TerminalQuery,
    /// Computed from the OS window pixel size via `TIOCGWINSZ`.
    IoCtl,
}

/// Raw graphics capabilities observed from terminal replies and environment hints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProbedGraphics {
    /// Terminal answered `OK` to the Kitty graphics query.
    pub kitty: bool,
    /// Terminal Primary Device Attributes reported Sixel support (`4`).
    pub sixel: bool,
    /// Environment variables hint at iTerm2 inline image protocol support.
    pub iterm2_hint: bool,
}

impl ProbedGraphics {
    /// Sets whether Kitty graphics support was detected.
    #[must_use]
    pub const fn with_kitty(mut self, kitty: bool) -> Self {
        self.kitty = kitty;
        self
    }

    /// Sets whether Sixel graphics support was detected.
    #[must_use]
    pub const fn with_sixel(mut self, sixel: bool) -> Self {
        self.sixel = sixel;
        self
    }

    /// Sets whether environment variables hint at iTerm2 inline image support.
    #[must_use]
    pub const fn with_iterm2_hint(mut self, iterm2_hint: bool) -> Self {
        self.iterm2_hint = iterm2_hint;
        self
    }
}

/// Complete terminal profile returned by [`probe_terminal`] and [`probe_terminal_with_options`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TerminalProfile {
    /// Environment-derived terminal identity and passthrough framing.
    pub env: TerminalEnv,
    /// Detected character cell size, if available from `CSI 16 t` or `TIOCGWINSZ`.
    pub cell_size: Option<CellSize>,
    /// Source of [`Self::cell_size`], when present.
    pub cell_size_source: Option<CellSizeSource>,
    /// Graphics capabilities reported by the terminal and environment.
    pub graphics: ProbedGraphics,
    /// Outcome of the stdio query phase.
    pub status: ProbeStatus,
}

impl TerminalProfile {
    /// Creates a synthetic profile from `env` with no probed cell size and
    /// [`ProbeStatus::Unavailable`]. Useful for tests and custom protocol selection.
    #[must_use]
    pub const fn new(env: TerminalEnv) -> Self {
        Self {
            env,
            cell_size: None,
            cell_size_source: None,
            graphics: ProbedGraphics {
                kitty: false,
                sixel: false,
                iterm2_hint: env.iterm2_hint(),
            },
            status: ProbeStatus::Unavailable,
        }
    }

    /// Sets the detected cell size (marking its source as [`CellSizeSource::TerminalQuery`]).
    #[must_use]
    pub const fn with_cell_size(mut self, cell_size: CellSize) -> Self {
        self.cell_size = Some(cell_size);
        self.cell_size_source = Some(CellSizeSource::TerminalQuery);
        self
    }

    /// Overrides the reported source of [`Self::cell_size`].
    #[must_use]
    pub const fn with_cell_size_source(mut self, source: CellSizeSource) -> Self {
        self.cell_size_source = Some(source);
        self
    }

    /// Replaces the probed graphics capability flags.
    #[must_use]
    pub const fn with_graphics(mut self, graphics: ProbedGraphics) -> Self {
        self.graphics = graphics;
        self
    }

    /// Sets the stdio probe status.
    #[must_use]
    pub const fn with_status(mut self, status: ProbeStatus) -> Self {
        self.status = status;
        self
    }
}

/// Queries the current terminal over stdio with [`ProbeOptions::default`].
///
/// Equivalent to `probe_terminal_with_options(ProbeOptions::default())`.
/// See [`TerminalEnv::probe`] for side effects and platform behavior.
#[must_use]
pub fn probe_terminal() -> TerminalProfile {
    probe_terminal_with_options(ProbeOptions::default())
}

/// Queries the current terminal over stdio with custom `options`.
///
/// Uses non-blocking `poll(2)` on stdin so timing out never leaves a background reader thread
/// blocking on future input. See [`TerminalEnv::probe`] for full side effects and platform
/// behavior.
#[must_use]
pub fn probe_terminal_with_options(options: ProbeOptions) -> TerminalProfile {
    TerminalEnv::from_env().probe(options)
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
    passthrough.write_framed(&mut query, |frame| {
        let esc = frame.esc();
        if options.query_kitty {
            let _ = write!(frame, "{esc}_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA{esc}\\");
        }
        if options.query_sixel {
            let _ = write!(frame, "{esc}[c");
        }
        // Cell size in pixels (`CSI 16 t`) followed by DSR (`CSI 5 n`) terminator.
        let _ = write!(frame, "{esc}[16t{esc}[5n");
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
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "stdio terminal probing is only supported on Unix",
    ))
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
        let apple = TerminalEnv::from_vars(
            TerminalEnvVars::default()
                .term("xterm-256color")
                .term_program("Apple_Terminal")
                .lc_terminal("iTerm2"),
        );
        assert_eq!(apple.kind(), TerminalKind::AppleTerminal);
        assert!(!apple.passthrough().is_tmux());

        let iterm_tmux = TerminalEnv::from_vars(
            TerminalEnvVars::default()
                .term("tmux-256color")
                .term_program("tmux")
                .lc_terminal("iTerm2")
                .tmux("/tmp/tmux-501/default,1,0")
                .iterm_session_id("w0t0p0"),
        );
        assert_eq!(iterm_tmux.kind(), TerminalKind::Iterm2);
        assert!(iterm_tmux.passthrough().is_tmux());
        assert!(iterm_tmux.iterm2_hint());

        let wez = TerminalEnv::from_vars(
            TerminalEnvVars::default()
                .term("xterm-256color")
                .term_program("WezTerm")
                .wezterm_executable("/usr/bin/wezterm"),
        );
        assert_eq!(wez.kind(), TerminalKind::WezTerm);
        assert!(wez.iterm2_hint());

        let konsole = TerminalEnv::from_vars(
            TerminalEnvVars::default()
                .term("xterm-256color")
                .konsole_version("240800"),
        );
        assert_eq!(konsole.kind(), TerminalKind::Konsole);
        assert!(konsole.iterm2_hint());

        let other = TerminalEnv::from_vars(TerminalEnvVars::default().term("xterm-kitty"));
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
            ProbeOptions::default()
                .with_timeout(Duration::from_millis(50))
                .with_query_kitty(false)
                .with_query_sixel(false),
        );
        assert_eq!(minimal, "\x1b[16t\x1b[5n");

        let full_tmux = build_query(Passthrough::Tmux, ProbeOptions::default());
        assert!(full_tmux.starts_with("\x1bPtmux;"));
        assert!(full_tmux.ends_with("\x1b\\"));
        assert!(full_tmux.contains("\x1b\x1b_Gi=31,"));
        assert!(full_tmux.contains("\x1b\x1b[c"));
        assert!(full_tmux.contains("\x1b\x1b[16t\x1b\x1b[5n"));
    }

    #[test]
    fn synthetic_profile_builder_preserves_env_and_updates_fields() {
        let env = TerminalEnv::from_vars(TerminalEnvVars::default().term_program("iTerm.app"));
        let cell = CellSize::new(10, 20).unwrap();
        let profile = TerminalProfile::new(env)
            .with_cell_size(cell)
            .with_cell_size_source(CellSizeSource::IoCtl)
            .with_status(ProbeStatus::Completed);
        assert_eq!(profile.env, env);
        assert_eq!(profile.cell_size, Some(cell));
        assert_eq!(profile.cell_size_source, Some(CellSizeSource::IoCtl));
        assert!(profile.graphics.iterm2_hint);
        assert_eq!(profile.status, ProbeStatus::Completed);
    }
}
