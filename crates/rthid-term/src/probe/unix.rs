//! Unix terminal probing for inline graphics support and character cell size.
//!
//! This module separates terminal probing into two layers:
//!
//! - **Pure reply state machine** ([`ResponseParser`], [`ParseState`], [`Payload`]): an
//!   allocation-free byte transducer that decodes Kitty APC, Primary Device Attributes (Sixel),
//!   `CSI 16 t` cell geometry, and the trailing `CSI 5 n` Device Status Report sentinel across
//!   arbitrary `read(2)` chunk boundaries.
//! - **Serialized TTY I/O shell** ([`TerminalEnv::probe_fds`], [`query_fds`], [`RawProbeGuard`]):
//!   verifies both descriptors are terminals before producing any side effects, serializes
//!   `termios` changes behind a process-wide lock, bounds waiting via `poll(2)` without mutating
//!   file status flags (`O_NONBLOCK`), and falls back to `TIOCGWINSZ` when `CSI 16 t` is omitted.

use std::{
    fmt::Write as _,
    io::{self, IsTerminal, Write},
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use super::{
    CellSize, CellSizeSource, Passthrough, ProbeOptions, ProbeStatus, ProbedGraphics, TerminalEnv,
    TerminalProfile,
};

impl TerminalEnv {
    /// Probes terminal capabilities and cell geometry over `input` and `output`.
    ///
    /// # Behavior and side effects
    ///
    /// - If either `input` or `output` is not a TTY, returns [`TerminalProfile::new`]
    ///   immediately with [`ProbeStatus::Unavailable`] and `tmux_passthrough_applied: None`,
    ///   skipping `tmux` subprocess execution and `termios` changes.
    /// - When [`Passthrough::Tmux`] is active and [`ProbeOptions::enable_tmux_passthrough`] is
    ///   `true`, runs `tmux set -p allow-passthrough on` and records its exit status in
    ///   [`TerminalProfile::tmux_passthrough_applied`].
    /// - Acquires a process-wide mutex, temporarily disables `ICANON` and `ECHO` on `input`,
    ///   writes the framed query to `output`, and reads `input` until the DSR sentinel arrives,
    ///   `options.timeout` expires, or an I/O error / EOF occurs. Unrelated input bytes arriving
    ///   on `input` during this window are consumed and discarded.
    /// - Preserves partial replies when [`ProbeStatus::TimedOut`] occurs, resets probed graphics
    ///   replies on [`ProbeStatus::IoError`], and falls back to `TIOCGWINSZ` on `output` whenever
    ///   no `CSI 16 t` cell size was received.
    pub(super) fn probe_fds(
        self,
        options: ProbeOptions,
        input: BorrowedFd<'_>,
        output: &mut (impl AsFd + Write),
    ) -> TerminalProfile {
        if !input.is_terminal() || !output.as_fd().is_terminal() {
            return TerminalProfile::new(self);
        }
        let tmux_passthrough_applied = (self.passthrough.is_tmux()
            && options.enable_tmux_passthrough)
            .then(enable_tmux_passthrough);
        let query = build_query(self.passthrough, options);
        let (parsed, status) = match query_fds(input, output, &query, options.timeout) {
            Ok(replies) if replies.done => (replies, ProbeStatus::Completed),
            Ok(replies) => (replies, ProbeStatus::TimedOut),
            Err(_) => (ParsedReplies::default(), ProbeStatus::IoError),
        };
        let (cell_size, cell_size_source) = parsed
            .cell_size
            .map(|size| (size, CellSizeSource::TerminalQuery))
            .or_else(|| winsize_cell_size(output.as_fd()).map(|size| (size, CellSizeSource::IoCtl)))
            .unzip();
        TerminalProfile {
            tmux_passthrough_applied,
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

/// Enables pane-level escape passthrough in `tmux` with detached stdio, returning `true` when
/// `tmux` exits successfully.
fn enable_tmux_passthrough() -> bool {
    Command::new("tmux")
        .args(["set", "-p", "allow-passthrough", "on"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Builds the combined capability and cell-size escape query framed for `passthrough`.
///
/// Query order matters: optional Kitty (`a=q` on a 1x1 dummy RGB pixel with `i=31`, which asks for
/// an `OK` reply without creating a visible placement) and DA1 Sixel (`CSI c`) queries precede
/// cell geometry (`CSI 16 t`), and Device Status Report (`CSI 5 n`) is always emitted last.
/// Because terminals process control sequences in order, receiving the DSR reply (`CSI 0 n` or
/// `CSI 3 n`) indicates all preceding supported queries have already been answered, allowing the
/// probe to finish without waiting out the full timeout when unsupported queries are ignored.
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

/// Maximum parameter/body bytes retained for a single CSI or APC reply sequence.
const MAX_PAYLOAD: usize = 128;

/// Fixed-capacity stack buffer holding the parameter bytes of one in-flight CSI or APC sequence.
///
/// Only states that accumulate parameters own a `Payload`, so transitioning back to
/// [`ParseState::Ground`] or [`ParseState::Esc`] discards previous bytes by construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Payload {
    bytes: [u8; MAX_PAYLOAD],
    len: u8,
}

impl Default for Payload {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_PAYLOAD],
            len: 0,
        }
    }
}

impl Payload {
    /// Returns a copy with `byte` appended, or `self` unchanged once [`MAX_PAYLOAD`] is reached
    /// so noisy or oversized sequences remain bounded on the stack.
    fn push(self, byte: u8) -> Self {
        let idx = usize::from(self.len);
        if MAX_PAYLOAD <= idx {
            return self;
        }

        let mut bytes = self.bytes;
        bytes[idx] = byte;
        Self {
            bytes,
            len: self.len + 1,
        }
    }

    /// Borrows the accumulated bytes written so far.
    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

/// Decoded terminal reply event emitted when one CSI or APC sequence completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    /// Kitty graphics query (`i=31`) answered `OK`.
    Kitty,
    /// Primary Device Attributes (`DA1`) included Sixel capability code `4`.
    Sixel,
    /// Character cell dimensions in pixels reported via `CSI 6 ; <height> ; <width> t`.
    CellSize(CellSize),
    /// Trailing Device Status Report (`CSI 0 n` or `CSI 3 n`) marking the end of the probe.
    Done,
}

/// Aggregated probe observations folded across all [`Reply`] events seen so far.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct ParsedReplies {
    kitty: bool,
    sixel: bool,
    cell_size: Option<CellSize>,
    done: bool,
}

impl ParsedReplies {
    /// Incorporates one decoded `reply` into the accumulated snapshot.
    fn with_reply(self, reply: Reply) -> Self {
        match reply {
            Reply::Kitty => Self {
                kitty: true,
                ..self
            },
            Reply::Sixel => Self {
                sixel: true,
                ..self
            },
            Reply::CellSize(size) => Self {
                cell_size: Some(size),
                ..self
            },
            Reply::Done => Self { done: true, ..self },
        }
    }
}

/// Control-sequence framing state for terminal probe replies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ParseState {
    /// Outside any escape sequence; non-`ESC` bytes (such as user keystrokes) are ignored.
    #[default]
    Ground,
    /// Saw `ESC` (`0x1b`); waiting for `[` (CSI) or `_` (APC).
    Esc,
    /// Accumulating CSI parameter/intermediate bytes until a final byte in `0x40..=0x7E`.
    Csi(Payload),
    /// Accumulating APC body bytes until `BEL` (`0x07`) or String Terminator (`ESC \`).
    Apc(Payload),
    /// Saw `ESC` inside an APC body; `\` completes the APC while `[` or `_` starts a new sequence.
    ApcEsc(Payload),
}

impl ParseState {
    /// Advances the state machine by one `byte`, returning the next state and any completed
    /// [`Reply`].
    fn step(self, byte: u8) -> (Self, Option<Reply>) {
        match (self, byte) {
            // Inside APC, `ESC` may introduce `ESC \` (ST), so keep the accumulated payload.
            // Everywhere else, `ESC` aborts any partial sequence and begins a fresh escape.
            (Self::Apc(payload), 0x1b) => (Self::ApcEsc(payload), None),
            (_, 0x1b) => (Self::Esc, None),

            (Self::Esc | Self::ApcEsc(_), b'[') => (Self::Csi(Payload::default()), None),
            (Self::Esc | Self::ApcEsc(_), b'_') => (Self::Apc(Payload::default()), None),

            // ECMA-48 CSI final byte (`0x40..=0x7E`) terminates the sequence.
            (Self::Csi(payload), 0x40..=0x7E) => {
                (Self::Ground, decode_csi(payload.as_bytes(), byte))
            }
            (Self::Csi(payload), _) => (Self::Csi(payload.push(byte)), None),

            // APC terminates on either 7-bit `BEL` (`0x07`) or 7-bit `ST` (`ESC \`).
            (Self::Apc(payload), 0x07) | (Self::ApcEsc(payload), b'\\') => {
                (Self::Ground, decode_apc(payload.as_bytes()))
            }
            (Self::Apc(payload), _) => (Self::Apc(payload.push(byte)), None),

            (Self::Ground | Self::Esc | Self::ApcEsc(_), _) => (Self::Ground, None),
        }
    }
}

/// Pure incremental parser for Kitty APC, DA1 Sixel, `CSI 16 t`, and `CSI 5 n` replies.
#[derive(Clone, Copy, Default)]
struct ResponseParser {
    state: ParseState,
    replies: ParsedReplies,
}

impl ResponseParser {
    /// Folds a slice of raw terminal input bytes into the parser, returning the updated value.
    fn feed(self, bytes: &[u8]) -> Self {
        bytes.iter().copied().fold(self, Self::step)
    }

    /// Processes a single byte through [`ParseState::step`] and records any emitted [`Reply`].
    fn step(self, byte: u8) -> Self {
        let (state, reply) = self.state.step(byte);
        Self {
            state,
            replies: reply.map_or(self.replies, |reply| self.replies.with_reply(reply)),
        }
    }
}

/// Decodes a completed CSI sequence (`ESC [ <params> <final_byte>`), ignoring unrelated CSI input.
fn decode_csi(params: &[u8], final_byte: u8) -> Option<Reply> {
    match (final_byte, params) {
        // Device Status Report: `ESC [ 0 n` (ready) or `ESC [ 3 n` (malfunction; still answered).
        (b'n', b"0" | b"3") => Some(Reply::Done),
        // Primary Device Attributes: `ESC [ ? ... ; 4 ; ... c` where `4` indicates Sixel.
        (b'c', [b'?', rest @ ..]) if rest.split(|&b| b == b';').any(|param| param == b"4") => {
            Some(Reply::Sixel)
        }
        // Cell size report: `ESC [ 6 ; <height> ; <width> t`.
        (b't', _) => parse_csi_cell_size(params).map(Reply::CellSize),
        _ => None,
    }
}

/// Parses `6;<height>;<width>` from a `CSI 16 t` reply into `(width, height)` [`CellSize`],
/// returning `None` on malformed fields or zero dimensions.
fn parse_csi_cell_size(params: &[u8]) -> Option<CellSize> {
    let (height, width) = std::str::from_utf8(params)
        .ok()?
        .strip_prefix("6;")?
        .split_once(';')?;
    // `CSI 6 ; H ; W t` reports height first, whereas `CellSize::new` takes `(width, height)`.
    CellSize::new(width.parse().ok()?, height.parse().ok()?)
}

/// Decodes a completed APC payload (`ESC _ <payload> ST`), matching Kitty's `Gi=31;OK` reply while
/// ignoring error replies (such as `EINVAL`) or unrelated APC messages.
fn decode_apc(payload: &[u8]) -> Option<Reply> {
    let (params, "OK") = std::str::from_utf8(payload)
        .ok()?
        .strip_prefix('G')?
        .split_once(';')?
    else {
        return None;
    };
    params
        .split(',')
        .any(|param| param == "i=31")
        .then_some(Reply::Kitty)
}

/// RAII guard that suppresses canonical buffering (`ICANON`) and input echo (`ECHO`) on a TTY
/// descriptor and restores the original `termios` attributes on drop.
///
/// File status flags such as `O_NONBLOCK` are intentionally left untouched because stdio file
/// descriptions are often shared with parent or sibling processes; non-blocking waits are driven
/// by `poll(2)` instead.
struct RawProbeGuard {
    fd: libc::c_int,
    original: libc::termios,
}

impl RawProbeGuard {
    /// Saves `fd`'s current `termios` and applies `!(ICANON | ECHO)` after draining pending output
    /// (`TCSADRAIN`).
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

impl Drop for RawProbeGuard {
    fn drop(&mut self) {
        // SAFETY: restores the original termios saved in `enter` immediately (`TCSANOW`).
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

/// Result of waiting for `POLLIN` on the terminal input descriptor.
#[derive(Debug, PartialEq, Eq)]
enum PollOutcome {
    /// At least one `read(2)` call can proceed without blocking.
    Ready,
    /// The probe deadline expired before input arrived.
    TimedOut,
}

/// Remaining `poll(2)` wait in milliseconds, or `None` once `deadline` has passed.
///
/// Sub-millisecond remainders round up (`div_ceil`) so `poll(2)` never busy-spins with a `0 ms`
/// timeout while time remains, and large durations clamp to `i32::MAX` (~24.8 days) per call.
fn poll_timeout_ms(deadline: Option<Instant>, now: Instant) -> Option<i32> {
    let Some(deadline) = deadline else {
        return Some(i32::MAX);
    };

    let ms = deadline
        .saturating_duration_since(now)
        .as_nanos()
        .div_ceil(1_000_000);

    (ms > 0).then(|| i32::try_from(ms).unwrap_or(i32::MAX))
}

const ERROR_EVENTS: libc::c_short = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;

/// Waits until `fd` is readable or `deadline` expires, retrying `EINTR` and reporting hangup or
/// descriptor errors (`POLLERR | POLLHUP | POLLNVAL`) as [`io::ErrorKind::BrokenPipe`].
fn poll_readable(fd: libc::c_int, deadline: Option<Instant>) -> io::Result<PollOutcome> {
    loop {
        let Some(wait_ms) = poll_timeout_ms(deadline, Instant::now()) else {
            return Ok(PollOutcome::TimedOut);
        };
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };

        // SAFETY: pfd points to one valid pollfd.
        if unsafe { libc::poll(&mut pfd, 1, wait_ms) } < 0 {
            let err = io::Error::last_os_error();
            match err.kind() {
                io::ErrorKind::Interrupted => continue,
                _ => return Err(err),
            }
        }

        if pfd.revents & ERROR_EVENTS != 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }

        if pfd.revents & libc::POLLIN != 0 {
            return Ok(PollOutcome::Ready);
        }

        // No events.
        //
        // either `deadline` expired or capped `i32::MAX` slice ran out.
        // loop back so `pool_timeout_ms` decides which.
    }
}

/// Polls `fd` against `deadline` and reads one available chunk into `buf`.
///
/// Returns `Ok(None)` on timeout and `Err(UnexpectedEof)` if `read(2)` returns `0`. Retrying
/// `EINTR` loops back through [`poll_readable`] so an interrupted `read(2)` on a blocking TTY
/// descriptor still honors `deadline`.
fn read_ready_chunk(
    fd: libc::c_int,
    deadline: Option<Instant>,
    buf: &mut [u8],
) -> io::Result<Option<&[u8]>> {
    loop {
        if poll_readable(fd, deadline)? == PollOutcome::TimedOut {
            return Ok(None);
        }
        // SAFETY: `fd` remains open and `buf` has room for `buf.len()` bytes.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        match usize::try_from(n) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => return Ok(Some(&buf[..n])),
            Err(_) => {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(err);
                }
            }
        }
    }
}

