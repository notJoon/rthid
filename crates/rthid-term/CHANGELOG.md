# Changelog

All notable changes to rthid-term are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- `escape` module with `Passthrough` and scoped `FrameWriter` for compile-time-safe direct and
  tmux DCS passthrough framing
- `probe` module with `CellSize`, `TerminalKind`, `TerminalEnvVars`, `TerminalEnv`,
  `ProbeOptions`, `ProbeStatus`, `CellSizeSource`, `ProbedGraphics`, `TerminalProfile`,
  `probe_terminal`, and `probe_terminal_with_options` for non-blocking `poll(2)` terminal
  capability and cell-size probing with `TIOCGWINSZ` fallback
- `ProbeStatus::IoError` for I/O failures and EOF during live probing
- `TerminalProfile::tmux_passthrough_applied` to inspect the outcome of pane configuration

### Changed

- Live probing supports macOS and Linux. Non-Unix platforms (including Windows) and redirected
  stdin or stdout return `Unavailable` before terminal I/O or tmux configuration.
- Probing serializes terminal input-mode changes and accepts the full `Duration` timeout range.
- To enable passthrough for a tmux pane, use `ProbeOptions::with_enable_tmux_passthrough(true)`.
- Use `FrameWriter::push_str` for ESC-free encoded text or `append_raw` for raw sequences
  when migrating from `FrameWriter::buffer_mut`.

## [0.1.0] - 2026-11-28

### Added

- A CPU benchmark for full-frame `ElidingBackend` output
- Terminal session that enters raw mode and the alternate screen, restores them
  on exit and on panic, and never lets buffered output land after a panic
  restore
- Frame output through a 1 MB buffer, so a full frame reaches the terminal in a
  few writes
- `synchronized_draw` for synchronized frame updates on terminals that support it,
  returning the closure's successful value when it does not borrow the terminal
- `ElidingBackend`, which sends only the foreground or background color that
  changed and skips the foreground of plain spaces
- `ElidingBackend::writer` and `writer_mut` for access to the output writer, and
  `Debug` when the writer supports it
- `ElidingBackend` parks the hidden cursor at the start of the last row after
  each frame instead of leaving it on the last cell the frame wrote
- `ElidingBackend` moves the cursor explicitly after a cell whose symbol holds
  escape sequences, such as an inline image, instead of assuming where the
  terminal left it
- `ElidingBackend` clears the whole screen one line at a time instead of with
  erase-display, which some terminals, like iTerm2, copy into the shell's
  scrollback
- `SessionOptions` and `run_terminal_with_options` for session-owned mouse capture
  and bracketed paste, with current and future fields defaulting to off
- Copyable quick-start and input-mode examples, compiled as documentation tests
- Run functions return initialization, final flush and cleanup errors, preserving
  an application error when multiple operations fail
- Setup errors identify the failed step and preserve the original `io::ErrorKind`
- Run functions accept successful closure return values beyond `()`
- Reject nested or concurrent sessions with `io::ErrorKind::AlreadyExists`
- Install one panic hook that only restores the active session on its owning
  thread and remains inactive outside sessions
