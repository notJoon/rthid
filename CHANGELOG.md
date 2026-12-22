# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- The editor core moved into the frontend independent `rthid-app` crate.

### Added

- The minimap shows at every zoom in glyph previews, including Fit. Original at Fit keeps the full preview for native terminal graphics; use `--graphics off` to see the minimap there ([#49]).
- `--minimap-size WIDTHxHEIGHT` sets the largest minimap image in cells, excluding the border (at least 3x3) ([#49]).
- Browser version at <https://notjoon.github.io/rthid/>: open or drop an image and dither it with the same engine, compiled to WebAssembly and run in a Web Worker so the page stays responsive ([#123]).

### Changed

- Error diffusion is faster with unchanged output: Color mode with a four color palette takes 25 to 50% less time depending on the kernel (most with Jarvis and Stucki), and Tone mode 15 to 30% less.
- Tone mode no longer builds unused color channels, so Noise and Bayer with more than two colors take about 25% less time and large images use less memory.

### Fixed

- Clicking the first or last minimap cell now reaches the grid edge, and clicking a one-cell-tall or one-cell-wide minimap keeps that axis in place instead of jumping to the middle ([#50]).
- `m` is ignored while no minimap can show, instead of silently toggling it and marking the session modified ([#50]).

## [0.3.1] - 2026-12-15

### Added

- Interactive export dialog (`E`) for PNG, risograph ink-separation ZIP (black ink plates, composite, `README.txt`), and mass-study SVG, with optional DPI and overwrite confirmation.
- Headless batch renderer (`rthid render`) for images and saved `.rthid` sessions with `--template`, `--format png|zip|svg`, `--dpi`, and `--out-dir`.
- Adjustable RGB screen blur (`RGB blur`, 0–16 px) in dithered previews, PNG exports, templates, and sessions.
- Live PNG exports sample the full-resolution source when a sized card needs more detail.
- Passing an existing directory to `--preview-png` names the output from the startup source stem, current card and optional DPI.
- Built-in `Riso duo`, `Blue riso`, and `Game Boy` palettes.
- Conway's Game of Life animation (`G`) on the dithered preview.

### Changed

- Extracted terminal graphics (Kitty, iTerm2, Sixel) into `rthid-graphics`, reusing encoded previews on moves and re-encoding only changed Sixel bands.
- Sped up dithering, contour rasterization, mass analysis, and RGB blur compositing, and deferred preview and mass rendering until needed.

## [0.3.0] - 2026-11-29

### Added

- Editing layers with visibility, selection and undo history; deleting a layer selects
  the one below it, or the one above when none is below
- A dodge/burn brush adjusts exposure on the selected layer
- Ctrl+S saves editing sessions, including source pixels, layers, settings and view controls
- Enter on the Dither, Card and Mode rows opens a list below the row, with Dither grouped
  into Diffusion, Ordered and Noise

- `?` opens a full keyboard and mouse reference outside dialogs
- Parameter settings are grouped into collapsible Print, Dither, and Tone sections;
  collapsed groups summarize how many active settings differ from defaults
- The parameter panel supports mouse selection and group toggling, including
  before an image is opened
- Lists show a scrollbar when their rows do not fit

### Changed

- Undo and redo apply to paint history only and refuse a hidden target layer; Ctrl+Shift+Z
  is no longer redo
- Session errors no longer suggest saving elsewhere, which rthid cannot do
- Session open and save errors, and export errors, show the reason before the path, so a
  cut-off status line still says what went wrong
- The right column is split into Parameters, Brush and Layers blocks with their own focus
  and scroll. Tab and BackTab cycle the preview and the three blocks, and keys go only to
  the focused block
- `?` lists the keys of the focused region plus global keys. `?` inside the dialog toggles
  the full list
- The help line shows only currently usable keys, fits the terminal width, and
  puts Enter and Esc first in dialogs
- Up/Down navigation skips dimmed parameters while preserving a selected row
  that becomes inactive until the next move

### Fixed

- Reverting a layer edit to its saved state no longer leaves the session marked as modified
- Rejected parameter changes show why they could not be applied
- Saving into an empty `.rthid` directory no longer asks to replace a session
- After a session is opened, `o` starts in the folder that holds the session instead of
  inside it
- Files inside a session directory open that session instead of being opened as images
- Ctrl+S refuses to save a session inside another session
- Overwrite-session and delete-layer confirmations and the palette editor close with a
  notice when another document opens
- A palette being edited in the preset editor no longer carries over to a newly opened
  document as its saved palette
- Zoom, pan and minimap visibility changes mark editing sessions as modified, while
  terminal resize clamping does not
- The help line keeps focused controls first, followed by applicable layer, history and
  brush actions, so relevant keys remain visible at typical terminal widths

## [0.2.0] - 2026-11-28

### Added

- End-to-end terminal QA covers image loading, zoom, mouse input, resize cleanup,
  and terminal mode restoration through a pseudo terminal

- Local CPU benchmarks and a profiling build profile, with CodSpeed simulation in CI
- `--mass-svg PATH` exports a self-contained mass-study analysis sheet with embedded preview, vector tone layers, fitted ellipses and settings

- A deterministic test guards terminal bytes per frame during mouse-drag pans at 100% and 200% zoom

- `--dpi 1..4800` sizes companion PNGs from the card including bleed and records
  resolution metadata. It requires `--preview-png`. The status shows PNG dimensions
  and DPI. Oversized outputs are rejected before submission. Omitting DPI preserves
  preview sizing and bytes

- `f` mirrors left and right on the card after rotation, keeping pan directions
  and the current layer. The status shows `Flip` beside rotation. Templates keep
  the current flip, while opening an image resets it

- A Mass layer shows a flat four tone study of the undithered card grid, so
  large dark and light shapes can be judged without the dither pattern. `a`
  shows it and returns to the previous layer. The minimap shows the mass study
  by default and `M` switches it to the main layer. `--mass-tones palette|mono|warm`
  selects the tones, following the dither palette by default, and `--mass-invert`
  treats light pixels as ink

### Changed

- The minimap frame fits the map instead of a fixed box. A drag that starts on
  the map keeps centering after the pointer leaves it, and a main preview drag
  no longer jumps when the pointer crosses the minimap

- Image is the default card and template fallback. It keeps one dot per source pixel,
  follows rotation and adds margin and bleed around the image. Dot sets its physical
  size for the status and DPI export. Fixed cards keep their existing behavior

- Scale is replaced by card, dot, margin, bleed, zoom and pan controls. Rotation
  turns the image inside fixed card grids, and uncovered areas stay paper
- The status line starts with card size, dot count and dot size, ahead of the
  layer and navigation fields, so they stay visible in 80 columns. Templates save physical
  print settings and ignore old `scale` fields, retaining config version 1

- Faster panning of a zoomed image: Original cells use 256 colors while the
  preview is dragged and return to full color on release, and cells whose two
  halves share a color are drawn as a background space
- Each frame is written in one buffered pass and wrapped in a synchronized
  update, so supporting terminals paint whole frames
- Frames send only the foreground or background color that changed and skip
  the foreground of plain spaces, which cuts output at 100% zoom by about a
  quarter

### Removed

- `D` no longer resets all parameters and composition. `d` still resets the
  selected parameter

### Fixed

- The hidden cursor stays on the status line between frames, so terminals that
  mark the cursor row, like iTerm2 with its cursor guide, no longer show that
  mark jumping around the preview
- Cells next to a one-column inline image, such as a very tall image at Fit,
  are redrawn instead of keeping the previous image
- Resizing the window in iTerm2 no longer leaves copies of the rthid screen in
  the shell's scrollback after quitting
- Original at Fit is visible again in iTerm2, which answered the Kitty graphics
  query but drew nothing for its placeholder cells, so the preview went blank
  at Fit and after zooming back out; iTerm2 now uses its own image protocol
- Saving the same preset or template value again while an earlier save was
  still running could drop the newer edit, and quitting right after it left
  another instance's value in the config file
- A config save stalled before the file lock could overwrite the value written
  on quit once shutdown stopped waiting for it
- Errors resolved while an image was loading, such as an invalid preset name
  that was then corrected, no longer reappear after the image opens
- Config save failures stay on the status line until a save succeeds instead
  of disappearing behind another message or a key press
- Listing errors from an open dialog that was already closed are ignored

## [0.1.0] - 2026-11-26

### Added

- Decode, directory listing, grid sync, config save and PNG encode timings in
  `RTHID_DEBUG_LOG`

- Optional image argument with an empty start screen and image drag and drop
  through terminal bracketed paste
- `o` to browse directories or type an image path, with home directory expansion
  and errors that keep the dialog open

- Palette preset manager (`P`) and settings template manager (`T`), saved to a
  configurable TOML file with overwrite and removal confirmation for templates
- Unified preview zoom from Fit through 25%, 33%, 50%, 100%, 200%, 300%, and
  400%, with global `+` / `=` / `-`, `0` for Fit, and center preservation
- Panning and a dimmed minimap whenever the zoomed image overflows the preview

- CLI help and version output via clap, with `--glyphs=quadrant` option syntax

- Real-pixel Original preview via Kitty, iTerm2, or Sixel with automatic detection,
  cached encoding, half-block fallback, and `--graphics auto|off`

- Truecolor Original preview on startup (lossless at 1:1, box-averaged in
  overview) with `Space` to toggle original / dithered;
  changing dither parameters reveals the dithered result
- Atkinson error diffusion engine with tone (luminance levels) and color
  (nearest palette color) modes, serpentine scanning, and diffusion strength
- Engine tone adjustments: brightness, contrast, gamma, black and white points,
  and sharpening
- Palettes from hex colors (`#rgb` or `#rrggbb`), ordered darkest to lightest
- Nearest-neighbor upscaling of dither results to RGBA
- Terminal editor: open an image (`rthid [image]`), scale 10–200%, rotate in
  90° steps, and adjust mode, palette preset, strength, serpentine, brightness,
  and contrast
- `d` / `D` to reset the selected parameter / all parameters and rotation
- Large sources are downscaled on load, and held-down keys re-dither once
- CI on Linux x86_64 with formatting, clippy, and tests
- Preview overview that fits the whole dither grid using Unicode sextants or
  quadrants, with aspect correction and a two-color fallback per cell ([#13])
- Exact 1:1 preview with keyboard, page, mouse drag, and wheel/trackpad panning ([#13])
- Minimap in 1:1 view that dims cells outside the viewport; click or drag to jump ([#13])
- `--preview-png <path>` to write a pixel-exact PNG after each re-dither ([#13])
- `--glyphs sextant|quadrant` to choose overview glyphs; quadrants are the
  default in macOS Terminal.app ([#13])
- `RTHID_DEBUG_LOG` for terminal rendering diagnostics ([#13])
- CI on macOS arm64 ([#13])

### Changed

- Replaced the Overview / 1:1 toggle and `z` with zoom levels that skip scales no
  larger than Fit, with crisp enlarged dots and aspect corrected reduced scales
- Minimap toggle `m` now works in either focus. Mouse and keyboard navigation
  follow the current zoom, and terminal images are used only for Original at Fit
- Preview status and help show zoom controls and inclusive dot ranges
- Config saves run in the background, so the UI no longer waits on the config
  lock or disk sync

### Fixed

- Large grids no longer alias the dither pattern in the preview ([#13])
- `Esc` returns focus to the parameter panel instead of quitting ([#13])
- Overview no longer shows `?` boxes in terminals without sextant glyphs ([#13])
- Quitting waits for the final preview PNG and reports write failures ([#13])
- `--preview-png` refuses to overwrite the source image ([#13])

[#13]: https://github.com/notJoon/rthid/pull/13
[#49]: https://github.com/notJoon/rthid/issues/49
[#50]: https://github.com/notJoon/rthid/issues/50
[#123]: https://github.com/notJoon/rthid/pull/123
