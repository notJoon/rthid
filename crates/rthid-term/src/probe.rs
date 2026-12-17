//! Terminal environment detection, cell geometry, and stdio capability probing.
//!
//! Call [`probe_terminal`] for the default 200 ms probe, or [`probe_terminal_with_options`] /
//! [`TerminalEnv::probe`] to customize queries and timeout.
//!
//! Pure classification without reading process environment variables or touching stdio:
//!
//! ```
//! use rthid_term::probe::{TerminalEnv, TerminalKind};
//!
//! let env = TerminalEnv::from_vars([
//!     ("TERM", "tmux-256color"),
//!     ("TERM_PROGRAM", "tmux"),
//!     ("LC_TERMINAL", "iTerm2"),
//!     ("TMUX", "/tmp/tmux-501/default,1,0"),
//! ]);
//! assert_eq!(env.kind(), TerminalKind::Iterm2);
//! assert!(env.passthrough().is_tmux());
//! assert!(env.iterm2_hint());
//! ```

use std::{env, num::NonZeroU16, time::Duration};

#[cfg(unix)]
mod unix;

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
        match (NonZeroU16::new(width), NonZeroU16::new(height)) {
            (Some(width), Some(height)) => Some(Self { width, height }),
            _ => None,
        }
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

/// Environment-derived terminal identity and passthrough framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalEnv {
    kind: TerminalKind,
    passthrough: Passthrough,
    iterm2_hint: bool,
}

impl Default for TerminalEnv {
    fn default() -> Self {
        Self::new(TerminalKind::Other, Passthrough::Direct)
    }
}

impl TerminalEnv {
    /// Creates a terminal environment with the default iTerm2 inline-image hint for `kind`
    /// (`true` for [`TerminalKind::Iterm2`], [`TerminalKind::WezTerm`], and
    /// [`TerminalKind::Konsole`]; `false` otherwise).
    #[must_use]
    pub const fn new(kind: TerminalKind, passthrough: Passthrough) -> Self {
        Self {
            kind,
            passthrough,
            iterm2_hint: matches!(
                kind,
                TerminalKind::Iterm2 | TerminalKind::WezTerm | TerminalKind::Konsole
            ),
        }
    }

    /// Inspects the current process environment (`TERM`, `TERM_PROGRAM`, `LC_TERMINAL`, `TMUX`,
    /// `ITERM_SESSION_ID`, `WEZTERM_EXECUTABLE`, and `KONSOLE_VERSION`).
    #[must_use]
    pub fn from_env() -> Self {
        Self::from_vars(
            ENV_KEYS
                .into_iter()
                .filter_map(|key| env::var(key).ok().map(|value| (key, value))),
        )
    }

    /// Classifies a terminal purely from `(name, value)` environment variable pairs.
    ///
    /// Unrecognized variable names are ignored, empty values are treated as unset, and later
    /// pairs override earlier ones with the same name.
    ///
    /// Precedence for [`TerminalKind`]: `TERM_PROGRAM=Apple_Terminal` >
    /// `TERM_PROGRAM=iTerm.app` / `LC_TERMINAL=iTerm2` > non-empty `WEZTERM_EXECUTABLE` >
    /// non-empty `KONSOLE_VERSION` > [`TerminalKind::Other`].
    #[must_use]
    pub fn from_vars<I, K, V>(vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        vars.into_iter()
            .fold(ParsedVars::default(), |parsed, (key, value)| {
                parsed.with_var(key.as_ref(), value.as_ref())
            })
            .classify()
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
    /// - On non-Unix platforms or when either `stdin` or `stdout` is not a TTY, stdio probing is skipped and
    ///   [`TerminalProfile::status`] is [`ProbeStatus::Unavailable`].
    #[must_use]
    pub fn probe(self, options: ProbeOptions) -> TerminalProfile {
        #[cfg(unix)]
        {
            use std::{io, os::fd::AsFd};
            self.probe_fds(options, io::stdin().as_fd(), &mut io::stdout())
        }
        #[cfg(not(unix))]
        {
            let _ = options;
            TerminalProfile::new(self)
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
    /// Run `tmux set -p allow-passthrough on` when running inside tmux. Defaults to `false`.
    pub enable_tmux_passthrough: bool,
}

impl Default for ProbeOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(200),
            query_kitty: true,
            query_sixel: true,
            enable_tmux_passthrough: false,
        }
    }
}

impl ProbeOptions {
    /// Overrides the stdio response timeout.
    #[must_use]
    pub const fn with_timeout(self, timeout: Duration) -> Self {
        Self { timeout, ..self }
    }

