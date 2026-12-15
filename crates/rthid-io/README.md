# rthid-io

Filesystem I/O for rthid. Use `atomic::update` for synchronous configuration
edits and `io::IO` to open, list, save, or export files from an event loop.
Exports run on a dedicated worker so a long encode leaves the other worker
available for reads and saves.

## Quick start: update a configuration file

Add the local crate to your app’s `Cargo.toml`. Adjust the path to your checkout.
The examples use `tempfile` for scratch directories.

```toml
[dependencies]
rthid-io = { path = "../rthid/crates/rthid-io" }
tempfile = "3.27.0"
```

Put this in `src/main.rs` and run `cargo run`. The call creates the missing
`config` directory and appends a setting under an advisory lock.

```rust
use rthid_io::atomic;
use std::{fs, io, time::Duration};

fn main() -> io::Result<()> {
    let scratch = tempfile::tempdir()?;
    let path = scratch.path().join("config/settings.txt");
    atomic::update(&path, Duration::from_secs(1), |current| {
        let mut text = current.unwrap_or_default();
        text.push_str("theme=dark\n");
        Ok((text, ()))
    })?;
    assert_eq!(fs::read_to_string(path)?, "theme=dark\n");
    Ok(())
}
```

## Export a file in the background

Submit a writer with `Job::Export`. Choose `overwrite: false` to preserve any
file that exists when the export commits, even if it appeared during encoding.
Choose `true` to replace the destination after a successful write.

```rust
use rthid_io::io::{IO, Job, Outcome};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let path = scratch.path().join("output.txt");
    let mut io = IO::new(None)?;
    io.submit(Job::Export {
        path: path.clone(),
        overwrite: false,
        write: Box::new(|file| file.write_all(b"exported bytes")),
    }, 7);

    let done = io.finish().pop().expect("one export submitted");
    assert_eq!(done.tag, 7);
    match done.outcome {
        Outcome::Exported(result) => assert_eq!(result?, path),
        _ => unreachable!("only an export was submitted"),
    }
    Ok(())
}
```

In an event loop, call `poll()` for available results and use the returned
`tag` to match each request. `busy()` stays true until you collect the latest
outstanding results. For a PNG writer, see [rthid-render](../rthid-render).

## Save pending configuration changes on exit

1. Include all unconfirmed changes for the destination in each `Job::Update`.
   A newer update can replace an earlier edit before it runs.
2. Keep those changes until you receive a matching successful update.
   On exit, call `finish()` and check the update results it returns.
3. If changes remain, save them synchronously with `atomic::update`. Merge them
   into the current text supplied to the closure.

## Queue and shutdown reference

| Job | Queued work kept | At shutdown |
| --- | --- | --- |
| `Open`, `Load`, `Update` | Latest per kind, across all paths | Skip |
| `List`, `ListExports` | Latest listing across both variants | Skip |
| `Save` | Latest snapshot per directory | Attempt to finish |
| `Export` | Latest export per path, processed sequentially | Attempt to finish |

A superseded job can still write to disk if it has started. Its result is
discarded. Collect any required reads with `poll()` before shutdown. While an
export is outstanding (until its result is collected), `Job::Open` also appends
that destination to its `protect` list so concurrent exports fail with
`Cause::IsSource` rather than being opened as a source image.

`finish()` gives both workers one shared five-second deadline. Skipped jobs
return `Cause::Stopped`. Jobs still pending at the deadline return
`Cause::TimedOut`, and a detached worker may finish an operation later.
Dropping `IO` uses the same deadline and discards the results.

## Filesystem and image reference

| API | Behavior |
| --- | --- |
| `atomic::replace` | Writes beside the destination and replaces it on success. The parent directory must exist. |
| `atomic::update` | Reads fresh text under a sibling lock. Lock timeouts return `WouldBlock` and non-regular files return `InvalidInput`. |
| `image::load_image` | Returns an aspect-preserving preview up to 1024 px on its longest side. Decoding limits are 16384 px per side and a requested 256 MiB allocation cap. |
| `image::load_with_original` | Also returns full-resolution pixels when the preview was shrunk. |
| `dir::list_dir` | Lists visible directories first, then supported images. Includes `..` when a parent exists. `Job::ListExports` also includes ZIP and SVG files. |

Atomic replacement follows symlinks and splits hard links. A writable parent
can allow replacement of a read-only file. Reserve `.rthid-*.tmp` names for
the crate. On first use of a destination directory per process, it attempts to
remove matching regular files older than one hour.

`replace` performs no file or directory sync. `update` syncs the replacement
file and attempts to sync the parent directory on Unix.

Open jobs preserve filesystem errors in `Cause::Io`, report invalid image data
as `Cause::Decode`, and identify protected source paths with `Cause::IsSource`.

Run `cargo doc -p rthid-io --open` for the full API, including path resolution,
terminal paste handling, and worker panic hooks.