/// Serializes `termios` setup across threads, sends `query` to `output`, and folds incoming reply
/// chunks from `input` until the DSR sentinel arrives or `timeout` elapses.
fn query_fds(
    input: BorrowedFd<'_>,
    output: &mut impl Write,
    query: &str,
    timeout: Duration,
) -> io::Result<ParsedReplies> {
    static PROBE_LOCK: Mutex<()> = Mutex::new(());
    // Recover across poison so a panic during an earlier probe never permanently blocks probing.
    let _lock = PROBE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fd = input.as_raw_fd();
    let _guard = RawProbeGuard::enter(fd)?;
    output.write_all(query.as_bytes())?;
    output.flush()?;

    // `checked_add` yields `None` for huge timeouts such as `Duration::MAX`, treated as unbounded.
    let deadline = Instant::now().checked_add(timeout);
    let mut parser = ResponseParser::default();
    let mut buf = [0u8; 256];
    while !parser.replies.done {
        let Some(chunk) = read_ready_chunk(fd, deadline, &mut buf)? else {
            break;
        };
        parser = parser.feed(chunk);
    }
    Ok(parser.replies)
}

/// Fallback cell-size lookup via `TIOCGWINSZ`, dividing window pixel dimensions by grid columns
/// and rows. Returns `None` if `ioctl(2)` fails or the terminal leaves pixel or cell counts at 0.
fn winsize_cell_size(output: BorrowedFd<'_>) -> Option<CellSize> {
    let mut ws = libc::winsize::default();

    // SAFETY: `TIOCGWINSZ` writes a `libc::winsize` struct to `&mut ws`.
    let rc = unsafe { libc::ioctl(output.as_raw_fd(), libc::TIOCGWINSZ, &mut ws) };
    if rc != 0 {
        return None;
    }

    CellSize::new(
        ws.ws_xpixel.checked_div(ws.ws_col)?,
        ws.ws_ypixel.checked_div(ws.ws_row)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_parser_extracts_kitty_sixel_cell_size_and_done() {
        let stream = b"\x1b_Gi=31;OK\x1b\\\x1b[?62;1;4;22c\x1b[6;18;9t\x1b[0n";
        // Feed one byte at a time to exercise incremental transitions.
        let parser = stream
            .iter()
            .fold(ResponseParser::default(), |parser, byte| {
                parser.feed(std::slice::from_ref(byte))
            });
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
        let parser = ResponseParser::default()
            .feed(b"\x1b_Gi=31;EINVAL:bad\x1b\\\x1b[?62;1;14;22c\x1b[6;0;10t\x1b[0n");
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
}

#[cfg(test)]
mod pty_tests {
    use super::*;
    use crate::probe::TerminalKind;
    use std::{fs::File, io::Read, os::fd::FromRawFd, ptr, thread};

    fn open_pty() -> (File, File) {
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: openpty initializes both fds on success. Null selects default PTY settings.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert_eq!(rc, 0, "{}", io::Error::last_os_error());
        // SAFETY: each new descriptor is transferred to one owning File.
        unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) }
    }

    fn input_modes(slave: &File) -> libc::tcflag_t {
        let mut attrs = std::mem::MaybeUninit::uninit();
        // SAFETY: tcgetattr initializes attrs on success for this open PTY.
        assert_eq!(
            unsafe { libc::tcgetattr(slave.as_raw_fd(), attrs.as_mut_ptr()) },
            0
        );
        unsafe { attrs.assume_init() }.c_lflag & (libc::ICANON | libc::ECHO)
    }

    fn probe(mut slave: &File, timeout: Duration) -> ProbeStatus {
        TerminalEnv::default()
            .probe_fds(
                ProbeOptions::default().with_timeout(timeout),
                slave.as_fd(),
                &mut slave,
            )
            .status
    }

    fn receive_query(master: &mut File) {
        let deadline = Instant::now().checked_add(Duration::from_secs(5));
        let query = build_query(Passthrough::Direct, ProbeOptions::default());
        for expected in query.bytes() {
            assert_eq!(
                poll_readable(master.as_raw_fd(), deadline).unwrap(),
                PollOutcome::Ready
            );
            let mut byte = [0];
            master.read_exact(&mut byte).unwrap();
            assert_eq!(byte[0], expected);
        }
    }

    #[test]
    fn concurrent_probes_restore_input_modes() {
        let (mut master, slave) = open_pty();
        let initial = input_modes(&slave);
        assert_eq!(initial, libc::ICANON | libc::ECHO);
        thread::scope(|scope| {
            let first = scope.spawn(|| probe(&slave, Duration::from_millis(100)));
            receive_query(&mut master);
            let second = scope.spawn(|| probe(&slave, Duration::from_millis(200)));
            receive_query(&mut master);
            assert_eq!(first.join().unwrap(), ProbeStatus::TimedOut);
            assert_eq!(second.join().unwrap(), ProbeStatus::TimedOut);
        });
        assert_eq!(input_modes(&slave), initial);
    }

    #[test]
    fn redirected_output_skips_query_and_tmux_setup() {
        let (_master, slave) = open_pty();
        let initial = input_modes(&slave);
        let (mut reader, mut writer) = io::pipe().unwrap();
        let profile = TerminalEnv::new(TerminalKind::Other, Passthrough::Tmux).probe_fds(
            ProbeOptions::default().with_enable_tmux_passthrough(true),
            slave.as_fd(),
            &mut writer,
        );
        assert_eq!(profile.status, ProbeStatus::Unavailable);
        assert_eq!(profile.tmux_passthrough_applied, None);
        assert_eq!(input_modes(&slave), initial);
        drop(writer);
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn disconnected_master_reports_io_error() {
        let (mut master, slave) = open_pty();
        thread::scope(|scope| {
            let result = scope.spawn(|| probe(&slave, Duration::from_secs(5)));
            receive_query(&mut master);
            drop(master);
            assert_eq!(result.join().unwrap(), ProbeStatus::IoError);
        });
    }

    #[test]
    fn maximum_timeout_accepts_terminal_reply() {
        let (master, slave) = open_pty();
        thread::scope(|scope| {
            let mut master = master;
            let (sender, receiver) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let _ = sender.send(probe(&slave, Duration::MAX));
            });
            receive_query(&mut master);
            master.write_all(b"\x1b[0n").unwrap();
            let result = receiver.recv_timeout(Duration::from_secs(5));
            drop(master);
            assert_eq!(result, Ok(ProbeStatus::Completed));
        });
    }
}
