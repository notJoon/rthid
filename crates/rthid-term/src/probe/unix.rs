//! Unix terminal probing for inline graphics support and character cell size.
//!
//! Both file descriptors must be terminals. A process-wide lock serializes queries
//! from the point where the probe saves the input mode until it restores that mode.
//! While waiting for replies, the probe also consumes unrelated input such as keystrokes.
//! If the terminal omits the cell size, the probe checks the output descriptor with `TIOCGWINSZ`.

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

fn enable_tmux_passthrough() -> bool {
    Command::new("tmux")
        .args(["set", "-p", "allow-passthrough", "on"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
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
            self.step(byte);
        }
    }

    fn step(&mut self, byte: u8) {
        match (self.state, byte) {
            (ParseState::Ground, 0x1b) => self.state = ParseState::Esc,
            (ParseState::Ground, _) => {}

            (ParseState::Esc, b'[') => self.enter(ParseState::Csi),
            (ParseState::Esc, b'_') => self.enter(ParseState::Apc),
            (ParseState::Esc, 0x1b) => {}
            (ParseState::Esc, _) => self.state = ParseState::Ground,

            (ParseState::Csi, 0x40..=0x7E) => {
                self.apply_csi(char::from(byte));
                self.enter(ParseState::Ground);
            }
            (ParseState::Csi, 0x1b) => self.enter(ParseState::Esc),
            (ParseState::Csi, _) => self.push_buf(byte),

            (ParseState::Apc, 0x1b) => self.state = ParseState::ApcEsc,
            (ParseState::Apc, 0x07) => {
                self.apply_apc();
                self.enter(ParseState::Ground);
            }
            (ParseState::Apc, _) => self.push_buf(byte),

            (ParseState::ApcEsc, b'\\') => {
                self.apply_apc();
                self.enter(ParseState::Ground);
            }
            (ParseState::ApcEsc, b'[') => self.enter(ParseState::Csi),
            (ParseState::ApcEsc, b'_') => self.enter(ParseState::Apc),
            (ParseState::ApcEsc, 0x1b) => self.enter(ParseState::Esc),
            (ParseState::ApcEsc, _) => self.enter(ParseState::Ground),
        }
    }

    fn enter(&mut self, state: ParseState) {
        self.buf.clear();
        self.state = state;
    }

    fn push_buf(&mut self, byte: u8) {
        if self.buf.len() < 128 {
            self.buf.push(char::from(byte));
        }
    }

    fn apply_csi(&mut self, final_byte: char) {
        match final_byte {
            // Device Status Report: `ESC [ 0 n` or `ESC [ 3 n`
            'n' if matches!(self.buf.as_str(), "0" | "3") => self.replies.done = true,
            // Primary Device Attributes: `ESC [ ? ... ; 4 ; ... c`
            'c' if is_sixel_da1(&self.buf) => self.replies.sixel = true,
            // Cell size report: `ESC [ 6 ; <height> ; <width> t`
            't' => {
                if let Some(size) = parse_csi_cell_size(&self.buf) {
                    self.replies.cell_size = Some(size);
                }
            }
            _ => {}
        }
    }

    fn apply_apc(&mut self) {
        if is_kitty_ok(&self.buf) {
            self.replies.kitty = true;
        }
    }
}

fn is_sixel_da1(buf: &str) -> bool {
    buf.strip_prefix('?')
        .is_some_and(|params| params.split(';').any(|param| param == "4"))
}

fn parse_csi_cell_size(buf: &str) -> Option<CellSize> {
    let mut parts = buf.split(';');
    let ("6", Some(h), Some(w), None) = (parts.next()?, parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    CellSize::new(w.parse().ok()?, h.parse().ok()?)
}

fn is_kitty_ok(buf: &str) -> bool {
    // Kitty query response: `Gi=31;OK`
    buf.strip_prefix('G')
        .and_then(|rest| rest.split_once(';'))
        .is_some_and(|(params, status)| status == "OK" && params.split(',').any(|p| p == "i=31"))
}

struct RawProbeGuard {
    fd: libc::c_int,
    original: libc::termios,
}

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

impl Drop for RawProbeGuard {
    fn drop(&mut self) {
        // SAFETY: restores the original termios saved in `enter`.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PollOutcome {
    Ready,
    TimedOut,
}

fn poll_readable(fd: libc::c_int, deadline: Option<Instant>) -> io::Result<PollOutcome> {
    loop {
        let mut wait_ms = i32::MAX;
        if let Some(deadline) = deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(PollOutcome::TimedOut);
            }
            wait_ms = remaining
                .as_nanos()
                .div_ceil(1_000_000)
                .min(i32::MAX as u128) as i32;
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd points to one valid pollfd.
        if unsafe { libc::poll(&mut pfd, 1, wait_ms) } < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if pfd.revents & libc::POLLIN != 0 {
            return Ok(PollOutcome::Ready);
        }
        // A capped poll can expire before the requested deadline.
    }
}

fn query_fds(
    input: BorrowedFd<'_>,
    output: &mut impl Write,
    query: &str,
    timeout: Duration,
) -> io::Result<ParsedReplies> {
    static PROBE_LOCK: Mutex<()> = Mutex::new(());
    let _lock = PROBE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fd = input.as_raw_fd();
    let _guard = RawProbeGuard::enter(fd)?;
    output.write_all(query.as_bytes())?;
    output.flush()?;

    let deadline = Instant::now().checked_add(timeout);
    let mut parser = ResponseParser::new();
    let mut buf = [0u8; 256];
    while !parser.replies.done && poll_readable(fd, deadline)? == PollOutcome::Ready {
        // SAFETY: input remains open and buf has room for buf.len() bytes.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        parser.feed(&buf[..n as usize]);
    }
    Ok(parser.replies)
}

fn winsize_cell_size(output: BorrowedFd<'_>) -> Option<CellSize> {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `TIOCGWINSZ` writes a `libc::winsize` struct to `&mut ws`.
    let rc = unsafe { libc::ioctl(output.as_raw_fd(), libc::TIOCGWINSZ, &mut ws) };
    if rc != 0 || ws.ws_col == 0 || ws.ws_row == 0 || ws.ws_xpixel == 0 || ws.ws_ypixel == 0 {
        return None;
    }
    CellSize::new(ws.ws_xpixel / ws.ws_col, ws.ws_ypixel / ws.ws_row)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

#[cfg(test)]
mod pty_tests {
    use super::*;
    use crate::probe::TerminalEnvVars;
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
        TerminalEnv::from_vars(TerminalEnvVars::default())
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
        let profile = TerminalEnv::from_vars(TerminalEnvVars::default().term_program("tmux"))
            .probe_fds(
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
