# Changelog

All notable changes to rthid-graphics are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.0] - 2026-11-30

### Added

- Detection of Kitty, iTerm2 and Sixel support
- Fitted image rendering into a ratatui buffer, cached per key and target size
  so a move reuses the encoded image
- Fake renderers for tests behind the `test-util` feature
- Large Sixel previews cache horizontal bands so localized edits only re-encode
  changed bands. Each band has its own color palette.
