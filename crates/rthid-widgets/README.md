# rthid-widgets

Reusable UI components for the rthid terminal app, built on ratatui.

## Quick start

This crate is not published to crates.io. Add these dependencies to your app's
`Cargo.toml`, adjusting the path to your checkout:

```toml
[dependencies]
ratatui = "0.30.2"
rthid-widgets = { path = "../rthid/crates/rthid-widgets" }
```

Put this in `src/main.rs` and run `cargo run` in an interactive terminal. Type a
value, press Enter to submit it, or Esc to cancel:

```rust,no_run
use std::io;
use ratatui::{crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers}, style::Style};
use rthid_widgets::{Edit, TextInput};

fn main() -> io::Result<()> {
    let mut input = TextInput::new("", 80);
    let submitted = ratatui::run(|terminal| -> io::Result<Option<String>> {
        loop {
            terminal.draw(|frame| {
                let area = frame.area();
                if let Some(cursor) = input.render("> ", Style::default(), area, frame.buffer_mut()) {
                    frame.set_cursor_position(cursor);
                }
            })?;
            if let Event::Key(key) = event::read()? && key.kind != KeyEventKind::Release {
                match key.code {
                    KeyCode::Enter => return Ok(Some(input.text().to_owned())),
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => input.edit(Edit::Insert(c)),
                    KeyCode::Backspace => input.edit(Edit::Backspace),
                    _ => {}
                }
            }
        }
    })?;
    if let Some(text) = submitted {
        println!("Submitted: {text}");
    }
    Ok(())
}
```

The terminal session belongs to the app. Widgets render into a ratatui buffer;
`TextInput` returns the cursor position for the app to apply. Text limits count
Unicode scalar values, and rendering measures terminal display width. Cursor
movement and deletion also operate on Rust `char` values, not grapheme clusters.
Combining marks and ZWJ sequences can therefore be split while editing.

## Composition

Keep one `ListView` for each displayed list. The caller supplies the selected
index and owns navigation, group collapse, and activation. The view retains
scroll position and the last drawn content area. Use `row_at` to resolve a click
and `contains` to recognize wheel input over blank list content.

```rust
use ratatui::{buffer::Buffer, layout::{Position, Rect}, text::Line};
use rthid_widgets::{ListRender, ListView};

let view = ListView::default();
let area = Rect::new(0, 0, 12, 2);
let mut buf = Buffer::empty(area);
view.render(2, ["one", "two", "three"].map(Line::raw),
            ListRender::new(area, &mut buf));
assert_eq!(view.offset(), 1);
assert_eq!(view.row_at(Position::new(1, 0), 3), Some(1));
```

Pass the preferred index even when the list shrinks. Drawing clamps it to the
remaining rows. Call `reset_scroll` when replacing a list to discard hits until the next draw.

For grouped lists, pass the selected **visible** index to `render_outline`.
Each group supplies a title, an exact size iterator of item lines, and a collapse
flag. Collapsed items are never formatted. Check `matches_groups` before
resolving hits when group sizes can change between frames.

`Confirm::body(action, detail)` formats the choice labels and optional context.
The caller keeps the question, its pending action and the approval rule.

`TextInput` retains its cursor, filters control characters, and enforces a
character limit. Use `edit` for a bound edit operation, and `insert_str` for pasted text. Read `text()` to send the complete
value to the owner of the field.

`Dialog` measures and draws popups. Use `hint_line` for a help line that fits
the available width and `KeyHelp` for a full reference.
