# rthid-graphics

Draw an RGBA image into a ratatui buffer with Kitty, iTerm2 or Sixel.

Call `detect` before the first frame (preferably after entering raw mode so keystrokes do not
race the probe). It blocks for up to 200 ms while it writes terminal queries to stdout, enables
`allow-passthrough` for the pane inside tmux, and returns `None` when no image protocol is usable.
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
