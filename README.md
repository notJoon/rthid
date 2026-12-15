<img src="docs/images/logo.png" alt="rthid logo" align="right" width="160">

# rthid

Terminal editor and batch renderer for image dithering and risograph print prep (macOS and Linux).

- Preview 9 dithering algorithms, custom palettes, physical print cards, RGB screen blur, and 4-tone mass studies in the terminal.
- Paint dodge/burn exposure layers, save `.rthid` sessions, and reuse presets and templates.
- Export composite PNGs, risograph ink-separation ZIPs, or vector mass-study SVGs interactively or from the CLI.

![rthid editor showing an Atkinson-dithered Utah teapot with the parameter panel](docs/images/editor.png)

| Source | Atkinson, black/white | Bayer 4x4, riso palette | Floyd-Steinberg, riso palette |
| --- | --- | --- | --- |
| ![Utah teapot render](docs/images/teapot.png) | ![Atkinson](docs/images/atkinson.png) | ![Bayer 4x4](docs/images/bayer4-riso.png) | ![Floyd-Steinberg](docs/images/floyd-steinberg-riso.png) |

## Install

Download a prebuilt archive from [GitHub Releases](https://github.com/notJoon/rthid/releases) (macOS and Linux, `x86_64` / `aarch64`), or build from source:

```sh
cargo build --release
```

## Examples

Open an image in the terminal editor (or omit the path and press `o` / drop an image):

```sh
rthid photo.png
```

In the editor: `Space` toggles original/dithered, `a` toggles the mass study, `b` toggles the dodge/burn brush, `Ctrl+S` saves a `.rthid` session, `E` opens the export dialog, `P` / `T` manage palettes and templates, and `?` lists all keys.

Write a live companion PNG while editing (passing a directory names files `<source>-<card>[-<N>dpi].png`):

```sh
rthid photo.png --preview-png prints/ --dpi 300
```

Batch-render images or saved sessions without opening the editor:

```sh
rthid render photos/*.png cover.rthid --template Zine --format zip --dpi 300 --out-dir prints
```

`render` outputs PNG to the current directory by default, or `--format zip` for riso ink plates and `--format svg` for mass study sheets. On output path collisions, the first successful export is kept, remaining inputs still run, and the command exits with status 1. Pass `./render` to open a file literally named `render` in the editor.

See [docs/preview.md](docs/preview.md) for all keys, options, and export details.

## Configuration

Presets (`P`) and templates (`T`) are stored in TOML, resolved in order: `--config path`, `RTHID_CONFIG`, absolute `XDG_CONFIG_HOME/rthid/config.toml`, `$HOME/.config/rthid/config.toml`.

```toml
version = 1

[[palette]]
name = "Paper"
colors = ["#123456", "#fff"]
mode = "color"

[[template]]
name = "Zine"
palette = "Paper"
colors = ["#123456", "#fff"]
mode = "color"
algorithm = "bayer4"
seed = 0
strength = 0.8
```

Algorithm names: `atkinson`, `floyd-steinberg`, `jarvis-judice-ninke`, `stucki`, `sierra-lite`, `bayer2`, `bayer4`, `bayer8`, `noise`.

## Benchmarks and profiling

Run CPU benchmarks with `mise run bench` (also run on CodSpeed in CI). For profiling, build with `cargo build --profile profiling` and record with `samply record target/profiling/rthid`.
