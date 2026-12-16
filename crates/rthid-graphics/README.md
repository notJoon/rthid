# rthid-graphics

Draw an RGBA image into a ratatui buffer with Kitty, iTerm2 or Sixel.

Call `detect` before the first frame and before starting an input reader. Input that arrives
during the probe can be consumed even in raw mode. On macOS and Linux, detection requires both
stdin and stdout to be terminals. It enables `allow-passthrough` for the current tmux pane and
waits up to 200 ms for query replies. It returns `None` when no protocol is usable or on
non-Unix platforms, including Windows.
For custom probe timeouts, flags, or synthetic test profiles, probe via `rthid_term::probe` and
pass the resulting `TerminalProfile` to `Graphics::from_profile`.

## Caller contract

- Create one `Graphics` per process, since all instances share a pinned Kitty image id.
- Drop it before leaving the alternate screen so the Kitty image gets deleted.
- Call exactly one of `show` or `hide` every frame, or stale iTerm2 and Sixel images remain.
- Draw the other cells in the target first and size the target with `cell_aspect`.
- Change the key whenever the pixels change.
- After a cell whose symbol holds escape sequences, the backend must move the cursor explicitly
  (`rthid_term::ElidingBackend` handles this automatically).

`show` returns false when nothing was placed or encoding failed, and `error` holds the message.
`Graphics` implements `Debug` (without dumping encoded frame payloads) for logging and inspection.

## Quick start

Add these dependencies to the new project's `Cargo.toml`, adjusting the path to your checkout:

```toml
[dependencies]
image = "0.25.10"
ratatui = "0.30.2"
rthid-graphics = { path = "../rthid/crates/rthid-graphics" }
```

Put the following in `src/main.rs` and run `cargo run` in an interactive terminal.

```no_run
use std::io;
use image::{Rgba, RgbaImage};
use ratatui::{crossterm::event::{self, Event}, widgets::Paragraph};

fn main() -> io::Result<()> {
    let mut terminal = ratatui::init();
    let mut graphics = rthid_graphics::detect();
    let image = RgbaImage::from_pixel(32, 32, Rgba([50, 140, 210, 255]));
    let result = (|| {
        terminal.draw(|frame| {
            let target = frame.area();
            let message = match &mut graphics {
                Some(g) => {
                    if g.show(frame.buffer_mut(), 1, target, &image) {
                        return;
                    }
                    g.error().unwrap_or("Image is empty")
                }
                None => "Terminal graphics unavailable",
            };
            frame.render_widget(Paragraph::new(message), target);
        })?;
        while !matches!(event::read()?, Event::Key(_)) {}
        Ok(())
    })();
    drop(graphics);
    ratatui::restore();
    result
}
```
