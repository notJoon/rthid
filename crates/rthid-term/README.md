# rthid-term

Terminal session and frame output for ratatui apps that redraw much of the screen
every frame.

## Quick start

This crate is not published to crates.io. Add a path dependency to your app's
`Cargo.toml`, adjusting the path to your checkout:

```toml
[dependencies]
ratatui = "0.30.2"
rthid-term = { path = "../rthid/crates/rthid-term" }
```

Put this in `src/main.rs`, then run `cargo run` in an interactive terminal:

```rust,no_run
use ratatui::crossterm::event;
use rthid_term::{run_terminal, synchronized_draw};

fn main() -> std::io::Result<()> {
    run_terminal(|terminal| loop {
        synchronized_draw(terminal, |terminal| {
            terminal.draw(|frame| {
                frame.render_widget("Hello! Press any key to quit.", frame.area());
            }).map(|_| ())
        })?;
        if event::read()?.is_key_press() {
            return Ok(());
        }
    })
}
```

No app type or event loop trait is required. The closure receives a normal
ratatui `Terminal`, so existing widgets and rendering code work unchanged.

## Why

Apps that repaint many colored cells per frame, such as image previews,
animations or panning views, are often bound by how fast the terminal emulator
takes in output rather than by rendering. In one profile, most of the main thread
waited in write(2) while rendering took under 1 percent. Stdout's line buffer
makes this worse: a frame contains no newlines, so it leaves in many small writes.

## What it does

- **Buffered frames.** `run_terminal` hands the closure a `BufferedTerminal` that
  writes through a 1 MB `BufWriter`, so a full frame takes a few writes instead
  of hundreds. This cuts syscalls and encode time, but it does not raise the frame
  rate when the terminal's intake is the limit.
- **Fewer color escapes.** `ElidingBackend` sends only changed color channels and
  skips foreground changes for spaces without reverse, underline or strikeout,
  reducing the bytes the terminal must process while preserving visible output.
- **Synchronized updates.** `synchronized_draw` wraps one frame in a synchronized
  update (mode 2026) and flushes it, so supporting terminals paint whole frames.
  Other terminals ignore the sequences. It returns the closure's successful value.
- **Session setup and restore.** `run_terminal` enters raw mode and the alternate
  screen and restores them afterwards. Initialization failures return an error.
- **Optional input modes.** `SessionOptions` opts into mouse capture and bracketed
  paste. The session enables and disables them, including cleanup on failure.
- **Terminal probing and escape framing.** The [`probe`] module inspects
  environment hints, optionally enables tmux passthrough, and queries cell size
  and inline graphics capabilities over stdio using `poll(2)` with a bounded
  timeout. The [`escape`] module frames direct or tmux-wrapped escape sequences
  through a scoped `FrameWriter`.

## Mouse capture and bracketed paste

Both modes and any future fields default to off. Use `run_terminal_with_options` when your app
handles mouse or paste events:

```rust,no_run
use ratatui::crossterm::event;
use rthid_term::{SessionOptions, run_terminal_with_options, synchronized_draw};

fn main() -> std::io::Result<()> {
    let options = SessionOptions {
        mouse_capture: true,
        bracketed_paste: true,
        ..SessionOptions::default()
    };
    run_terminal_with_options(options, |terminal| loop {
        synchronized_draw(terminal, |terminal| {
            terminal.draw(|frame| {
                frame.render_widget("Mouse and paste enabled. Press any key to quit.", frame.area());
            }).map(|_| ())
        })?;
        match event::read()? {
            event::Event::Key(key) if key.is_press() => return Ok(()),
            event::Event::Mouse(_mouse) => { /* Update your app here. */ }
            event::Event::Paste(_text) => { /* Update your app here. */ }
            _ => {}
        }
    })
}
```

Do not enable these modes separately or manage their cleanup guards yourself.
For custom writers or viewports, construct `Terminal<ElidingBackend<W>>` directly
and keep using `synchronized_draw`; terminal session setup is then your responsibility.
Use `writer()` or `writer_mut()` on the backend to inspect or access the output writer.
The backend implements `Debug` when its writer does.

The value returned by `synchronized_draw` cannot borrow the terminal because ending
the update requires mutable access to the backend. `Terminal::draw` returns a borrowed
`CompletedFrame`, so the examples discard it with `.map(|_| ())` inside the closure.

## Terminal probing and escape framing

Use `rthid_term::probe` to inspect terminal identity, character cell geometry, and inline graphics
capabilities, and `rthid_term::escape` to frame raw escape sequences for direct terminals or tmux:

```rust,no_run
use std::time::Duration;
use rthid_term::probe::{ProbeOptions, probe_terminal, probe_terminal_with_options};

// Default 200 ms probe:
let profile = probe_terminal();
println!("status={:?} cell={:?}", profile.status, profile.cell_size);

// Custom timeout and query flags:
let custom = probe_terminal_with_options(
    ProbeOptions::default()
        .with_timeout(Duration::from_millis(100))
        .with_query_sixel(false)
        .with_enable_tmux_passthrough(true),
);
println!("kitty={}", custom.graphics.kitty);
```

Live probing is supported on macOS and Linux. With a redirected stdin or stdout, or on non-Unix
platforms including Windows, it returns `ProbeStatus::Unavailable` before any terminal or tmux
changes. Concurrent calls take turns querying the terminal. Each query temporarily clears
`ICANON` and `ECHO`, writes to stdout, consumes stdin bytes received during the query, and
restores the original input mode. Start your input reader after probing.

`ProbeStatus::TimedOut` indicates the response deadline expired. Partial replies are available
in the profile. `ProbeStatus::IoError` indicates an I/O failure or EOF. If the cell-size query
gets no reply, the probe also checks `TIOCGWINSZ` on stdout.

Pane configuration is opt-in. With `with_enable_tmux_passthrough(true)` inside tmux, the probe
runs `tmux set -p allow-passthrough on`. The profile's `tmux_passthrough_applied` is
`Some(true)` on success, `Some(false)` on failure, and `None` when no command was attempted.

To frame escape sequences safely for both direct terminals and tmux passthrough:

```rust
use std::fmt::Write as _;
use rthid_term::escape::Passthrough;

let mut seq = String::new();
Passthrough::Tmux.write_framed(&mut seq, |frame| {
    let esc = frame.esc();
    let _ = write!(frame, "{esc}_Ga=d,d=I,i=1{esc}\\");
});
assert_eq!(seq, "\x1bPtmux;\x1b\x1b_Ga=d,d=I,i=1\x1b\x1b\\\x1b\\");
```

## Results and session ownership

Both run functions return the closure's successful value in `std::io::Result<T>`.
Initialization, final flush and cleanup failures also return `io::Error`. If more
than one operation fails, the application error takes precedence, then the flush
error, then the cleanup error. Cleanup is attempted even after an earlier error.
Closures use `io::Error`; convert application-specific errors at this seam if needed.
Setup errors name the failed step and preserve the original `io::ErrorKind`.

Only one session can run at a time in a process. Nested or concurrent calls return
`io::ErrorKind::AlreadyExists`; they do not take over another session's terminal.

The crate installs a process-wide panic hook once. It restores the terminal only
for a panic on the active session's owning thread and is inactive outside that
session. If you install a hook afterwards, call the previous hook to retain this
cleanup. Other threads' panics continue through the previous hook without ending
the session.

Catch panics outside the session. On panic, its buffered terminal is leaked so
pending output cannot arrive after restoration. If a panic is caught inside the
closure, the session returns an error when the closure finishes; its terminal
must no longer be used.

See the crate docs (`cargo doc -p rthid-term --open`) for the API.
