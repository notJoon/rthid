# Changelog

All notable changes to rthid-widgets are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Breaking

- Replace `ListPicker` with `ListView`. Supply selection to `render` and
  resolve terminal hits with `row_at` or `contains`. The caller handles list
  keys and clicks.
- Replace `Outline` and `Row` with `render_outline`. Supply collapse flags
  and the cursor in visible row order. Callers track row revisions between draws.
- Removed `ListView::matches_groups` and `row_at_in`. Use `row_at` for drawn rows.
- Use `ListRender` for the destination, style, and optional block of both
  flat and grouped lists.
- Supply the affirmative action label and optional detail to `Confirm::body`.
  Confirmation state and key decisions belong to the caller.
- `TextInput::insert_str` returns the number of characters inserted.
  `TextInput::edit` accepts cursor and editing operations directly.

- Remove `Outcome` and `TextInput::handle_key`. Frontends bind input to
  `Edit` and handle submit and cancel.
- Remove `ListView::invalidate`. Use `reset_scroll` when replacing a list.

### Fixed

- Resetting scroll discards hits until the next draw.
- Lazy outline rows can query the previous draw during rendering.

## [0.3.0] - 2026-11-29

### Added

- `ListPicker::row_at(position, len)` returns the item under a position using the
  last rendered content area and scroll, requiring the last rendered item count
- `ListPicker::invalidate` drops mouse hits until the next render
- `Outline::selected_row` returns the selected row rectangle from the last render
- `Dialog::anchored_area` places a popup below or above an anchor rectangle, on the side with more room,
  clamped to the screen
- `ListPicker` ignores mouse input until rendered with the current row count

- `Confirm` supports action labels, optional detail, and body lines with bold keys
  through `yes_label`, `detail`, and `lines`, with matching `hints`

- `Outline` and `Row` provide independently collapsible groups with an unindented
  header, a shared item/selection gutter, first-item startup from the constructor's
  lens, and header actions through `hints`, `EXPAND`, `COLLAPSE`, and `TOGGLE`
- `Outline::row_at(position, lens)` returns the row under a `Position` using the
  last rendered content area and scroll, requiring matching item counts
- `Outline::invalidate()` drops mouse hits until the next render, and collapsing
  or expanding a group does the same
- `Hint`, width-aware `hint_line`, and key hint constants on input widgets
- `KeyHelp` renders titled groups of display-width-aligned key references
- `ListPicker` mouse hint constants for click, repeated click, and wheel actions
- `ListPicker` and `Outline` draw a right-edge scrollbar when their rows overflow

### Breaking

- `key_hints(&[pairs])` -> `hint_line(&hints, None, width)` with `Hint` values
- `Confirm::HINTS` -> `[Confirm::YES, Confirm::CANCEL]`
- `picker.handle_mouse(mouse, block, area, len)` -> `picker.handle_mouse(mouse, len)` using the content area retained by `render`

## [0.2.0] - 2026-11-28

### Breaking

- `picker.selected()` -> `picker.selected(items.len())`, returning `Option<usize>` with `None` for an empty list
- Key releases returning `Ignored` -> `Consumed`, preventing parent fallback bindings
- `picker.index_at(area, position, len)` -> `picker.index_at(position, block, area, len)` with the drawing block and outer area
- `picker.handle_mouse(mouse, area, len)` -> `picker.handle_mouse(mouse, block, area, len)` with the drawing block and outer area
- Ctrl or Alt list navigation -> `Ignored` so parent bindings can handle these keys, with Shift still allowed

### Changed

- `TextInput::new` removes control characters before applying the length limit,
  matching pasted text
- `Confirm` accepts only an unmodified lowercase y; modified keys cancel

### Fixed

- The composition example relies on consumed key releases to protect fallback bindings
- `Dialog::area` documentation clarifies its four extra columns
- `TextInput` documentation explains that combining marks and ZWJ sequences can be split while editing

### Added

- `ListPicker::selected_row(area, block, len)` returns the visible selected screen row using the last draw
- Path dependency setup and a complete input example, compiled as a documentation test

## [0.1.0] - 2026-11-26

### Added

- `TextInput::insert_str` inserts printable paste text in one pass within the character limit

- `ListPicker::select`, `index_at` and `handle_mouse` for selection, scroll aware
  hit testing and clicking the selected item to submit

- `Outcome` key handling result (`Ignored`, `Consumed`, `Submit`, `Cancel`), so a
  parent can fall back to its own bindings for keys a component does not use
- `TextInput`: single line editing with a character limit, sideways scrolling and
  a returned cursor position
- `ListPicker`: cursor over a caller owned list with clamping after removals and a
  scroll offset kept across frames while drawing from a shared borrow
- `Confirm`: a question answered by y, with any other key cancelling
- `Dialog`: centered popup area clamped to the screen with a cleared background
  and a border
- `key_hints`: `key: action` help text joined from tables
- Key release events are ignored, so terminals that report releases do not apply
  each key twice
