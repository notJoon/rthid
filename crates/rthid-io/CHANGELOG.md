# Changelog

All notable changes to rthid-io are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- Exports run on a dedicated worker so reads, listings and saves can proceed during encoding.
- `Job::Open` automatically protects uncollected `Job::Export` destinations until their results are polled, and `image::check_not_source` resolves non-existent destinations through `atomic::destination`.

## [0.4.0] - 2026-12-15

### Added

- `image::load_with_original` returns the preview and optional shared original; `image::MAX_SOURCE_SIDE` exposes the 1024 px preview cap.
- `Job::ListExports` lists directories alongside images, ZIPs, and SVGs for export pickers.
- `atomic::destination` resolves symlinked write targets and `path::resolve_entered` resolves user-entered paths with `~` expansion.

### Breaking

- `Opened::Image` includes an `original` field when the preview was shrunk.
- `Job::Export` includes an `overwrite` flag to reject clobbering existing files unless confirmed.

## [0.3.0] - 2026-11-29

### Breaking

- New `Job::Save`, `Job::Load`, `Outcome::Saved` and `Outcome::Loaded` variants require
  updating exhaustive matches

### Added

- `Job::Save` writes owned directory snapshots, reports `Outcome::Saved`, and is flushed at
  shutdown within the existing export wait limit
- `Job::Load` reads application values and reports `Outcome::Loaded` with `Output`
- `Job::load` and `Output::downcast` hide value boxing and report type mismatches with the path
- `atomic::lock` exposes advisory locking and `atomic::sync_dir` flushes directory entries
- Public `image::open_regular` opens pixel files while refusing directories and special files

## [0.2.0] - 2026-11-28

### Changed

- Export jobs now coalesce per destination, so companion PNG and SVG writes coexist

### Breaking

- `check_not_source(source, Option<&Path>)` becomes `check_not_source(source, &[&Path])`; pass `&[]` or a slice of protected destinations
- `Job::Open::protect: Option<PathBuf>` becomes `Vec<PathBuf>`; use `vec![]` or include every export destination
- Remove the `png` module. Use `rthid_render` for grids and PNG encoding,
  and `rthid_io::atomic::replace` for atomic file replacement.
  `Job::Export { grid }` becomes `Job::Export { write }`. The closure chooses the
  output size. Grid errors no longer embed the path, read `IoError::path`.

  Before:
  ```rust,ignore
  use rthid_io::{png::{Grid, preview_scale, write_atomic}, io::Job};

  let grid = Grid::new(indices, w, h, palette)?;
  write_atomic(&path, &grid, preview_scale(grid.w, grid.h))?;
  let job = Job::Export { path, grid };
  ```

  After:
  ```rust,ignore
  use rthid_render::{Grid, preview_size, write_png};
  use rthid_io::{atomic::replace, io::Job};

  let grid = Grid::new(indices, w, h, palette)?;
  replace(&path, |file| write_png(file, &grid, preview_size(grid.w, grid.h), None))?;
  let job = Job::Export {
      path,
      write: Box::new(move |file| {
          write_png(file, &grid, preview_size(grid.w, grid.h), None)
      }),
  };
  ```

- Open filesystem errors: `Cause::Decode(ImageError::IoError(error))` -> `Cause::Io(error)`, match `kind()` directly
- Source protection: `Cause::IsSource` -> `Cause::IsSource(path)`, match the carried source path
- Error text: config wording and generic grid failures -> path aware file errors and specific grid checks, update text assertions while retaining error kind checks
- Shutdown text: load failure wording -> skipped job wording for `Cause::Stopped`, collect reads with `poll` before `finish`

### Added

- Error contracts for fallible APIs and process panic hook guidance for `WORKER_NAME` and `panic_message`
- Executable, compile-checked examples for synchronous config updates and background exports
- Public contracts for latest-only jobs across paths, full unsaved Update snapshots, bounded
  shutdown, temporary-file cleanup, and preview image limits

### Fixed

- A config save that reached the file lock after shutdown gave up waiting for
  the IO worker could overwrite the newer value written on quit. A detached
  worker now leaves the file alone, and saves that finish within the shutdown
  wait still write as before

## [0.1.0] - 2026-11-26

### Added

- Source image decoding and shrinking with protection from overwriting the source
- Directory listings, home directory expansion and terminal drop path parsing
- PNG export with a background writer that writes the latest queued grid
- Atomic file replacement through a temporary file beside the destination
- Background PNG write durations when debug logging is enabled