    /// Enables or disables the Kitty graphics query (`_Ga=q`).
    #[must_use]
    pub const fn with_query_kitty(self, query_kitty: bool) -> Self {
        Self {
            query_kitty,
            ..self
        }
    }

    /// Enables or disables the Primary Device Attributes (`CSI c`) Sixel query.
    #[must_use]
    pub const fn with_query_sixel(self, query_sixel: bool) -> Self {
        Self {
            query_sixel,
            ..self
        }
    }

    /// Enables or disables running `tmux set -p allow-passthrough on` before querying in tmux.
    #[must_use]
    pub const fn with_enable_tmux_passthrough(self, enable_tmux_passthrough: bool) -> Self {
        Self {
            enable_tmux_passthrough,
            ..self
        }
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
    /// An I/O error or EOF interrupted a probe on a terminal.
    IoError,
    /// Stdin or stdout is not a terminal, or probing is unsupported on this platform.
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
    pub const fn with_kitty(self, kitty: bool) -> Self {
        Self { kitty, ..self }
    }

    /// Sets whether Sixel graphics support was detected.
    #[must_use]
    pub const fn with_sixel(self, sixel: bool) -> Self {
        Self { sixel, ..self }
    }

    /// Sets whether environment variables hint at iTerm2 inline image support.
    #[must_use]
    pub const fn with_iterm2_hint(self, iterm2_hint: bool) -> Self {
        Self {
            iterm2_hint,
            ..self
        }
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
    /// Result of enabling tmux pane passthrough, or `None` if it was not attempted.
    pub tmux_passthrough_applied: Option<bool>,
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
            tmux_passthrough_applied: None,
        }
    }

    /// Sets the detected cell size (marking its source as [`CellSizeSource::TerminalQuery`]).
    #[must_use]
    pub const fn with_cell_size(self, cell_size: CellSize) -> Self {
        Self {
            cell_size: Some(cell_size),
            cell_size_source: Some(CellSizeSource::TerminalQuery),
            ..self
        }
    }

    /// Overrides the reported source of [`Self::cell_size`].
    #[must_use]
    pub const fn with_cell_size_source(self, source: CellSizeSource) -> Self {
        Self {
            cell_size_source: Some(source),
            ..self
        }
    }

    /// Replaces the probed graphics capability flags.
    #[must_use]
    pub const fn with_graphics(self, graphics: ProbedGraphics) -> Self {
        Self { graphics, ..self }
    }

