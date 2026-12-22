# Changelog

All notable changes to rthid-dither are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- Sped up error diffusion with unchanged output, most in `Mode::Color`. Interior pixels skip bounds checks, Color precomputes each tap's weight fraction, and the next pixel's value is carried between iterations. Four color Color mode takes 25 to 50% less time depending on the kernel (most with Jarvis and Stucki), and Tone mode 15 to 30% less, measured natively and in WebAssembly.
- `Mode::Tone` without sharpening builds luma directly instead of three full channel planes, saving 32 MiB at 2048 x 2048. Noise and multi color Bayer take about 25% less time. Output is unchanged.

## [0.2.2] - 2026-12-15

### Added

- `PaletteColor::luma` exposes the Rec. 601 luma used for palette ordering.

### Changed

- Sped up tone lookup, binary Bayer tone dithering, diffusion traversal, contour rasterization, and mass analysis with unchanged output.

## [0.2.1] - 2026-11-29

### Changed

- Make mass morphology O(r) per pixel with row prefix counts, with unchanged output

## [0.2.0] - 2026-11-28

### Breaking

- `MassStudy` no longer implements `Eq` because it now retains fitted `f64` ellipse geometry
- The crate-root `rasterize` was removed. Use `rthid_render::write_png` to produce images.

- Move `serpentine` and `strength` from `Options` into the `Diffusion` payload of
  `Algorithm::Diffusion`. Atkinson stays the default with unchanged output.

  Before:
  ```rust,ignore
  Options { serpentine: false, strength: 0.8, ..Options::default() }
  ```

  After:
  ```rust,ignore
  Options {
      algorithm: Algorithm::Diffusion(Diffusion {
          serpentine: false,
          strength: 0.8,
          ..Diffusion::default()
      }),
      ..Options::default()
  }
  ```

- `PaletteColor::f` removed. Migration: `color.f` -> `color.rgb.map(|v| f64::from(v) / 255.0)`
- `make_palette` returns `PaletteError`. Migration: string errors -> match `Count` or `Parse`, or call `error.to_string()`
- Tone mode panics on an unsorted palette with every algorithm. Migration: arbitrary palette order -> nondecreasing luma order from `make_palette`

### Added

- CPU benchmarks for every dither algorithm and the mass-study pipeline
- Public rounded-path commands and accepted accent ellipse geometry for mass-study renderers
- `MassStudy::rounded_rings` and `mass::RoundedRing` simplify and round traced mass-study rings
- `MassStudy::rings`, `mass::Ring` and `mass::rasterize` trace mass-study tiers and
  rasterize them back to indices
- Bayer 2, 4 and 8 ordered dithering and seeded noise thresholds
- Floyd Steinberg, Jarvis Judice Ninke, Stucki and Sierra Lite kernels selected
  through `Algorithm`
- `Copy`, `Eq`, and `Hash` for `PaletteColor`, plus `Eq` and `Hash` for `Mode`
- `PaletteError` with count and parse variants, `Display`, and `std::error::Error`, exported from the crate root

### Changed

- Reject algorithm strength outside `0.0..=1.0`
- Report actual and expected values in clearer panic messages with caller locations
- Include actual lengths and expected dimensions in RGBA mismatch panics
- Keep palette RGB bytes as the single source of color data; derive normalized
  channels privately when dithering in Color mode
- Include the color's position and input text in palette parsing errors
- Reject non-finite numeric options and non-positive gamma before processing
- Add a complete quick-start example, compiled and executed as a documentation test

## [0.1.0] - 2026-11-26

### Added

- Atkinson dithering in tone and color modes with serpentine traversal, strength
  and tone adjustments
- Palettes parsed from hex colors and sorted by luminance
- `rasterize`: expands palette indices into RGBA pixels with nearest neighbor sampling
