# Changelog

All notable changes to rthid-graphics are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- `Graphics::from_profile` escape hatch for constructing a renderer from an `rthid_term::probe::TerminalProfile`
- `Debug` implementation for `Graphics`

### Changed

- Replaced the `ratatui-image` dependency with direct, typed Kitty, iTerm2, and Sixel protocol
  backends built on top of `rthid-term`'s probing and escape framing layers

- Live detection supports macOS and Linux and returns `None` on non-Unix platforms, including
  Windows. Interactive detection continues to enable passthrough inside tmux.

### Fixed

- Restored the overlay origin when clearing an iTerm2 or Sixel image that reaches the bottom row.

- Sized iTerm2 inline images (OSC 1337) in character cells (`width=W;height=H;preserveAspectRatio=0`)
  instead of `px` units, preventing half-size rendering on HiDPI/Retina displays

## [0.1.0] - 2026-11-30

### Added

- Detection of Kitty, iTerm2 and Sixel support
- Fitted image rendering into a ratatui buffer, cached per key and target size
  so a move reuses the encoded image
- Fake renderers for tests behind the `test-util` feature
- Large Sixel previews cache horizontal bands so localized edits only re-encode
  changed bands. Each band has its own color palette.