    /// Sets the stdio probe status.
    #[must_use]
    pub const fn with_status(self, status: ProbeStatus) -> Self {
        Self { status, ..self }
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

const ENV_KEYS: [&str; 7] = [
    "TERM",
    "TERM_PROGRAM",
    "LC_TERMINAL",
    "TMUX",
    "ITERM_SESSION_ID",
    "WEZTERM_EXECUTABLE",
    "KONSOLE_VERSION",
];

/// `TERM_PROGRAM` substrings that indicate iTerm2 inline image protocol support.
const ITERM2_TERM_PROGRAMS: &[&str] = &[
    "iTerm",
    "WezTerm",
    "mintty",
    "vscode",
    "Tabby",
    "Hyper",
    "rio",
    "Bobcat",
    "WarpTerminal",
];

#[derive(Clone, Copy, Default)]
enum TermProgram {
    #[default]
    Other,
    AppleTerminal,
    ItermApp,
    Tmux,
    Iterm2Compatible,
}

impl TermProgram {
    fn parse(value: &str) -> Self {
        match value {
            "Apple_Terminal" => Self::AppleTerminal,
            "iTerm.app" => Self::ItermApp,
            "tmux" => Self::Tmux,
            _ if ITERM2_TERM_PROGRAMS
                .iter()
                .any(|needle| value.contains(needle)) =>
            {
                Self::Iterm2Compatible
            }
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Default)]
enum LcTerminal {
    #[default]
    Other,
    Iterm2,
    ItermCompatible,
}

impl LcTerminal {
    fn parse(value: &str) -> Self {
        match value {
            "iTerm2" => Self::Iterm2,
            _ if value.contains("iTerm") => Self::ItermCompatible,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ParsedVars {
    term_tmux: bool,
    term_program: TermProgram,
    lc_terminal: LcTerminal,
    tmux: bool,
    iterm_session_id: bool,
    wezterm_executable: bool,
    konsole_version: bool,
}

impl ParsedVars {
    fn with_var(self, key: &str, value: &str) -> Self {
        match key {
            "TERM" => Self {
                term_tmux: value.starts_with("tmux"),
                ..self
            },
            "TERM_PROGRAM" => Self {
                term_program: TermProgram::parse(value),
                ..self
            },
            "LC_TERMINAL" => Self {
                lc_terminal: LcTerminal::parse(value),
                ..self
            },
            "TMUX" => Self {
                tmux: !value.is_empty(),
                ..self
            },
            "ITERM_SESSION_ID" => Self {
                iterm_session_id: !value.is_empty(),
                ..self
            },
            "WEZTERM_EXECUTABLE" => Self {
                wezterm_executable: !value.is_empty(),
                ..self
            },
            "KONSOLE_VERSION" => Self {
                konsole_version: !value.is_empty(),
                ..self
            },
            _ => self,
        }
    }

    fn classify(self) -> TerminalEnv {
        let (kind, iterm2_hint) = match self {
            Self {
                term_program: TermProgram::AppleTerminal,
                ..
            } => (TerminalKind::AppleTerminal, false),
            Self {
                term_program: TermProgram::ItermApp,
                ..
            }
            | Self {
                lc_terminal: LcTerminal::Iterm2,
                ..
            } => (TerminalKind::Iterm2, true),
            Self {
                wezterm_executable: true,
                ..
            } => (TerminalKind::WezTerm, true),
            Self {
                konsole_version: true,
                ..
            } => (TerminalKind::Konsole, true),
            Self {
                iterm_session_id: true,
                ..
            }
            | Self {
                term_program: TermProgram::Iterm2Compatible,
                ..
            }
            | Self {
                lc_terminal: LcTerminal::ItermCompatible,
                ..
            } => (TerminalKind::Other, true),
            _ => (TerminalKind::Other, false),
        };
        let passthrough = match self {
            Self { tmux: true, .. }
            | Self {
                term_program: TermProgram::Tmux,
                ..
            }
            | Self {
                term_tmux: true, ..
            } => Passthrough::Tmux,
            _ => Passthrough::Direct,
        };
        TerminalEnv {
            kind,
            passthrough,
            iterm2_hint,
        }
    }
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
        let apple = TerminalEnv::from_vars([
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "Apple_Terminal"),
            ("LC_TERMINAL", "iTerm2"),
            ("ITERM_SESSION_ID", "w0t0p0"),
        ]);
        assert_eq!(apple.kind(), TerminalKind::AppleTerminal);
        assert!(!apple.passthrough().is_tmux());
        assert!(!apple.iterm2_hint());

        let iterm_tmux = TerminalEnv::from_vars([
            ("TERM", "tmux-256color"),
            ("TERM_PROGRAM", "tmux"),
            ("LC_TERMINAL", "iTerm2"),
            ("TMUX", "/tmp/tmux-501/default,1,0"),
            ("ITERM_SESSION_ID", "w0t0p0"),
        ]);
        assert_eq!(iterm_tmux.kind(), TerminalKind::Iterm2);
        assert!(iterm_tmux.passthrough().is_tmux());
        assert!(iterm_tmux.iterm2_hint());

        let wez = TerminalEnv::from_vars([
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "WezTerm"),
            ("WEZTERM_EXECUTABLE", "/usr/bin/wezterm"),
        ]);
        assert_eq!(wez.kind(), TerminalKind::WezTerm);
        assert!(wez.iterm2_hint());

        let konsole =
            TerminalEnv::from_vars([("TERM", "xterm-256color"), ("KONSOLE_VERSION", "240800")]);
        assert_eq!(konsole.kind(), TerminalKind::Konsole);
        assert!(konsole.iterm2_hint());

        let vscode = TerminalEnv::from_vars([("TERM_PROGRAM", "vscode")]);
        assert_eq!(vscode.kind(), TerminalKind::Other);
        assert!(vscode.iterm2_hint());

        let empty_vars = TerminalEnv::from_vars([
            ("TERM", "xterm-kitty"),
            ("TMUX", ""),
            ("WEZTERM_EXECUTABLE", ""),
            ("KONSOLE_VERSION", ""),
            ("ITERM_SESSION_ID", ""),
        ]);
        assert_eq!(empty_vars.kind(), TerminalKind::Other);
        assert!(!empty_vars.passthrough().is_tmux());
        assert!(!empty_vars.iterm2_hint());
    }

    #[test]
    fn synthetic_profile_builder_preserves_env_and_updates_fields() {
        let env = TerminalEnv::new(TerminalKind::Iterm2, Passthrough::Direct);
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
