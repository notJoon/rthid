//! Flat four tone composition studies that show where the visual weight of an image sits.
//!
//! A mass study is a rough guide to visual mass built from blurred ink density. It is not
//! segmentation. It does not find objects, edges or meaning, and the same pixels and
//! options always give the same study.
//!
//! [`mass_study`] reduces an RGBA image to a small grid of tone indices. Index 0 is the
//! background and 1, 2 and 3 are the base, shadow and accent tiers. Each tier is a cleaned
//! mask nested inside the tier below it, so a cell's index counts how many masks contain
//! it. [`MassStudy::rgba`] then paints the grid at any output size with four tones, taken
//! from [`tones_from_palette`] or the fixed [`MONO`] and [`WARM`] presets.
//!
//! ```text
//! RGBA source, w x h
//!   | luma stretched to the visible range, scaled by alpha
//! ink field in [0, 1]
//!   | averaged down to at most 450 columns, aspect ratio kept
//! density grid
//!   | Gaussian blur, sigma scaled to the grid width
//!   | cut at the base, shadow and accent thresholds
//! three masks: close gaps, keep the largest regions, fill small holes,
//!   | clip each to the tier below, fit ellipses to compact accents
//! tone index grid (MassStudy) --rgba--> opaque RGBA at any size
//! ```
//!
//! Distances such as the blur sigma and the closing radius are tuned at 450 columns and
//! scale with the real grid width. Area limits are fractions of the grid area. A 150 pixel
//! wide source keeps its own width and gets a third of the blur, so its study keeps the
//! same proportions as one made at full width.
//!
//! # Examples
//!
//! ```
//! use rthid_dither::dither::PaletteColor;
//! use rthid_dither::mass::{MassOptions, mass_study, tones_from_palette};
//!
//! let source = [0, 0, 0, 255, 255, 255, 255, 255];
//! let palette = [PaletteColor { rgb: [0; 3] }, PaletteColor { rgb: [255; 3] }];
//! let options = MassOptions::default();
//! let study = mass_study(&source, 2, 1, &options)?;
//! let tones = tones_from_palette(&palette, &options);
//! let rgba = study.rgba(4, 2, &tones);
//! assert_eq!(rgba.len(), 4 * 2 * 4);
//! # Ok::<(), rthid_dither::MassError>(())
//! ```

use std::{fmt, mem::MaybeUninit};

use image::{ImageBuffer, Luma, imageops::FilterType};

use crate::dither::PaletteColor;

mod contour;
mod smooth;

pub use contour::{Ring, rasterize};
pub use smooth::{PathCommand, RoundedRing};

/// An accepted moment ellipse fitted to an accent component, in analysis cells.
///
/// Returned by [`MassStudy::ellipses`] when [`MassOptions::ellipses`] is enabled. Coordinates put
/// `(0.0, 0.0)` at the top-left corner of cell `(0, 0)`, so cell `(x, y)` has center
/// `[x as f64 + 0.5, y as f64 + 0.5]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse {
    /// Cell-center coordinates `[cx, cy]` of the ellipse center.
    pub center: [f64; 2],
    /// Semi-axis lengths `[major, minor]` in analysis cells (`major >= minor > 0`).
    pub radii: [f64; 2],
    /// Major-axis angle in radians in the y-down analysis coordinate system, normalized to
    /// `(-pi / 2, pi / 2]` so opposite axis directions map to one canonical angle.
    pub angle: f64,
}

/// Maximum analysis grid width, and the width every distance parameter is tuned at.
///
/// Wider sources are averaged down to this width. Blur and closing distances scale by the
/// real grid width over this value. Area limits are fractions of the grid area instead.
const ANALYSIS_WIDTH: u32 = 450;

/// Minimum intersection over union between a fitted ellipse and its accent component.
const ELLIPSE_MIN_IOU: f64 = 0.74;
/// Minimum share of ellipse cells that must lie inside the shadow tier, so a fit never
/// spills far past the tier that contains it.
const ELLIPSE_MIN_CONTAINMENT: f64 = 0.98;
/// Maximum ratio of major to minor axis variance. Nine means a 3 to 1 axis ratio, so long
/// thin strokes keep their drawn shape.
const ELLIPSE_MAX_ASPECT_SQUARED: f64 = 9.0;

/// Fixed monochrome tones in background, base, shadow, accent order, from near white
/// paper to near black.
///
/// This is also the fallback of [`tones_from_palette`] for palettes with fewer than two
/// colors. The order never changes with [`MassOptions::invert`].
pub const MONO: [PaletteColor; 4] = [
    PaletteColor {
        rgb: [245, 245, 242],
    },
    PaletteColor {
        rgb: [184, 184, 181],
    },
    PaletteColor {
        rgb: [100, 100, 98],
    },
    PaletteColor { rgb: [17, 17, 17] },
];

/// Fixed warm tones in background, base, shadow, accent order, from white paper through
/// orange to dark umber.
///
/// Like [`MONO`], the order never changes with [`MassOptions::invert`]. Geometry does not
/// depend on the tones, so both presets show the same study.
///
/// # Examples
///
/// ```
/// use rthid_dither::mass::{MassOptions, WARM, mass_study};
///
/// let source = [0, 0, 0, 255, 255, 255, 255, 255];
/// let study = mass_study(&source, 2, 1, &MassOptions::default())?;
/// let rgba = study.rgba(2, 1, &WARM);
/// assert_eq!(&rgba[..3], &WARM[3].rgb);
/// assert_eq!(&rgba[4..7], &WARM[0].rgb);
/// # Ok::<(), rthid_dither::MassError>(())
/// ```
pub const WARM: [PaletteColor; 4] = [
    PaletteColor {
        rgb: [255, 255, 255],
    },
    PaletteColor {
        rgb: [223, 121, 82],
    },
    PaletteColor { rgb: [181, 71, 39] },
    PaletteColor { rgb: [101, 48, 30] },
];

/// Samples four background first tones from a palette as a gradient between its lightest
/// and darkest colors.
///
/// The palette is sorted by luma, so input order does not matter, and the input itself is
/// never changed. The sort is stable, which keeps the result deterministic for colors of
/// equal luma. Tones sit at 0, 1/3, 2/3 and 1 of the sorted gradient, so four colors keep
/// their exact values, sixteen colors yield entries 0, 5, 10 and 15, and two colors gain
/// two blended steps. Blends are per channel on the stored sRGB bytes, rounded to the
/// nearest value.
///
/// The background tone is the lightest color, which suits dark ink on light paper. Only
/// [`MassOptions::invert`] is read. It flips the order so the background takes the darkest
/// color for light ink on a dark background. Palettes from
/// [`make_palette`](crate::dither::make_palette) are darkest first, so passing one directly
/// to [`MassStudy::rgba`] would paint the background in ink. This function gives the
/// order the study expects.
///
/// Fewer than two colors fall back to [`MONO`] regardless of invert.
///
/// # Examples
///
/// ```
/// use rthid_dither::dither::PaletteColor;
/// use rthid_dither::mass::{MassOptions, tones_from_palette};
///
/// let palette = [PaletteColor { rgb: [255; 3] }, PaletteColor { rgb: [0; 3] }];
/// let tones = tones_from_palette(&palette, &MassOptions::default());
/// assert_eq!(tones.map(|tone| tone.rgb[0]), [255, 170, 85, 0]);
///
/// let inverted = MassOptions { invert: true, ..MassOptions::default() };
/// let tones = tones_from_palette(&palette, &inverted);
/// assert_eq!(tones.map(|tone| tone.rgb[0]), [0, 85, 170, 255]);
/// ```
pub fn tones_from_palette(palette: &[PaletteColor], options: &MassOptions) -> [PaletteColor; 4] {
    if palette.len() < 2 {
        return MONO;
    }
    let mut sorted = palette.to_vec();
    sorted.sort_by_key(|color| luma(color.rgb));
    let last = sorted.len() - 1;
    std::array::from_fn(|i| {
        let step = if options.invert { i } else { 3 - i };
        let position = (step * last) as f64 / 3.0;
        let lower = position.floor() as usize;
        let fraction = position - lower as f64;
        let upper = (lower + 1).min(last);
        PaletteColor {
            rgb: std::array::from_fn(|channel| {
                let a = f64::from(sorted[lower].rgb[channel]);
                let b = f64::from(sorted[upper].rgb[channel]);
                (a + (b - a) * fraction).round() as u8
            }),
        }
    })
}

/// Exact scaled Rec. 601 luma (`299 R + 587 G + 114 B` in `0..=255_000`), shared by ink
/// extraction and tone ordering so both agree on which color is darker without float rounding.
#[inline]
fn luma([r, g, b]: [u8; 3]) -> u32 {
    299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)
}

/// Settings for smoothing, ink polarity and the three cumulative ink masks of a
/// [`mass_study`].
///
/// Any value can be built. [`mass_study`] validates the fields and returns a
/// [`MassError`] for out of range values, so options edited live can be checked by
/// running a study. The defaults give broad, poster like masses with few islands.
///
/// # Examples
///
/// ```
/// use rthid_dither::mass::{MassOptions, mass_study};
///
/// // Light ink on a dark background, with sharper edges and no ellipse fit.
/// let options = MassOptions {
///     sigma: 2.0,
///     invert: true,
///     ellipses: false,
///     ..MassOptions::default()
/// };
/// let study = mass_study(&[0, 0, 0, 255, 255, 255, 255, 255], 2, 1, &options)?;
/// assert_eq!(study.indices(), [0, 3]);
/// # Ok::<(), rthid_dither::MassError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct MassOptions {
    /// Gaussian standard deviation in cells of a 450 column analysis grid. Defaults to
    /// 4.5.
    ///
    /// Narrower grids get a proportionally smaller sigma, so smoothing covers the same
    /// share of the image width. The kernel reaches four sigma on each side. Zero disables
    /// blur. Must be finite and nonnegative.
    pub sigma: f32,
    /// Base, shadow and accent thresholds on blurred ink density. Defaults to 0.25, 0.72
    /// and 0.90.
    ///
    /// A cell joins a tier when its density is at least the threshold, so higher tiers
    /// cover less area. A density of 1 means the strongest ink in the image at full
    /// opacity, the darkest visible pixel or the lightest one with
    /// [`invert`](Self::invert). Values must be finite, strictly increasing and in (0, 1].
    pub thresholds: [f32; 3],
    /// Treats light pixels as ink, for light on dark images. Defaults to off.
    ///
    /// [`tones_from_palette`] also reads this flag and then puts the darkest color in the
    /// background. Inverting the image colors and setting this flag gives the same study,
    /// up to float rounding.
    pub invert: bool,
    /// Replaces compact accent regions with their moment ellipse when the fit is close.
    /// Defaults to on.
    ///
    /// Only the accent tier changes. Long, thin, small or border touching regions keep
    /// their drawn cells, and every ellipse is clipped to the shadow tier.
    pub ellipses: bool,
}

impl Default for MassOptions {
    fn default() -> Self {
        Self {
            sigma: 4.5,
            thresholds: [0.25, 0.72, 0.90],
            invert: false,
            ellipses: true,
        }
    }
}

/// Grid of tone indices at analysis size, returned by [`mass_study`].
///
/// Index k means the cell lies inside the first k nested masks: 0 is background, 1 base,
/// 2 shadow and 3 accent. Indices describe ink density only, so they read the same with
/// or without [`MassOptions::invert`]. Colors are chosen at paint time by
/// [`rgba`](Self::rgba), which draws index i with entry i of a background first tone
/// array.
///
/// The grid is at most 450 columns wide and keeps the source aspect ratio. Fields are
/// private so the index grid always matches its dimensions.
#[derive(Debug, Clone, PartialEq)]
pub struct MassStudy {
    /// One tone index per cell in row major order.
    indices: Vec<u8>,
    /// Number of columns.
    w: usize,
    /// Number of rows.
    h: usize,
    /// Accepted accent fits in component acceptance order.
    ellipses: Vec<Ellipse>,
}

impl MassStudy {
    /// Returns the number of analysis columns.
    ///
    /// This is the source width, capped at 450. Narrower sources are never enlarged.
    pub fn w(&self) -> usize {
        self.w
    }

    /// Returns the number of analysis rows.
    ///
    /// The source height is scaled by the same factor as the width and rounded to the
    /// nearest row, with ties going to even so the result does not depend on float noise.
    /// It is never less than one, even for very wide sources.
    pub fn h(&self) -> usize {
        self.h
    }

    /// Returns the tone indices in row major order, one per cell.
    ///
    /// The slice holds [`w`](Self::w) times [`h`](Self::h) values, each from 0
    /// (background) to 3 (accent).
    pub fn indices(&self) -> &[u8] {
        &self.indices
    }

    /// Returns accepted accent ellipses in component acceptance order (ordered by each source
    /// component's topmost, then leftmost cell).
    ///
    /// Empty when [`MassOptions::ellipses`] is `false` or no accent component passes the size,
    /// border, aspect-ratio, IoU, and shadow-containment checks.
    pub fn ellipses(&self) -> &[Ellipse] {
        &self.ellipses
    }

    /// Paints the study as opaque RGBA at any output size.
    ///
    /// Each output pixel takes the cell under its top left corner, which is exact for
    /// integer scale factors and keeps flat edges without blending. Index i is drawn with
    /// `tones[i]` and full alpha. The result holds `out_w * out_h * 4` bytes in row major
    /// order. A zero width or height returns an empty buffer.
    ///
    /// # Panics
    ///
    /// Panics if `out_w * out_h * 4` overflows `usize`.
    ///
    /// # Examples
    ///
    /// ```
    /// use rthid_dither::mass::{MONO, MassOptions, mass_study};
    ///
    /// let source = [0, 0, 0, 255, 255, 255, 255, 255];
    /// let study = mass_study(&source, 2, 1, &MassOptions::default())?;
    /// // Doubling each axis turns every cell into a 2 x 2 block.
    /// let rgba = study.rgba(4, 2, &MONO);
    /// assert_eq!(rgba.len(), 4 * 2 * 4);
    /// assert_eq!(rgba[..4], [17, 17, 17, 255]);
    /// assert_eq!(rgba[8..12], [245, 245, 242, 255]);
    /// assert!(study.rgba(0, 2, &MONO).is_empty());
    /// # Ok::<(), rthid_dither::MassError>(())
    /// ```
    #[track_caller]
    pub fn rgba(&self, out_w: usize, out_h: usize, tones: &[PaletteColor; 4]) -> Vec<u8> {
        let pixels = out_w
            .checked_mul(out_h)
            .filter(|n| n.checked_mul(4).is_some())
            .unwrap_or_else(|| panic!("output {out_w}x{out_h}x4 exceeds {} bytes", usize::MAX));

        if pixels == 0 {
            return Vec::new();
        }

        let colors = tones.map(|tone| {
            let [r, g, b] = tone.rgb;
            [r, g, b, 255]
        });

        if (out_w, out_h) == (self.w, self.h) {
            return paint_unscaled(&self.indices, &colors);
        }

        assert_eq!(self.indices.len(), self.w * self.h);
        // `scaled_runs` ends in `.filter(...)`, whose `Iterator::size_hint` lower bound is `0`.
        // Calling `.collect()` directly would start from capacity 0 and reallocate (`4 -> 8 ->
        // 16 -> ...`) on every call; preallocating `min(self.w, out_w)` reserves the exact bound.
        let mut x_runs = Vec::with_capacity(self.w.min(out_w));
        x_runs.extend(scaled_runs(self.w, out_w));

        let mut rgba = Vec::<[u8; 4]>::with_capacity(pixels);
        let buf = rgba.as_mut_ptr();
        let mut written = 0usize;
        let mut cached_row: Option<(&[u8], usize)> = None;
        for (sy, y_count) in scaled_runs(self.h, out_h) {
            let row = &self.indices[sy * self.w..(sy + 1) * self.w];
            let (row_start, remaining) = match cached_row {
                // When consecutive source rows are identical (common in flat 4-tone studies),
                // `prev_start..written` already holds all previously painted copies of `row`
                // contiguously, so `avail_pixels = written - row_start` starts at multiple rows
                // instead of `1` row and often copies all `y_count` rows in a single `memcpy`.
                Some((prev_row, prev_start)) if prev_row == row => (prev_start, y_count),
                _ => {
                    let start = written;
                    assert!(start + out_w <= pixels);
                    // SAFETY: `start + out_w <= pixels <= rgba.capacity()`, and `0..start` does
                    // not overlap `start..start + out_w`.
                    let out_row = unsafe {
                        std::slice::from_raw_parts_mut(
                            buf.add(start).cast::<MaybeUninit<[u8; 4]>>(),
                            out_w,
                        )
                    };
                    paint_scaled_row(out_row, row, &x_runs, &colors);
                    written += out_w;
                    cached_row = Some((row, start));
                    (start, y_count - 1)
                }
            };
            let mut rem_pixels = remaining * out_w;
            assert!(written + rem_pixels <= pixels);
            while rem_pixels > 0 {
                let avail_pixels = written - row_start;
                let batch = rem_pixels.min(avail_pixels);
                // SAFETY: `row_start + batch <= row_start + avail_pixels == written`, so the
                // source `row_start..row_start + batch` is already initialized and strictly
                // precedes the destination `written..written + batch` within `rgba.capacity()`.
                unsafe {
                    std::ptr::copy_nonoverlapping(buf.add(row_start), buf.add(written), batch);
                }
                written += batch;
                rem_pixels -= batch;
            }
        }

        assert_eq!(written, pixels);
        // SAFETY: `written == pixels` elements of `rgba` have been initialized above.
        unsafe {
            rgba.set_len(pixels);
        }
        rgba.into_flattened()
    }
}

/// Maps 1:1 tone `indices` in `0..=3` directly into an opaque RGBA byte buffer.
///
/// # Compiler optimization notes
///
/// 1. **Power-of-two LUT bitmasking (`i & 3`):** `MassStudy::indices` is stored as `Vec<u8>`, so
///    across a struct field load LLVM only knows `i in 0..=255`, not the `0..=3` domain invariant.
///    Because panicking inside a loop is an observable side effect, an unmasked lookup forces a
///    per-pixel bounds branch and blocks auto-vectorization:
///
///    ```text
///    // Naive: emits `cmp i, #4; b.hs panic_bounds_check` per pixel -> scalar loop only
///    indices.iter().map(|&i| colors[usize::from(i)]).collect()
///
///    // Masked: `usize::from(i & 3)` is provably in `0..=3` -> 0 bounds checks, vectorizable
///    slot.write(colors[usize::from(i & 3)]);
///    ```
///
/// 2. **SIMD register LUT + interleaved store (`aarch64` NEON):** Four RGB entries fit inside a
///    16-byte register. Three `vqtbl1q_u8` instructions translate 16 tone indices in parallel, and
///    `vst4q_u8` interleaves `(R, G, B, 255)` into 64 output bytes (16 RGBA pixels) per iteration.
///
/// 3. **Direct uninitialized writes (`spare_capacity_mut`):** Writing straight into uninitialized
///    `Vec<[u8; 4]>` capacity avoids zero-initializing the output buffer before overwriting it,
///    and `Vec::into_flattened` reinterprets `Vec<[u8; 4]>` as `Vec<u8>` at zero cost.
fn paint_unscaled(indices: &[u8], colors: &[[u8; 4]; 4]) -> Vec<u8> {
    let n = indices.len();
    let mut rgba = Vec::<[u8; 4]>::with_capacity(n);
    let out = rgba.spare_capacity_mut();

    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    let (tail_in, tail_out) = {
        use std::arch::aarch64::*;
        let (in_blocks, in_tail) = indices.as_chunks::<16>();
        let (out_blocks, out_tail) = out.as_chunks_mut::<16>();
        let table =
            |channel: usize| -> [u8; 16] { std::array::from_fn(|i| colors[i & 3][channel]) };
        let r_tbl = table(0);
        let g_tbl = table(1);
        let b_tbl = table(2);
        // SAFETY: `r_tbl`, `g_tbl`, `b_tbl`, and each `block` are 16-byte arrays, and each `dst`
        // points to 16 contiguous `MaybeUninit<[u8; 4]>` slots (64 writable bytes).
        unsafe {
            let rt = vld1q_u8(r_tbl.as_ptr());
            let gt = vld1q_u8(g_tbl.as_ptr());
            let bt = vld1q_u8(b_tbl.as_ptr());
            let mask = vdupq_n_u8(3);
            let alpha = vdupq_n_u8(255);
            for (block, dst) in in_blocks.iter().zip(out_blocks) {
                let idx = vandq_u8(vld1q_u8(block.as_ptr()), mask);
                let px = uint8x16x4_t(
                    vqtbl1q_u8(rt, idx),
                    vqtbl1q_u8(gt, idx),
                    vqtbl1q_u8(bt, idx),
                    alpha,
                );
                vst4q_u8(dst.as_mut_ptr().cast::<u8>(), px);
            }
        }
        (in_tail, out_tail)
    };
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    let (tail_in, tail_out) = (indices, out);

    for (&i, slot) in tail_in.iter().zip(tail_out) {
        slot.write(colors[usize::from(i & 3)]);
    }

    // SAFETY: Every element of `0..n` was initialized by the SIMD block loop or scalar tail loop.
    unsafe {
        rgba.set_len(n);
    }
    rgba.into_flattened()
}

/// Run-length pairs `(source_index, repeat_count)` for nearest-corner scaling `0..dst -> 0..src`.
///
/// Output coordinate `i in 0..dst` maps to `(i * src) / dst`, so `source_index = s` covers
/// `ceil(s * dst / src) .. ceil((s + 1) * dst / src)`. Writing `ceil(a / src)` as
/// `(a + src - 1) / src` and seeding the remainder accumulator at `src - 1` steps through all
/// `s in 0..src` using Euclidean `(q, r) = (dst / src, dst % src)` with no wide-integer casts,
/// no per-pixel division, and at most `src` iterations. Zero-length runs (when `dst < src`) are
/// filtered out, and the emitted `repeat_count` values sum to `dst`.
///
/// Requires `src > 0` and `dst > 0`.
fn scaled_runs(src: usize, dst: usize) -> impl Iterator<Item = (usize, usize)> {
    let (q, r) = (dst / src, dst % src);
    let wrap = src - r;
    (0..src)
        .scan(src - 1, move |rem, index| {
            let count = if *rem >= wrap {
                *rem -= wrap;
                q + 1
            } else {
                *rem += r;
                q
            };
            Some((index, count))
        })
        .filter(|&(_, count)| count > 0)
}

/// Writes one scaled scanline into `out_row` using precomputed horizontal `x_runs`.
///
/// Adjacent runs whose source columns share the same tone index in `row` are merged into a single
/// contiguous fill so flat posterized regions write contiguous `[u8; 4]` blocks.
///
/// # Compiler optimization notes
///
/// - Once `(sx, count)` is stored in `x_runs: &[(usize, usize)]`, LLVM loses the link between
///   `sx` and `row.len()`, so safe `row[sx]` checks bounds on every column. Similarly, pushing via
///   `rgba.extend(repeat_n(...))` checks `Vec` capacity on every run even when `with_capacity`
///   reserved the exact frame size.
/// - Filling a pre-sliced `&mut [MaybeUninit<[u8; 4]>]` directly with `get_unchecked_mut(..).fill`
///   lowers straight to wide SIMD stores / `memset_pattern4` with no capacity or bounds branches.
///
/// Requires every `(sx, _)` in `x_runs` to satisfy `sx < row.len()` and the counts in `x_runs` to
/// sum to `out_row.len()`.
fn paint_scaled_row(
    out_row: &mut [MaybeUninit<[u8; 4]>],
    row: &[u8],
    x_runs: &[(usize, usize)],
    colors: &[[u8; 4]; 4],
) {
    let mut iter = x_runs.iter().copied();
    let Some((first_sx, mut run_len)) = iter.next() else {
        return;
    };
    // SAFETY: `x_runs` indices are generated from `0..row.len()`.
    let mut current_tone = unsafe { *row.get_unchecked(first_sx) };
    let mut offset = 0;
    for (sx, count) in iter {
        // SAFETY: `sx < row.len()`.
        let tone = unsafe { *row.get_unchecked(sx) };
        if tone == current_tone {
            run_len += count;
        } else {
            let color = MaybeUninit::new(colors[usize::from(current_tone & 3)]);
            // SAFETY: The cumulative sum of `x_runs` counts equals `out_row.len()`.
            unsafe { out_row.get_unchecked_mut(offset..offset + run_len) }.fill(color);
            offset += run_len;
            current_tone = tone;
            run_len = count;
        }
    }

    let color = MaybeUninit::new(colors[usize::from(current_tone & 3)]);
    debug_assert_eq!(offset + run_len, out_row.len());
    // SAFETY: The final run finishes `out_row` (`offset + run_len == out_row.len()`).
    unsafe { out_row.get_unchecked_mut(offset..offset + run_len) }.fill(color);
}

/// The error type for [`mass_study`], covering an empty source and invalid
/// [`MassOptions`].
///
/// Each variant carries the rejected value, so a caller can show it next to the message
/// from [`Display`](fmt::Display). A buffer whose length does not match its dimensions is a
/// caller bug and panics instead.
///
/// # Examples
///
/// ```
/// use rthid_dither::MassError;
/// use rthid_dither::mass::{MassOptions, mass_study};
///
/// let options = MassOptions { sigma: -1.0, ..MassOptions::default() };
/// let error = mass_study(&[0; 4], 1, 1, &options).unwrap_err();
/// assert_eq!(error, MassError::InvalidSigma { sigma: -1.0 });
/// assert_eq!(error.to_string(), "sigma must be finite and nonnegative, got -1");
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MassError {
    /// [`MassOptions::sigma`] is NaN, infinite or negative.
    InvalidSigma {
        /// Rejected blur sigma.
        sigma: f32,
    },
    /// [`MassOptions::thresholds`] has a value that is not finite or lies outside
    /// (0, 1], or the values are not strictly increasing.
    InvalidThresholds {
        /// Rejected cumulative mask thresholds.
        thresholds: [f32; 3],
    },
    /// The source width or height is zero.
    EmptyImage,
}

impl fmt::Display for MassError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSigma { sigma } => {
                write!(f, "sigma must be finite and nonnegative, got {sigma}")
            }
            Self::InvalidThresholds { thresholds } => {
                write!(
                    f,
                    "thresholds must be finite, strictly increasing and in (0, 1], got {thresholds:?}"
                )
            }
            Self::EmptyImage => f.write_str("source image must not be empty"),
        }
    }
}

impl std::error::Error for MassError {}

/// Builds a mass study from a `w` by `h` image of row major RGBA bytes with straight
/// alpha.
///
/// Ink is relative to the image's own darkest and lightest pixels with nonzero alpha, so
/// two color images map to exactly 0 and 1 and continuous tone images use their full
/// range. Alpha then scales each pixel's ink, and fully transparent pixels add none.
/// Uniform or fully transparent images have no visible luma contrast and give an all
/// background study.
///
/// The ink field is averaged down to at most 450 columns, blurred and cut at the three
/// [`MassOptions::thresholds`]. Each tier is then closed to bridge small gaps, trimmed to
/// its few largest regions, cleared of small enclosed holes and clipped to the tier below.
/// With [`MassOptions::ellipses`], compact accent regions are finally replaced by fitted
/// ellipses. The returned grid keeps the source aspect ratio, and
/// [`MassStudy::rgba`] paints it at any output size.
///
/// # Errors
///
/// Checks run in this order and the first failure is returned.
///
/// - [`MassError::EmptyImage`] if `w` or `h` is zero, whatever the buffer holds.
/// - [`MassError::InvalidSigma`] if the sigma is NaN, infinite or negative.
/// - [`MassError::InvalidThresholds`] if a threshold is not finite, is outside (0, 1],
///   or is not greater than the one before it.
///
/// # Panics
///
/// For a nonzero size, panics if
///
/// - `w * h * 4` overflows `usize`,
/// - `rgba.len()` is not `w * h * 4`, checked before the options, or
/// - `w` or `h` exceeds `u32::MAX`.
///
/// # Examples
///
/// ```
/// use rthid_dither::MassError;
/// use rthid_dither::mass::{MassOptions, mass_study};
///
/// // Black, white and a fully transparent pixel, without blur.
/// let rgba = [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0];
/// let options = MassOptions { sigma: 0.0, ..MassOptions::default() };
/// let study = mass_study(&rgba, 3, 1, &options)?;
/// assert_eq!((study.w(), study.h()), (3, 1));
/// assert_eq!(study.indices(), [3, 0, 0]);
///
/// assert_eq!(mass_study(&[], 0, 1, &options), Err(MassError::EmptyImage));
/// # Ok::<(), MassError>(())
/// ```
#[track_caller]
pub fn mass_study(
    rgba: &[u8],
    w: usize,
    h: usize,
    options: &MassOptions,
) -> Result<MassStudy, MassError> {
    if w == 0 || h == 0 {
        return Err(MassError::EmptyImage);
    }
    let bytes = w
        .checked_mul(h)
        .unwrap_or_else(|| panic!("image {w}x{h} exceeds {} pixels", usize::MAX))
        .checked_mul(4)
        .unwrap_or_else(|| panic!("image {w}x{h}x4 exceeds {} bytes", usize::MAX));
    assert!(
        rgba.len() == bytes,
        "rgba has {} bytes, expected {w}x{h}x4 = {bytes}",
        rgba.len()
    );
    if !(options.sigma.is_finite() && options.sigma >= 0.0) {
        return Err(MassError::InvalidSigma {
            sigma: options.sigma,
        });
    }
    let [base_t, shadow_t, accent_t] = options.thresholds;
    if !(0.0 < base_t && base_t < shadow_t && shadow_t < accent_t && accent_t <= 1.0) {
        return Err(MassError::InvalidThresholds {
            thresholds: options.thresholds,
        });
    }
    let w_u32 =
        u32::try_from(w).unwrap_or_else(|_| panic!("image width {w} exceeds {} pixels", u32::MAX));
    let h_u32 =
        u32::try_from(h).unwrap_or_else(|_| panic!("image height {h} exceeds {} pixels", u32::MAX));

    // Images are only shrunk, never enlarged. Ties go to even so results do not depend on
    // float noise, and very wide images still keep one row.
    let (aw, ah) = analysis_dimensions(w, h);
    let Some(ink) = extract_ink(rgba, options.invert) else {
        return Ok(MassStudy {
            indices: vec![0; aw * ah],
            w: aw,
            h: ah,
            ellipses: Vec::new(),
        });
    };

    // Averaging on the way down turns thin dark lines into lower density instead of
    // dropping them. When the source already fits the analysis grid, reuse `ink` directly.
    let density = if (aw, ah) == (w, h) {
        ink
    } else {
        let source =
            ImageBuffer::<Luma<f32>, _>::from_raw(w_u32, h_u32, ink).expect("validated dimensions");
        image::imageops::resize(&source, aw as u32, ah as u32, FilterType::Triangle).into_raw()
    };

    // Scale the blur to the grid width so it covers the same share of the image at any size.
    let scaled_sigma = f64::from(options.sigma) * aw as f64 / f64::from(ANALYSIS_WIDTH);
    let blurred = blur(density, aw, ah, scaled_sigma);
    let ([base, shadow, accent], ellipses) =
        masks(&blurred, aw, ah, &options.thresholds, options.ellipses);

    // The masks are nested, so counting the ones that contain a cell gives its tone index.
    let indices = tone_indices(&base, &shadow, &accent);

    Ok(MassStudy {
        indices,
        w: aw,
        h: ah,
        ellipses,
    })
}

/// Computes the capped analysis grid dimensions `(aw, ah)` for a non-empty `w` by `h` source.
///
/// Sources with `w <= ANALYSIS_WIDTH` keep `(w, h)` verbatim so [`mass_study`] can skip triangle
/// resampling. Wider sources clamp `aw` to [`ANALYSIS_WIDTH`] and scale `ah` proportionally using
/// `round_ties_even()`, clamping to at least `1` row for extreme aspect ratios.
fn analysis_dimensions(w: usize, h: usize) -> (usize, usize) {
    let max_w = ANALYSIS_WIDTH as usize;
    if max_w < w {
        let ah = ((h as f64 * max_w as f64 / w as f64).round_ties_even() as usize).max(1);
        return (max_w, ah);
    }

    (w, h)
}

/// Extracts normalized straight-alpha ink density in `[0, 1]` for each RGBA pixel.
///
/// The first pass folds Rec. 601 [`luma`] over visible pixels (`alpha > 0`) to find the image's
/// own `[lo, hi]` luma range; fully transparent pixels (`alpha == 0`) are ignored so they neither
/// widen the range nor add ink. Returns `None` when `hi <= lo` (all pixels transparent or all
/// visible pixels of equal luma), allowing [`mass_study`] to return an all-background study
/// without allocating or blurring an ink buffer. Otherwise maps each pixel's contrast (`y - lo`
/// when `invert` is `true`, `hi - y` when `false`) over `hi - lo`, weighted by `alpha / 255`.
///
/// # Compiler optimization notes
///
/// `extract_ink` runs at full source resolution `w * h` before downsampling, so its two passes
/// must auto-vectorize cleanly:
///
/// 1. **Integer `min`/`max` reductions are associative; float ones are not:** IEEE-754 `f32::min`
///    and `f32::max` depend on evaluation order for `NaN` and `-0.0`, so LLVM cannot vectorize a
///    float `fold` without `-ffast-math`. Scaling Rec. 601 luma to exact integers
///    `299 R + 587 G + 114 B` in `0..=255_000` makes `u32::min`/`u32::max` associative (unlocking
///    SIMD `umin`/`umax`) and algebraically cancels `/ 255.0` from `(hi - y) / (hi - lo)`.
///    Replacing `.filter(|p| p[3] > 0)` with branchless identity sentinels (`u32::MAX` for `lo`,
///    `0` for `hi`) converts control flow into vector selects.
///
/// 2. **Hoisting IEEE-754 divisions and keeping Pass 2 branchless:** Rust never rewrites `x / d`
///    into `x * (1.0 / d)` automatically because IEEE-754 reciprocal multiplication can differ by
///    0.5–1 ULP. Furthermore, when an `else` branch contains expensive `fdiv` instructions, LLVM's
///    `SimplifyCFG` refuses to speculate them into a branchless `select`:
///
///    ```text
///    // Naive: 3 scalar `fdiv`s + conditional branch per pixel -> 0 SIMD instructions
///    if a == 0 { 0.0 } else { (contrast / span) * (f32::from(a) / 255.0) }
///
///    // Hoisted f64 reciprocal: 0 branches, 0 inner `fdiv`s, exact `1.0_f32` at max contrast
///    // Max numerator `255_000 * 255 = 65_025_000 < 2^26` fits in `u32` and is exact in `f64`,
///    // while `a == 0` naturally multiplies by 0 to yield `+0.0_f32` without branching.
///    let scale = 1.0 / (f64::from(hi - lo) * 255.0);
///    ((contrast * u32::from(a)) as f64 * scale) as f32
///    ```
///
///    Using `f64` (53-bit mantissa) rather than `f32` for `scale` avoids the 1-ULP shortfall where
///    `x_f32 * (1.0_f32 / x_f32)` rounds to `0.99999994 < 1.0` (e.g. at `x = 49`), which would
///    otherwise drop full-ink pixels below a `1.0` threshold. Hoisting `if invert` outside the
///    loop removes the polarity branch from the inner body as well.
fn extract_ink(rgba: &[u8], invert: bool) -> Option<Vec<f32>> {
    let pixels = rgba.as_chunks::<4>().0;
    let mut lo = u32::MAX;
    let mut hi = 0u32;
    for &[r, g, b, a] in pixels {
        let y = luma([r, g, b]);
        lo = lo.min(if a > 0 { y } else { u32::MAX });
        hi = hi.max(if a > 0 { y } else { 0 });
    }

    if hi <= lo {
        return None;
    }

    let scale = 1.0 / (f64::from(hi - lo) * 255.0);
    let mut ink = Vec::with_capacity(pixels.len());
    let out = ink.spare_capacity_mut();
    if invert {
        for (slot, &[r, g, b, a]) in out.iter_mut().zip(pixels) {
            let contrast = luma([r, g, b]).saturating_sub(lo);
            slot.write(((contrast * u32::from(a)) as f64 * scale) as f32);
        }
    } else {
        for (slot, &[r, g, b, a]) in out.iter_mut().zip(pixels) {
            let contrast = hi.saturating_sub(luma([r, g, b]));
            slot.write(((contrast * u32::from(a)) as f64 * scale) as f32);
        }
    }
    // SAFETY: `out` and `pixels` have equal length `pixels.len()`, and every slot in
    // `0..pixels.len()` was initialized by the loop above.
    unsafe {
        ink.set_len(pixels.len());
    }
    Some(ink)
}

/// Mirrors an out of range position back inside `0..len` without repeating the edge cell.
///
/// Positions fold with a period of `2 * (len - 1)`, so any distance works, including
/// kernels wider than the image. A single cell axis always maps to that cell.
///
/// ```text
/// len 4   position  -3 -2 -1 | 0 1 2 3 | 4 5 6
///         reads      3  2  1 | 0 1 2 3 | 2 1 0
/// ```
fn reflect(position: i64, len: usize) -> usize {
    if len == 1 {
        return 0;
    }

    let period = 2 * (len as i64 - 1);
    let p = position.rem_euclid(period);
    p.min(period - p) as usize
}

/// Blurs a row-major `w` by `h` density grid with a separable Gaussian of `sigma` cells,
/// reusing and returning the `density` buffer.
///
/// The kernel is cut off at four sigma and normalized via [`gaussian_half_kernel`], so a uniform
/// field keeps its value. Each pass reads past the edges through [`reflect`]. Results are clamped
/// to `[0.0, 1.0]` because float rounding can push density slightly past one. A zero `sigma`
/// returns `density` untouched without allocating intermediate buffers.
///
/// ```text
/// weight[k] = exp(-k^2 / (2 sigma^2)) / sum,  k in -r..=r,  r = ceil(4 sigma)
///
/// rows first        then columns over the row results
/// . . . . .         . . w . .
/// w w x w w   ->    . . x . .
/// . . . . .         . . w . .
/// x is the cell being computed and w its weighted neighbors
/// ```
///
/// # Compiler optimization notes
///
/// - **Keeping `f64` accumulators for `f32` exactness:** Accumulating up to 37 `f32` taps drifts
///   by 1–3 `f32` ULPs on uniform inputs (e.g. `0.75 -> 0.7499999`), whereas `f64`'s 53-bit
///   mantissa keeps rounding noise `< 2e-15` so casting back `as f32` preserves uniform fields
///   bit-for-bit.
/// - **Symmetric folding + hardware FMA (`mul_add`):** Since `weight[-d] == weight[d]`, pairing
///   neighbors before multiplying halves the tap count (`r` multiply-adds instead of `2r + 1`):
///
///   ```text
///   // Unfolded: 2r + 1 multiplies + 2r + 1 separate `fadd` instructions (unfused in IEEE-754)
///   for k in 0..=2 * r { sum[x] += kernel[k] * padded[x + k]; }
///
///   // Folded + FMA: seed from `d = 0`, then `r` hardware `fmla` instructions
///   sum[x] = center * padded[r + x];
///   for d in 1..=r { sum[x] = half[d - 1].mul_add(padded[r - d + x] + padded[r + d + x], sum[x]); }
///   ```
///
///   Seeding `horizontal`'s uninitialized spare capacity and `sums` directly from the `d = 0`
///   center tap also eliminates upfront `vec![0.0; w * h]` and per-row `sums.fill(0.0)` zeroing.
/// - **Contiguous interior copy vs. border gather:** Gathering the entire padded row through an
///   index table (`row[padded_x[i]]`) forces scalar loads and per-element bounds checks. Only the
///   `r` left and `r` right border slots need indirect reflection; the interior `padded[r..r + w]`
///   is a straight slice conversion (`f32 -> f64`) that vectorizes with wide SIMD widening.
/// - **Precomputing `padded_y` row offsets:** `reflect` calls `rem_euclid` (a signed hardware
///   division `sdiv`). Tabulating `reflect(y, h) * w` once for `-r..h + r` removes `h * (2r + 1)`
///   divisions from the vertical pass.
fn blur(mut density: Vec<f32>, w: usize, h: usize, sigma: f64) -> Vec<f32> {
    if sigma == 0.0 {
        return density;
    }
    assert_eq!(density.len(), w * h);
    let radius = (4.0 * sigma).ceil() as i64;
    let r = radius as usize;
    let (center, half) = gaussian_half_kernel(sigma, r);

    let left_x: Vec<usize> = (-radius..0).map(|x| reflect(x, w)).collect();
    let right_x: Vec<usize> = (w as i64..w as i64 + radius)
        .map(|x| reflect(x, w))
        .collect();
    let mut padded = vec![0.0; w + 2 * r];
    let mut horizontal = Vec::<f64>::with_capacity(density.len());

    for (row, dest_uninit) in density
        .chunks_exact(w)
        .zip(horizontal.spare_capacity_mut().chunks_exact_mut(w))
    {
        for (slot, &x) in padded[..r].iter_mut().zip(&left_x) {
            // SAFETY: `reflect(x, w) < w == row.len()`.
            *slot = f64::from(unsafe { *row.get_unchecked(x) });
        }
        for (slot, &v) in padded[r..r + w].iter_mut().zip(row) {
            *slot = f64::from(v);
        }
        for (slot, &x) in padded[r + w..].iter_mut().zip(&right_x) {
            // SAFETY: `reflect(x, w) < w == row.len()`.
            *slot = f64::from(unsafe { *row.get_unchecked(x) });
        }

        for (slot, &c) in dest_uninit.iter_mut().zip(&padded[r..r + w]) {
            slot.write(center * c);
        }
        // SAFETY: All `w` elements of `dest_uninit` were just initialized above.
        let dest =
            unsafe { std::slice::from_raw_parts_mut(dest_uninit.as_mut_ptr().cast::<f64>(), w) };
        for (d, &weight) in (1..=r).zip(&half) {
            // SAFETY: `1 <= d <= r` and `padded.len() == w + 2 * r`, so both `r - d..r - d + w`
            // and `r + d..r + d + w` lie within `0..padded.len()`.
            let (left, right) = unsafe {
                (
                    padded.get_unchecked(r - d..r - d + w),
                    padded.get_unchecked(r + d..r + d + w),
                )
            };
            for ((sum, &l), &rv) in dest.iter_mut().zip(left).zip(right) {
                *sum = weight.mul_add(l + rv, *sum);
            }
        }
    }
    // SAFETY: `density.len() == w * h`, so `chunks_exact_mut(w)` initialized every element.
    unsafe {
        horizontal.set_len(density.len());
    }

    let padded_y: Vec<usize> = (-radius..h as i64 + radius)
        .map(|y| reflect(y, h) * w)
        .collect();
    let mut sums = vec![0.0; w];
    for (y, row) in density.chunks_exact_mut(w).enumerate() {
        let center_start = padded_y[y + r];
        // SAFETY: `center_start = ry * w` with `ry < h`, and `horizontal.len() == w * h`.
        let center_row = unsafe { horizontal.get_unchecked(center_start..center_start + w) };
        for (sum, &c) in sums.iter_mut().zip(center_row) {
            *sum = center * c;
        }
        for (d, &weight) in (1..=r).zip(&half) {
            // SAFETY: `1 <= d <= r` and `y < h`, so `y + r - d` and `y + r + d` are in
            // `0..h + 2 * r == padded_y.len()`, and each stored row offset `+ w <= w * h`.
            let (top, bot) = unsafe {
                let ts = *padded_y.get_unchecked(y + r - d);
                let bs = *padded_y.get_unchecked(y + r + d);
                (
                    horizontal.get_unchecked(ts..ts + w),
                    horizontal.get_unchecked(bs..bs + w),
                )
            };
            for ((sum, &t), &b) in sums.iter_mut().zip(top).zip(bot) {
                *sum = weight.mul_add(t + b, *sum);
            }
        }
        for (pixel, &sum) in row.iter_mut().zip(&sums) {
            *pixel = sum.clamp(0.0, 1.0) as f32;
        }
    }
    density
}

/// Normalized symmetric 1D Gaussian weights: `(center_weight, positive_offset_weights[1..=radius])`
/// where `center_weight + 2 * sum(positive_offset_weights) == 1`.
fn gaussian_half_kernel(sigma: f64, radius: usize) -> (f64, Vec<f64>) {
    let inv_sigma = 1.0 / sigma;
    let half_raw: Vec<f64> = (1..=radius)
        .map(|offset| (-0.5 * (offset as f64 * inv_sigma).powi(2)).exp())
        .collect();
    let inv_sum = 1.0 / (1.0 + 2.0 * half_raw.iter().sum::<f64>());
    (
        inv_sum,
        half_raw
            .into_iter()
            .map(|weight| weight * inv_sum)
            .collect(),
    )
}

/// Cuts the blurred density at each threshold and returns the cleaned base, shadow and
/// accent masks, each nested inside the one before it.
///
/// Every tier goes through [`Mask::clean_with`] on its own raw threshold mask and is then
/// clipped to the tier below. Closing radius is three cells at 450 columns, so grids of
/// 75 columns or fewer skip closing. Regions smaller than 0.3 percent of the grid are
/// dropped, and base, shadow and accent keep at most 3, 6 and 5 regions. Accent allows
/// regions half as small so small dark accents survive. Holes up to 0.3 percent of the
/// grid are filled in every tier.
///
/// The accent cap applies before [`Mask::fit_ellipses_with`]. An ellipse can merge nearby blobs,
/// so the count usually stays within the cap. It is not a hard bound, since clipping an
/// ellipse to the shadow tier could split it.
///
/// ```text
/// density >= base     . . # # # # # . .
/// density >= shadow   . . . # # # . . .
/// density >= accent   . . . . # . . . .
///                     -----------------
/// tone index          0 0 1 2 3 2 1 0 0   (sum of masks per cell)
/// ```
fn masks(
    density: &[f32],
    w: usize,
    h: usize,
    thresholds: &[f32; 3],
    ellipses: bool,
) -> ([Mask; 3], Vec<Ellipse>) {
    let area = (w * h) as f64;
    let radius = (3.0 * w as f64 / f64::from(ANALYSIS_WIDTH)).round_ties_even() as usize;
    // The minimum area rounds up and the hole limit rounds down, so both limits err
    // toward keeping the image as drawn.
    let max_hole = (0.003 * area).floor() as usize;
    let mut scratch = Scratch::default();
    let mut clean_tier = |threshold: f32, min_share: f64, cap: usize| {
        Mask::from_threshold(density, w, h, threshold).clean_with(
            radius,
            (min_share * area).ceil() as usize,
            cap,
            max_hole,
            &mut scratch,
        )
    };

    // Each tier is cleaned on its own threshold before it is clipped to the tier below.
    // The region cap counts regions of the tier itself. Clipping only removes cells,
    // which keeps the tiers nested.
    let base = clean_tier(thresholds[0], 0.003, 3);
    let shadow = clean_tier(thresholds[1], 0.003, 6).clip(&base);
    let accent_clipped = clean_tier(thresholds[2], 0.0015, 5).clip(&shadow);
    let (accent, accepted) = if ellipses {
        accent_clipped.fit_ellipses_with(&shadow, &mut scratch)
    } else {
        (accent_clipped, Vec::new())
    };

    ([base, shadow, accent], accepted)
}

/// Unpacks 8 bits of `byte` into 8 little-endian `0`/`1` byte lanes of a `u64` (SWAR).
///
/// # How collision-free SWAR bit spreading works
///
/// Spreading all 8 bits in one multiply (`byte as u64 * M`) causes adjacent bit copies to overlap
/// and carry into neighboring lanes when `byte == 0xFF`. Splitting `byte` into two 4-bit nibbles
/// placed in the low and high 32-bit halves (`lo4 | (hi4 << 32)`) and multiplying by
/// `0x0020_4081 = 1 + (1 << 7) + (1 << 14) + (1 << 21)` leaves 3 guaranteed zero bits between
/// every shifted 4-bit copy so carries are impossible:
///
/// ```text
/// nibble n = [b3 b2 b1 b0]  (occupies bits 0..=3)
/// n * 0x0020_4081:
///   bits  0..=3 : [b3 b2 b1 b0]  -> bit  0 holds b0
///   bits  4..=6 : 000 (guard)
///   bits  7..=10: [b3 b2 b1 b0]  -> bit  8 holds b1
///   bits 11..=13: 000 (guard)
///   bits 14..=17: [b3 b2 b1 b0]  -> bit 16 holds b2
///   bits 18..=20: 000 (guard)
///   bits 21..=24: [b3 b2 b1 b0]  -> bit 24 holds b3  (max bit 24 < 32, never spills into hi4)
///
/// Masking with `0x0101_0101_0101_0101` isolates `[b0, b1, b2, b3, b4, b5, b6, b7]` as 8 `u8`
/// lanes inside one `u64`, so `unpack_byte(b) + unpack_byte(s) + unpack_byte(a)` sums 8 cells
/// across all 3 masks in two 64-bit integer additions.
/// ```
#[inline]
fn unpack_byte(byte: u8) -> u64 {
    let split = u64::from(byte & 0x0F) | (u64::from(byte >> 4) << 32);
    split.wrapping_mul(0x0020_4081) & 0x0101_0101_0101_0101
}

/// Sums the three nested bit-packed masks per cell into a row-major `w * h` tone index buffer.
fn tone_indices(base: &Mask, shadow: &Mask, accent: &Mask) -> Vec<u8> {
    let (w, h, stride) = (base.w, base.h, base.stride);
    debug_assert_eq!((shadow.w, shadow.h), (w, h));
    debug_assert_eq!((accent.w, accent.h), (w, h));
    let len = w * h;
    let mut indices = Vec::<u8>::with_capacity(len);
    let out_ptr = indices.as_mut_ptr();
    let full_words = w / 64;
    let rem_cells = w % 64;
    let rem_full_bytes = rem_cells / 8;
    let rem_tail_bits = rem_cells % 8;

    for y in 0..h {
        let row_off = y * stride;
        // SAFETY: `y < h` and each iteration writes `full_words * 64 + rem_full_bytes * 8 +
        // rem_tail_bits == w` bytes into `y * w..(y + 1) * w` within `indices.capacity() == w * h`.
        unsafe {
            let mut dst = out_ptr.add(y * w);
            for wi in 0..full_words {
                let bb = (*base.words.get_unchecked(row_off + wi)).to_le_bytes();
                let sb = (*shadow.words.get_unchecked(row_off + wi)).to_le_bytes();
                let ab = (*accent.words.get_unchecked(row_off + wi)).to_le_bytes();
                for k in 0..8 {
                    let sum8 = (unpack_byte(bb[k]) + unpack_byte(sb[k]) + unpack_byte(ab[k]))
                        .to_le_bytes();
                    std::ptr::copy_nonoverlapping(sum8.as_ptr(), dst, 8);
                    dst = dst.add(8);
                }
            }
            if rem_cells > 0 {
                let last = row_off + full_words;
                let bb = (*base.words.get_unchecked(last)).to_le_bytes();
                let sb = (*shadow.words.get_unchecked(last)).to_le_bytes();
                let ab = (*accent.words.get_unchecked(last)).to_le_bytes();
                for k in 0..rem_full_bytes {
                    let sum8 = (unpack_byte(bb[k]) + unpack_byte(sb[k]) + unpack_byte(ab[k]))
                        .to_le_bytes();
                    std::ptr::copy_nonoverlapping(sum8.as_ptr(), dst, 8);
                    dst = dst.add(8);
                }
                if rem_tail_bits > 0 {
                    let k = rem_full_bytes;
                    let sum8 = (unpack_byte(bb[k]) + unpack_byte(sb[k]) + unpack_byte(ab[k]))
                        .to_le_bytes();
                    std::ptr::copy_nonoverlapping(sum8.as_ptr(), dst, rem_tail_bits);
                }
            }
        }
    }

    // SAFETY: Every row `0..h` initialized `w` bytes, totaling `w * h == len` bytes.
    unsafe {
        indices.set_len(len);
    }
    indices
}

/// Bitmask retaining the valid `w % 64` low bits in the last `u64` word of a row.
#[inline]
fn tail_mask(w: usize) -> u64 {
    let rem = w & 63;
    if rem == 0 {
        u64::MAX
    } else {
        (1u64 << rem) - 1
    }
}

/// Sets bits `left..right` (`0 <= left < right`) to `1` in a bit-packed row.
#[inline]
fn set_bit_range(row: &mut [u64], left: usize, right: usize) {
    debug_assert!(left < right);
    let (l_wi, l_bi) = (left >> 6, left & 63);
    let (r_wi, r_bi) = ((right - 1) >> 6, (right - 1) & 63);
    let lo_mask = !0u64 << l_bi;
    let hi_mask = !0u64 >> (63 - r_bi);
    if l_wi == r_wi {
        row[l_wi] |= lo_mask & hi_mask;
    } else {
        row[l_wi] |= lo_mask;
        row[l_wi + 1..r_wi].fill(u64::MAX);
        row[r_wi] |= hi_mask;
    }
}

/// Clears bits `left..right` (`0 <= left < right`) to `0` in a bit-packed row.
#[inline]
fn clear_bit_range(row: &mut [u64], left: usize, right: usize) {
    debug_assert!(left < right);
    let (l_wi, l_bi) = (left >> 6, left & 63);
    let (r_wi, r_bi) = ((right - 1) >> 6, (right - 1) & 63);
    let lo_mask = !0u64 << l_bi;
    let hi_mask = !0u64 >> (63 - r_bi);
    if l_wi == r_wi {
        row[l_wi] &= !(lo_mask & hi_mask);
    } else {
        row[l_wi] &= !lo_mask;
        row[l_wi + 1..r_wi].fill(0);
        row[r_wi] &= !hi_mask;
    }
}

/// Sets bits `left..right` in `row` where `shadow_row` also has `1` bits.
#[inline]
fn set_bit_range_clipped(row: &mut [u64], shadow_row: &[u64], left: usize, right: usize) {
    debug_assert!(left < right);
    let (l_wi, l_bi) = (left >> 6, left & 63);
    let (r_wi, r_bi) = ((right - 1) >> 6, (right - 1) & 63);
    let lo_mask = !0u64 << l_bi;
    let hi_mask = !0u64 >> (63 - r_bi);
    if l_wi == r_wi {
        row[l_wi] |= shadow_row[l_wi] & lo_mask & hi_mask;
    } else {
        row[l_wi] |= shadow_row[l_wi] & lo_mask;
        for (dst, &s) in row[l_wi + 1..r_wi]
            .iter_mut()
            .zip(&shadow_row[l_wi + 1..r_wi])
        {
            *dst |= s;
        }
        row[r_wi] |= shadow_row[r_wi] & hi_mask;
    }
}

/// Counts `1` bits in `left..right` (`0 <= left < right`) within a bit-packed row.
#[inline]
fn count_bits_in_range(row: &[u64], left: usize, right: usize) -> usize {
    debug_assert!(left < right);
    let (l_wi, l_bi) = (left >> 6, left & 63);
    let (r_wi, r_bi) = ((right - 1) >> 6, (right - 1) & 63);
    let lo_mask = !0u64 << l_bi;
    let hi_mask = !0u64 >> (63 - r_bi);
    if l_wi == r_wi {
        (row[l_wi] & lo_mask & hi_mask).count_ones() as usize
    } else {
        let mut total = (row[l_wi] & lo_mask).count_ones() as usize;
        for &word in &row[l_wi + 1..r_wi] {
            total += word.count_ones() as usize;
        }
        total + (row[r_wi] & hi_mask).count_ones() as usize
    }
}

/// Horizontal half-open span `(y, left, right)` within row `y`.
type RowSpan = (u32, u32, u32);

/// Reusable scratch buffers shared across morphology, component filtering, and hole filling.
///
/// Sharing one `Scratch` across all three tiers (`base`, `shadow`, `accent`) replaces ~140
/// short-lived `Vec` allocations per [`mass_study`] call (6 morphology passes + 3 component passes
/// + 3 hole-fill passes + ellipse fitting) with a single set of L1-cache-resident buffers.
#[derive(Default)]
struct Scratch {
    /// Cached `(radius, half_widths)` table for disk morphology.
    extents: Option<(usize, Vec<usize>)>,
    /// Working bitset buffer A for horizontal dilation doubling.
    morph_a: Vec<u64>,
    /// Working bitset buffer B for horizontal dilation doubling.
    morph_b: Vec<u64>,
    /// Visited bitset for scanline flood fills.
    seen: Vec<u64>,
    /// DFS seed stack `(y, x)` for scanline flood fills.
    stack: Vec<(u32, u32)>,
    /// Flat `(y, left, right)` span arena across components or holes.
    spans: Vec<RowSpan>,
    /// Metadata for candidate foreground components meeting `min_area`.
    regions: Vec<RegionMeta>,
}

/// Metadata for one eight-connected foreground component stored in [`Scratch::spans`].
struct RegionMeta {
    /// Total cell count across all horizontal spans of the component.
    area: usize,
    /// Row-major index `y * w + x` of the component's topmost-leftmost cell.
    first: usize,
    /// Start index in [`Scratch::spans`].
    span_start: usize,
    /// End index (exclusive) in [`Scratch::spans`].
    span_end: usize,
}

/// Row-padded `w` by `h` binary mask packed into 64-bit words (`stride = w.div_ceil(64)`).
///
/// Bit `x & 63` of `words[y * stride + (x >> 6)]` is `1` for foreground (`true`). Unused trailing
/// bits in the final word of each row are always `0`, preserving direct `PartialEq` comparison.
///
/// Packing 1 bit per cell instead of `Vec<bool>` (1 byte per cell) shrinks a `450 x 250` mask from
/// `112.5 KB` to `16 KB` (fitting in L1 data cache) and lets bitwise operations, shifts, `popcnt`,
/// and `trailing_zeros` / `leading_zeros` process 64 cells per register instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mask {
    /// Row-padded foreground bitset.
    words: Vec<u64>,
    /// Number of `u64` words per row (`w.div_ceil(64)`).
    stride: usize,
    /// Grid width in cells.
    w: usize,
    /// Grid height in cells.
    h: usize,
}

/// One accent component accepted for moment-ellipse replacement by [`fit_component`].
struct AcceptedFit {
    /// Row-sorted `(y, left, right)` spans of the original accent component, cleared before
    /// painting any ellipses so a later removal never erases cells painted by an earlier ellipse.
    original: Vec<RowSpan>,
    /// `(y, left, right)` spans covered by the rasterized ellipse prior to shadow clipping.
    painted: Vec<RowSpan>,
    /// Geometric ellipse parameters recorded in [`MassStudy::ellipses`].
    ellipse: Ellipse,
}

impl Mask {
    /// Allocates an all-background (`false`) `w` by `h` mask.
    fn empty(w: usize, h: usize) -> Self {
        let stride = w.div_ceil(64);
        Self {
            words: vec![0u64; stride * h],
            stride,
            w,
            h,
        }
    }

    /// Builds a `w` by `h` bit-packed mask marking every cell whose `density >= threshold`.
    fn from_threshold(density: &[f32], w: usize, h: usize, threshold: f32) -> Self {
        assert_eq!(density.len(), w * h);
        let stride = w.div_ceil(64);
        if stride == 0 || h == 0 {
            return Self {
                words: Vec::new(),
                stride,
                w,
                h,
            };
        }
        let mut words = vec![0u64; stride * h];
        for (density_row, word_row) in density.chunks_exact(w).zip(words.chunks_exact_mut(stride)) {
            for (chunk, slot) in density_row.chunks(64).zip(word_row.iter_mut()) {
                *slot = pack_threshold_chunk(chunk, threshold);
            }
        }
        Self {
            words,
            stride,
            w,
            h,
        }
    }

    /// Simplifies one threshold mask into a few solid regions using shared `scratch` buffers.
    ///
    /// Closing (dilate, then erode by the same disk) bridges gaps narrower than the disk.
    /// Then the largest eight-connected regions of at least `min_area` cells are kept, up to
    /// `cap` of them. Last, four-connected background holes of at most `max_hole` cells that
    /// do not touch the border are filled. Dropped islands inside a kept region become part
    /// of its hole and can be filled.
    fn clean_with(
        self,
        radius: usize,
        min_area: usize,
        cap: usize,
        max_hole: usize,
        scratch: &mut Scratch,
    ) -> Self {
        self.close_with(radius, scratch)
            .keep_largest_with(min_area, cap, scratch)
            .fill_small_holes_with(max_hole, scratch)
    }

    /// Closes narrow gaps by dilating and then eroding with the same disk `radius`.
    /// Returns `self` without allocating when `radius == 0`.
    fn close_with(self, radius: usize, scratch: &mut Scratch) -> Self {
        if radius != 0 {
            return self
                .morphology_with(radius, true, scratch)
                .morphology_with(radius, false, scratch);
        }
        self
    }

    /// Retains up to `cap` largest eight-connected foreground regions of at least `min_area`
    /// cells, breaking area ties by earliest cell index in row-major scan order.
    ///
    /// # Compiler & algorithmic optimization notes
    ///
    /// 1. **Flat span arena + `O(1)` speckle rewind:** Instead of allocating a `Vec<usize>` of
    ///    every cell index for every 1-pixel noise speckle (`Vec<Vec<usize>>`), horizontal spans
    ///    append into `scratch.spans`. Components smaller than `min_area` simply call
    ///    `scratch.spans.truncate(span_start)`, reclaiming memory in `O(1)` with zero heap churn.
    ///
    /// 2. **`O(K)` unstable partial selection (`select_nth_unstable_by_key`):**
    ///
    ///    ```text
    ///    // Naive: full O(K log K) stable driftsort (allocates merge scratch + ~8k lines of asm)
    ///    regions.sort_by_key(|r| (Reverse(r.area), r.first));
    ///    regions.truncate(cap);
    ///
    ///    // Partial selection: `r.first` is unique per disjoint region, so keys never tie and
    ///    // sort stability is redundant; introselect partitions the top `cap` (3..=6) in O(K).
    ///    regions.select_nth_unstable_by_key(cap - 1, |r| (Reverse(r.area), r.first));
    ///    regions.truncate(cap);
    ///    ```
    fn keep_largest_with(self, min_area: usize, cap: usize, scratch: &mut Scratch) -> Self {
        let (w, h, stride) = (self.w, self.h, self.stride);
        if cap == 0 || w == 0 || h == 0 {
            return Self::empty(w, h);
        }
        scratch.seen.clear();
        scratch.seen.resize(stride * h, 0);
        scratch.spans.clear();
        scratch.regions.clear();

        for y in 0..h {
            let row_off = y * stride;
            for wi in 0..stride {
                let mut avail = self.words[row_off + wi] & !scratch.seen[row_off + wi];
                while avail != 0 {
                    let x = (wi << 6) + avail.trailing_zeros() as usize;
                    let span_start = scratch.spans.len();
                    let mut area = 0usize;
                    self.flood_spans::<true, true>(
                        y,
                        x,
                        &mut scratch.seen,
                        &mut scratch.stack,
                        |sy, left, right| {
                            area += right - left;
                            scratch.spans.push((sy as u32, left as u32, right as u32));
                        },
                    );
                    if area >= min_area {
                        scratch.regions.push(RegionMeta {
                            area,
                            first: y * w + x,
                            span_start,
                            span_end: scratch.spans.len(),
                        });
                    } else {
                        scratch.spans.truncate(span_start);
                    }
                    avail = self.words[row_off + wi] & !scratch.seen[row_off + wi];
                }
            }
        }

        if scratch.regions.len() > cap {
            scratch
                .regions
                .select_nth_unstable_by_key(cap - 1, |r| (std::cmp::Reverse(r.area), r.first));
            scratch.regions.truncate(cap);
        }

        let mut out = Self::empty(w, h);
        for region in &scratch.regions {
            for &(sy, left, right) in &scratch.spans[region.span_start..region.span_end] {
                let sy = sy as usize;
                set_bit_range(
                    &mut out.words[sy * stride..(sy + 1) * stride],
                    left as usize,
                    right as usize,
                );
            }
        }
        out
    }

    /// Intersects `self` with `parent` in place and returns the clipped mask.
    fn clip(mut self, parent: &Self) -> Self {
        debug_assert_eq!((self.w, self.h), (parent.w, parent.h));
        for (word, &p) in self.words.iter_mut().zip(&parent.words) {
            *word &= p;
        }
        self
    }

    /// Replaces each compact accent component with its moment ellipse when the ellipse is a
    /// close fit, and returns the updated accent mask and accepted fits.
    ///
    /// The ellipse has the same centroid and covariance as the component's cell centers.
    /// Components with fewer than five cells, touching the border, or with zero minor axis
    /// variance are kept as drawn. Accepted ellipses are painted clipped to `shadow`, so the
    /// masks stay nested. Rejected components keep their cells.
    ///
    /// ```text
    ///   . # # # .       center = mean of cell centers
    ///   # # # # #       a = 2 sqrt(major variance), b = 2 sqrt(minor variance)
    ///   # # . # #  ->   major axis at theta = atan2(2 sxy, sxx - syy) / 2
    ///   . # # # .
    ///
    /// accept if  a / b <= 3
    ///       and  |E and C| / |E or C|  >= 0.74   (E ellipse cells, C component)
    ///       and  |E and shadow| / |E|  >= 0.98
    /// ```
    fn fit_ellipses_with(mut self, shadow: &Self, scratch: &mut Scratch) -> (Self, Vec<Ellipse>) {
        debug_assert_eq!((self.w, self.h), (shadow.w, shadow.h));
        let accepted: Vec<AcceptedFit> = self
            .component_spans(scratch)
            .into_iter()
            .filter_map(|(spans, area)| fit_component(spans, area, shadow))
            .collect();
        let stride = self.stride;
        // Clear every accepted component before painting so later fits cannot erase earlier ellipses.
        for fit in &accepted {
            for &(y, left, right) in &fit.original {
                let y = y as usize;
                clear_bit_range(
                    &mut self.words[y * stride..(y + 1) * stride],
                    left as usize,
                    right as usize,
                );
            }
        }
        let fits = accepted
            .into_iter()
            .map(|fit| {
                for (y, left, right) in fit.painted {
                    let y = y as usize;
                    set_bit_range_clipped(
                        &mut self.words[y * stride..(y + 1) * stride],
                        &shadow.words[y * stride..(y + 1) * stride],
                        left as usize,
                        right as usize,
                    );
                }
                fit.ellipse
            })
            .collect();
        (self, fits)
    }

    /// Grows (`dilate = true`) or shrinks (`dilate = false`) the mask by a disk of `radius` cells.
    ///
    /// A cell turns on under dilation when any cell of the disk around it is `true`, and turns
    /// off under erosion when any cell of the disk around it is `false`. Both reduce to testing
    /// whether the disk covers at least one target bit (`cell == dilate`), flipping the resulting
    /// hit bitset once at the end for erosion.
    ///
    /// # Compiler & SWAR optimization notes
    ///
    /// - **Zero-padding equals edge clamping:** Clamping `x + dx` outside `0..w` lands on `0` or
    ///   `w - 1`, which already belong to `[x - e, x + e]` for any `x in 0..w` and `e >= 0`.
    ///   Zero-filled shifts therefore produce the exact same hits without border replication.
    /// - **Incremental binary-doubling horizontal shifts:** Stepping `dy` backwards from
    ///   `min(radius, h - 1)` down to `0` visits nondecreasing chord half-widths `e`. Instead of
    ///   recomputing `[x - e, x + e]` from scratch for each `dy`, `morph_a` expands its horizontal
    ///   reach `r -> r + step` incrementally via `step = min(need - r, r + 1, 63)` (`1, 2, 4, ...`):
    ///
    ///   ```text
    ///   reach = 0:  {0}
    ///   step  = 1:  {-1} U {0} U {+1}           = [-1..=1]   (reach = 1)
    ///   step  = 2:  [-3..=-1] U [-1..=1] U [1..=3] = [-3..=3] (reach = 3, in 2 shifts!)
    ///   ```
    ///
    ///   Keeping `step <= r + 1` ensures every distance `d in 0..=r + step` decomposes into two
    ///   same-sign steps (`d = d1 + d2` with `0 <= d1 <= r`, `d2 in {0, step}`), so intermediate
    ///   positions never step past `w`, get clipped by `tail_mask`, and fail to shift back inside.
    /// - **Flat 1D slice vertical ORs:** Rather than a short per-row inner loop of length
    ///   `stride` (`3..=8` words, too short for wide SIMD unrolling), `hits[..span]` and
    ///   `morph_a[dy * stride..]` are combined as a single contiguous slice of `stride * (h - dy)`
    ///   `u64` words, which LLVM unrolls into 512-cell-per-iteration SIMD `orr` instructions.
    fn morphology_with(&self, radius: usize, dilate: bool, scratch: &mut Scratch) -> Self {
        let (w, h, stride) = (self.w, self.h, self.stride);
        if radius == 0 || w == 0 || h == 0 {
            return self.clone();
        }
        let tail = tail_mask(w);
        if scratch
            .extents
            .as_ref()
            .is_none_or(|&(cached_r, _)| cached_r != radius)
        {
            let r2 = radius * radius;
            let table = (0..=radius)
                .map(|dy| ((r2 - dy * dy) as f64).sqrt().round_ties_even() as usize)
                .collect();
            scratch.extents = Some((radius, table));
        }
        let extents = &scratch.extents.as_ref().unwrap().1;

        let total_words = stride * h;
        scratch.morph_a.clear();
        if dilate {
            scratch.morph_a.extend_from_slice(&self.words);
        } else {
            scratch.morph_a.resize(total_words, 0);
            for (src_row, dst_row) in self
                .words
                .chunks_exact(stride)
                .zip(scratch.morph_a.chunks_exact_mut(stride))
            {
                for (d, &s) in dst_row[..stride - 1].iter_mut().zip(&src_row[..stride - 1]) {
                    *d = !s;
                }
                dst_row[stride - 1] = !src_row[stride - 1] & tail;
            }
        }
        scratch.morph_b.resize(total_words, 0);

        let mut hits = vec![0u64; total_words];
        let mut reach = 0usize;
        for dy in (0..=radius.min(h - 1)).rev() {
            let need = extents[dy];
            while reach < need {
                let step = (need - reach).min(reach + 1).min(63);
                dilate_rows_horiz(&scratch.morph_a, &mut scratch.morph_b, stride, tail, step);
                std::mem::swap(&mut scratch.morph_a, &mut scratch.morph_b);
                reach += step;
            }
            if dy == 0 {
                for (hit, &c) in hits.iter_mut().zip(&scratch.morph_a) {
                    *hit |= c;
                }
            } else {
                let span = (h - dy) * stride;
                let off = dy * stride;
                for (hit, &c) in hits[..span].iter_mut().zip(&scratch.morph_a[off..]) {
                    *hit |= c;
                }
                for (hit, &c) in hits[off..].iter_mut().zip(&scratch.morph_a[..span]) {
                    *hit |= c;
                }
            }
        }

        if !dilate {
            for row in hits.chunks_exact_mut(stride) {
                for word in &mut row[..stride - 1] {
                    *word = !*word;
                }
                row[stride - 1] = !row[stride - 1] & tail;
            }
        }

        Self {
            words: hits,
            stride,
            w,
            h,
        }
    }

    /// Bit-parallel scanline flood fill from `(first_y, first_x)` over cells equal to `TARGET`,
    /// calling `on_span(y, left, right)` once for each maximal horizontal span `left..right` in
    /// row `y`.
    ///
    /// `DIAGONAL` selects eight-connectivity (`true`) vs. four-connectivity (`false`).
    ///
    /// # Compiler & bithack optimization notes
    ///
    /// - **Const generics (`TARGET`, `DIAGONAL`):** Monomorphizes away polarity and connectivity
    ///   branches inside the hot DFS loop without duplicating source code.
    /// - **Coordinate pairs `(y, x): (u32, u32)` on the stack:** Packing `(y, x)` in 8 bytes (the
    ///   same footprint as one `usize`) avoids recovering `row = (p / w) * w` via a non-constant
    ///   64-bit hardware `udiv` on every popped seed.
    /// - **64-cell span expansion (`leading_zeros` / `trailing_zeros`) & parallel seed detection:**
    ///   Instead of stepping `left -= 1` and `right += 1` cell-by-cell and scanning `start..end`
    ///   with branchy `if hit && !in_run` state, bitwise operations find span endpoints and every
    ///   neighboring run's leftmost seed across 64 cells at once:
    ///
    ///   ```text
    ///   avail          = 0011_1100_0110_0000   (unvisited target bits on neighbor row)
    ///   avail << 1     = 0111_1000_1100_0000   (shifted by 1, carrying bit 63 of previous word)
    ///   avail & !shift = 0000_0100_0010_0000   (`1` only at the start of each contiguous run!)
    ///
    ///   // Enumerate only set run-start bits via Kernighan's `bits &= bits - 1`:
    ///   while bits != 0 { push(bits.trailing_zeros()); bits &= bits - 1; }
    ///   ```
    fn flood_spans<const TARGET: bool, const DIAGONAL: bool>(
        &self,
        first_y: usize,
        first_x: usize,
        seen: &mut [u64],
        stack: &mut Vec<(u32, u32)>,
        mut on_span: impl FnMut(usize, usize, usize),
    ) {
        let (w, h, stride) = (self.w, self.h, self.stride);
        let tail = tail_mask(w);
        let pad = usize::from(DIAGONAL);
        let word_at = |row: &[u64], wi: usize| -> u64 {
            // SAFETY: Callers only pass `wi < stride == row.len()`.
            let v = unsafe { *row.get_unchecked(wi) };
            if TARGET {
                v
            } else if wi + 1 == stride {
                !v & tail
            } else {
                !v
            }
        };

        stack.push((first_y as u32, first_x as u32));
        while let Some((y_u32, x_u32)) = stack.pop() {
            let (y, x) = (y_u32 as usize, x_u32 as usize);
            let row_off = y * stride;
            let (wi, bi) = (x >> 6, x & 63);
            if (seen[row_off + wi] >> bi) & 1 != 0 {
                continue;
            }
            let mask_row = &self.words[row_off..row_off + stride];
            let w0 = word_at(mask_row, wi);

            let left_run = ((!w0) << (63 - bi)).leading_zeros() as usize;
            let left = if left_run <= bi {
                (wi << 6) + bi + 1 - left_run
            } else {
                let mut cur_wi = wi;
                loop {
                    if cur_wi == 0 {
                        break 0;
                    }
                    cur_wi -= 1;
                    let pw = word_at(mask_row, cur_wi);
                    if pw != u64::MAX {
                        break (cur_wi << 6) + 64 - (!pw).leading_zeros() as usize;
                    }
                }
            };

            let right_shifted = (!w0) >> bi;
            let right = if right_shifted != 0 {
                (wi << 6) + bi + right_shifted.trailing_zeros() as usize
            } else {
                let mut cur_wi = wi + 1;
                loop {
                    if cur_wi == stride {
                        break w;
                    }
                    let nw = word_at(mask_row, cur_wi);
                    if nw != u64::MAX {
                        break (cur_wi << 6) + (!nw).trailing_zeros() as usize;
                    }
                    cur_wi += 1;
                }
            };

            set_bit_range(&mut seen[row_off..row_off + stride], left, right);
            on_span(y, left, right);

            let start = left.saturating_sub(pad);
            let end = (right + pad).min(w);
            let (s_wi, s_bi) = (start >> 6, start & 63);
            let (e_wi, e_bi) = ((end - 1) >> 6, (end - 1) & 63);
            let s_mask = !0u64 << s_bi;
            let e_mask = !0u64 >> (63 - e_bi);

            for ny in [y.checked_sub(1), (y + 1 < h).then_some(y + 1)]
                .into_iter()
                .flatten()
            {
                let n_off = ny * stride;
                let n_mask = &self.words[n_off..n_off + stride];
                let n_seen = &seen[n_off..n_off + stride];
                let mut prev_hi = 0u64;
                for n_wi in s_wi..=e_wi {
                    // SAFETY: `e_wi = (end - 1) >> 6 < stride == n_seen.len()`.
                    let mut avail = word_at(n_mask, n_wi) & !unsafe { *n_seen.get_unchecked(n_wi) };
                    if n_wi == s_wi {
                        avail &= s_mask;
                    }
                    if n_wi == e_wi {
                        avail &= e_mask;
                    }
                    let starts = avail & !((avail << 1) | prev_hi);
                    prev_hi = avail >> 63;
                    let mut bits = starts;
                    while bits != 0 {
                        let bx = (n_wi << 6) + bits.trailing_zeros() as usize;
                        stack.push((ny as u32, bx as u32));
                        bits &= bits - 1;
                    }
                }
            }
        }
    }

    /// Returns eight-connected foreground (`true`) regions as `(spans, area)` pairs in row-major
    /// scan order of each region's topmost-leftmost cell.
    fn component_spans(&self, scratch: &mut Scratch) -> Vec<(Vec<RowSpan>, usize)> {
        let (h, stride) = (self.h, self.stride);
        scratch.seen.clear();
        scratch.seen.resize(stride * h, 0);
        let mut result = Vec::new();
        for y in 0..h {
            let row_off = y * stride;
            for wi in 0..stride {
                let mut avail = self.words[row_off + wi] & !scratch.seen[row_off + wi];
                while avail != 0 {
                    let x = (wi << 6) + avail.trailing_zeros() as usize;
                    let mut spans = Vec::new();
                    let mut area = 0usize;
                    self.flood_spans::<true, true>(
                        y,
                        x,
                        &mut scratch.seen,
                        &mut scratch.stack,
                        |sy, left, right| {
                            area += right - left;
                            spans.push((sy as u32, left as u32, right as u32));
                        },
                    );
                    result.push((spans, area));
                    avail = self.words[row_off + wi] & !scratch.seen[row_off + wi];
                }
            }
        }
        result
    }

    /// Fills four-connected `false` components of at most `max_hole` cells that do not touch the
    /// grid border, reusing `scratch` instead of allocating exterior background regions.
    ///
    /// Seeds are only started on interior cells (`1..w - 1`, `1..h - 1`): background components
    /// without interior cells lie entirely on the border and cannot be enclosed holes, while
    /// interior-seeded components that reach the border or exceed `max_hole` clear `enclosed` and
    /// stop buffering spans while [`Self::flood_spans`] finishes marking `seen`.
    fn fill_small_holes_with(mut self, max_hole: usize, scratch: &mut Scratch) -> Self {
        let (w, h, stride) = (self.w, self.h, self.stride);
        if max_hole == 0 || w < 3 || h < 3 {
            return self;
        }
        scratch.seen.clear();
        scratch.seen.resize(stride * h, 0);

        let interior_end = w - 1;
        let last_wi = (interior_end - 1) >> 6;
        let last_mask = !0u64 >> (63 - ((interior_end - 1) & 63));

        for y in 1..h - 1 {
            let row_off = y * stride;
            for wi in 0..=last_wi {
                let mut col_mask = u64::MAX;
                if wi == 0 {
                    col_mask &= !1u64;
                }
                if wi == last_wi {
                    col_mask &= last_mask;
                }
                let mut avail = !self.words[row_off + wi] & !scratch.seen[row_off + wi] & col_mask;
                while avail != 0 {
                    let first_x = (wi << 6) + avail.trailing_zeros() as usize;
                    scratch.spans.clear();
                    let mut hole_area = 0usize;
                    let mut enclosed = true;
                    self.flood_spans::<false, false>(
                        y,
                        first_x,
                        &mut scratch.seen,
                        &mut scratch.stack,
                        |sy, left, right| {
                            let on_border = sy == 0 || sy + 1 == h || left == 0 || right == w;
                            hole_area += right - left;
                            if enclosed && (on_border || hole_area > max_hole) {
                                enclosed = false;
                            } else if enclosed {
                                scratch.spans.push((sy as u32, left as u32, right as u32));
                            }
                        },
                    );
                    if enclosed {
                        for &(sy, left, right) in &scratch.spans {
                            let sy = sy as usize;
                            set_bit_range(
                                &mut self.words[sy * stride..(sy + 1) * stride],
                                left as usize,
                                right as usize,
                            );
                        }
                    }
                    avail = !self.words[row_off + wi] & !scratch.seen[row_off + wi] & col_mask;
                }
            }
        }
        self
    }
}

/// Packs up to 64 `f32` values into a `u64` bitmask (`bit i = 1` iff `chunk[i] >= threshold`).
///
/// # SIMD bit-packing pattern (`aarch64` NEON)
///
/// A scalar `word |= u64::from(v >= threshold) << i` loop has a loop-variant shift count that
/// AArch64 LLVM frequently leaves scalar. On NEON (which lacks x86's single-instruction
/// `movmskps`), 16 floats are packed in parallel by narrowing four `vcgeq_f32` masks
/// (`0xFFFF_FFFF` / `0`) down to bytes via `vuzp1q_u16` + `vuzp1q_u8`, masking with powers of two
/// `[1, 2, 4, 8, 16, 32, 64, 128]`, and horizontally summing each 8-byte half with `vaddv_u8`.
#[inline]
fn pack_threshold_chunk(chunk: &[f32], threshold: f32) -> u64 {
    debug_assert!(chunk.len() <= 64);
    let mut word = 0u64;

    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    let (bit_base, tail) = {
        use std::arch::aarch64::*;
        const WEIGHTS: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        let (blocks, tail) = chunk.as_chunks::<16>();
        // SAFETY: `WEIGHTS` has 16 bytes, and each `block` is a 16-element `[f32; 16]` array
        // allowing four 4-float loads at offsets `0, 4, 8, 12`.
        unsafe {
            let thresh = vdupq_n_f32(threshold);
            let weights = vld1q_u8(WEIGHTS.as_ptr());
            for (b_idx, block) in blocks.iter().enumerate() {
                let ptr = block.as_ptr();
                let c0 = vcgeq_f32(vld1q_f32(ptr), thresh);
                let c1 = vcgeq_f32(vld1q_f32(ptr.add(4)), thresh);
                let c2 = vcgeq_f32(vld1q_f32(ptr.add(8)), thresh);
                let c3 = vcgeq_f32(vld1q_f32(ptr.add(12)), thresh);
                let h01 = vuzp1q_u16(vreinterpretq_u16_u32(c0), vreinterpretq_u16_u32(c1));
                let h23 = vuzp1q_u16(vreinterpretq_u16_u32(c2), vreinterpretq_u16_u32(c3));
                let bytes = vuzp1q_u8(vreinterpretq_u8_u16(h01), vreinterpretq_u8_u16(h23));
                let masked = vandq_u8(bytes, weights);
                let lo = vaddv_u8(vget_low_u8(masked));
                let hi = vaddv_u8(vget_high_u8(masked));
                let mask16 = u64::from(lo) | (u64::from(hi) << 8);
                word |= mask16 << (b_idx * 16);
            }
        }
        (blocks.len() * 16, tail)
    };
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    let (bit_base, tail) = (0usize, chunk);

    for (i, &value) in tail.iter().enumerate() {
        word |= u64::from(value >= threshold) << (bit_base + i);
    }
    word
}

/// Horizontally dilates every `stride`-word bit-row in `src` by `[-s..=s]` (`1 <= s <= 63`) into
/// `dst`, clearing trailing bits past `w` via `tail`.
fn dilate_rows_horiz(src: &[u64], dst: &mut [u64], stride: usize, tail: u64, s: usize) {
    debug_assert!((1..64).contains(&s));
    if stride == 1 {
        for (&cur, slot) in src.iter().zip(dst.iter_mut()) {
            *slot = ((cur << s) | cur | (cur >> s)) & tail;
        }
        return;
    }
    let inv_s = 64 - s;
    for (row, out) in src.chunks_exact(stride).zip(dst.chunks_exact_mut(stride)) {
        let mut prev = 0u64;
        for i in 0..stride {
            // SAFETY: `row.len() == out.len() == stride` and `i < stride`.
            let cur = unsafe { *row.get_unchecked(i) };
            let next = if i + 1 < stride {
                unsafe { *row.get_unchecked(i + 1) }
            } else {
                0
            };
            let shl = (cur << s) | (prev >> inv_s);
            let shr = (cur >> s) | (next << inv_s);
            unsafe {
                *out.get_unchecked_mut(i) = shl | cur | shr;
            }
            prev = cur;
        }
        // SAFETY: `stride > 1`.
        unsafe {
            *out.get_unchecked_mut(stride - 1) &= tail;
        }
    }
}

/// Attempts to fit a moment ellipse to one eight-connected accent component within `shadow`.
///
/// Rejects the component (`None`) if any of the following holds:
/// - It has fewer than 5 cells.
/// - Any cell lies on the grid border (`x == 0`, `x == w - 1`, `y == 0`, or `y == h - 1`).
/// - Its covariance minor eigenvalue is nonpositive or `major / minor > ELLIPSE_MAX_ASPECT_SQUARED`.
/// - The rasterized ellipse is empty, has IoU below [`ELLIPSE_MIN_IOU`] with the component, or has
///   shadow containment below [`ELLIPSE_MIN_CONTAINMENT`].
///
/// # Compiler optimization notes
///
/// - **Division-free moments with deterministic float summation:** A flat `cells: Vec<usize>`
///   representation requires sorting hundreds of indices and computing `(p % w, p / w)` (`udiv`)
///   twice per cell across the centroid and covariance passes. Because `flood_spans` emits
///   disjoint maximal horizontal spans `(y, left, right)`, sorting ~10–30 spans ascending visits
///   every `(x, y)` cell in the exact same row-major order — preserving bit-for-bit IEEE-754 sums
///   with zero integer divisions.
/// - **Side-effect-free inner scanline loop:** Pushing every rasterized cell index into a `Vec`
///   and walking a two-pointer intersection slice inside the `for x` loop puts allocator calls and
///   data-dependent branches on every pixel. Tracking `run_start` flushes at most one span per row
///   on convex ellipses, computing row containment via hardware `popcnt` ([`count_bits_in_range`])
///   and component overlap via `O(1)` interval intersection `[left, right) ∩ [sl, sr)`.
fn fit_component(mut spans: Vec<RowSpan>, area: usize, shadow: &Mask) -> Option<AcceptedFit> {
    if area < 5 {
        return None;
    }
    let (w, h) = (shadow.w, shadow.h);
    spans.sort_unstable();
    let min_y = spans[0].0 as usize;
    let max_y = spans[spans.len() - 1].0 as usize;
    if min_y == 0 || max_y == h - 1 {
        return None;
    }

    let mut min_x = w;
    let mut max_x = 0usize;
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    for &(y_u32, l_u32, r_u32) in &spans {
        let (l, r) = (l_u32 as usize, r_u32 as usize);
        min_x = min_x.min(l);
        max_x = max_x.max(r - 1);
        let yf = y_u32 as f64 + 0.5;
        for x in l_u32..r_u32 {
            sum_x += x as f64 + 0.5;
            sum_y += yf;
        }
    }
    // A component cut by the border is a crop, so its moments do not describe its shape.
    if min_x == 0 || max_x == w - 1 {
        return None;
    }

    let n = area as f64;
    let (cx, cy) = (sum_x / n, sum_y / n);
    let (mut sum_xx, mut sum_xy, mut sum_yy) = (0.0, 0.0, 0.0);
    for &(y_u32, l_u32, r_u32) in &spans {
        let dy = y_u32 as f64 + 0.5 - cy;
        let dy2 = dy * dy;
        for x in l_u32..r_u32 {
            let dx = x as f64 + 0.5 - cx;
            sum_xx += dx * dx;
            sum_xy += dx * dy;
            sum_yy += dy2;
        }
    }
    let (sxx, sxy, syy) = (sum_xx / n, sum_xy / n, sum_yy / n);

    // Eigenvalues of the covariance matrix are the variances along the major and minor axes.
    let m = (sxx + syy) / 2.0;
    let d = (((sxx - syy) / 2.0).powi(2) + sxy * sxy).sqrt();
    let (major, minor) = (m + d, m - d);
    if minor <= 0.0 || major > ELLIPSE_MAX_ASPECT_SQUARED * minor {
        return None;
    }

    // A filled ellipse with semi axis s has variance s^2 / 4 along it, so twice the
    // standard deviation gives the semi axes of the uniform ellipse with these moments.
    let (a, b) = (2.0 * major.sqrt(), 2.0 * minor.sqrt());
    let (raw_vx, raw_vy) = if d < 1e-9 {
        (1.0, 0.0)
    } else {
        // atan2 avoids eigenvector cancellation to noise when the major axis is vertical.
        let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        (theta.cos(), theta.sin())
    };
    // Pick one of the two opposite axis directions so the fit is deterministic.
    let (vx, vy) = if raw_vx < 0.0 || (raw_vx == 0.0 && raw_vy < 0.0) {
        (-raw_vx, -raw_vy)
    } else {
        (raw_vx, raw_vy)
    };

    // Tight axis-aligned half-extents of the rotated ellipse, padded by 1 cell against float ULP.
    let hx = (a * a * vx * vx + b * b * vy * vy).sqrt() + 1.0;
    let hy = (a * a * vy * vy + b * b * vx * vx).sqrt() + 1.0;
    let x_start = (cx - hx).floor().max(0.0) as usize;
    let x_end = ((cx + hx).ceil() as usize).min(w - 1);
    let y_start = (cy - hy).floor().max(0.0) as usize;
    let y_end = ((cy + hy).ceil() as usize).min(h - 1);

    let mut painted = Vec::new();
    let (mut painted_area, mut intersection, mut contained) = (0usize, 0usize, 0usize);
    let mut rem_spans = spans.as_slice();

    for y in y_start..=y_end {
        while rem_spans.first().is_some_and(|s| (s.0 as usize) < y) {
            rem_spans = &rem_spans[1..];
        }
        let dy = y as f64 + 0.5 - cy;
        let dy_vy = dy * vy;
        let dy_vx = dy * vx;
        let mut run_start: Option<usize> = None;

        let mut flush_run = |left: usize, right: usize| {
            painted.push((y as u32, left as u32, right as u32));
            painted_area += right - left;
            let shadow_row = &shadow.words[y * shadow.stride..(y + 1) * shadow.stride];
            contained += count_bits_in_range(shadow_row, left, right);
            for &(sy, sl, sr) in rem_spans {
                if sy as usize != y {
                    break;
                }
                let overlap_l = left.max(sl as usize);
                let overlap_r = right.min(sr as usize);
                if overlap_l < overlap_r {
                    intersection += overlap_r - overlap_l;
                }
            }
        };

        for x in x_start..=x_end {
            let dx = x as f64 + 0.5 - cx;
            let u = dx * vx + dy_vy;
            let t = dy_vx - dx * vy;
            let inside = (u / a).powi(2) + (t / b).powi(2) <= 1.0;
            match (run_start, inside) {
                (None, true) => run_start = Some(x),
                (Some(left), false) => {
                    flush_run(left, x);
                    run_start = None;
                }
                _ => {}
            }
        }
        if let Some(left) = run_start {
            flush_run(left, x_end + 1);
        }
    }
    if painted_area == 0 {
        return None;
    }

    let iou = intersection as f64 / (painted_area + area - intersection) as f64;
    let containment = contained as f64 / painted_area as f64;
    (iou >= ELLIPSE_MIN_IOU && containment >= ELLIPSE_MIN_CONTAINMENT).then(|| AcceptedFit {
        original: spans,
        painted,
        ellipse: Ellipse {
            center: [cx, cy],
            radii: [a, b],
            angle: vy.atan2(vx),
        },
    })
}

#[cfg(test)]
impl Mask {
    fn new(cells: Vec<bool>, w: usize, h: usize) -> Self {
        assert_eq!(w * h, cells.len());
        let stride = w.div_ceil(64);
        if stride == 0 || h == 0 {
            return Self {
                words: Vec::new(),
                stride,
                w,
                h,
            };
        }
        let mut words = vec![0u64; stride * h];
        for (cell_row, word_row) in cells.chunks_exact(w).zip(words.chunks_exact_mut(stride)) {
            for (x, &cell) in cell_row.iter().enumerate() {
                word_row[x >> 6] |= u64::from(cell) << (x & 63);
            }
        }
        Self {
            words,
            stride,
            w,
            h,
        }
    }

    fn to_bools(&self) -> Vec<bool> {
        let mut out = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            let row = &self.words[y * self.stride..(y + 1) * self.stride];
            for x in 0..self.w {
                out.push((row[x >> 6] >> (x & 63)) & 1 != 0);
            }
        }
        out
    }

    fn clean(self, radius: usize, min_area: usize, cap: usize, max_hole: usize) -> Self {
        self.clean_with(radius, min_area, cap, max_hole, &mut Scratch::default())
    }

    fn dilate(&self, radius: usize) -> Self {
        self.morphology_with(radius, true, &mut Scratch::default())
    }

    fn morphology(&self, radius: usize, dilate: bool) -> Self {
        self.morphology_with(radius, dilate, &mut Scratch::default())
    }

    fn fit_ellipses(self, shadow: &Self) -> (Self, Vec<Ellipse>) {
        self.fit_ellipses_with(shadow, &mut Scratch::default())
    }

    fn foreground_components(&self) -> Vec<Vec<usize>> {
        let w = self.w;
        self.component_spans(&mut Scratch::default())
            .into_iter()
            .map(|(spans, area)| {
                let mut cells = Vec::with_capacity(area);
                for (y, left, right) in spans {
                    let row = y as usize * w;
                    cells.extend(row + left as usize..row + right as usize);
                }
                cells
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn morphology_naive(
        mask: &[bool],
        w: usize,
        h: usize,
        radius: usize,
        dilate: bool,
    ) -> Vec<bool> {
        let radius = radius as isize;
        let mut out = vec![!dilate; mask.len()];
        for y in 0..h {
            for x in 0..w {
                'disk: for dy in -radius..=radius {
                    let extent = ((radius * radius - dy * dy) as f64)
                        .sqrt()
                        .round_ties_even() as isize;
                    for dx in -extent..=extent {
                        let nx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                        let ny = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                        if mask[ny * w + nx] == dilate {
                            out[y * w + x] = dilate;
                            break 'disk;
                        }
                    }
                }
            }
        }
        out
    }

    #[test]
    fn morphology_matches_naive() {
        let mut state = 42u32;
        for h in 0usize..=12 {
            for w in 0usize..=12 {
                let big = w.max(h);
                for density in [0, 16, 64, 128, 192, 240, 256] {
                    for sample in 0..3 {
                        let cells: Vec<bool> = (0..w * h)
                            .map(|_| {
                                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                                state >> 24 < density
                            })
                            .collect();
                        let mask = Mask::new(cells.clone(), w, h);
                        for radius in (0..=6).chain([big + 1, big + 3]) {
                            for dilate in [false, true] {
                                assert_eq!(
                                    mask.morphology(radius, dilate).to_bools(),
                                    morphology_naive(&cells, w, h, radius, dilate),
                                    "{w}x{h}, density {density}, sample {sample}, radius {radius}, dilate {dilate}"
                                );
                            }
                        }
                    }
                }
            }
        }
        // Multi-word rows (`stride >= 2` and `stride >= 3`) exercise cross-64-bit-word shifts.
        for (w, h) in [(63, 5), (64, 5), (65, 5), (145, 6)] {
            for density in [0, 64, 192, 256] {
                let cells: Vec<bool> = (0..w * h)
                    .map(|_| {
                        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                        state >> 24 < density
                    })
                    .collect();
                let mask = Mask::new(cells.clone(), w, h);
                for radius in [1, 3, 8, 66] {
                    for dilate in [false, true] {
                        assert_eq!(
                            mask.morphology(radius, dilate).to_bools(),
                            morphology_naive(&cells, w, h, radius, dilate),
                            "{w}x{h}, density {density}, radius {radius}, dilate {dilate}"
                        );
                    }
                }
            }
        }
    }

    fn fitted(accent: &[bool], shadow: &[bool], w: usize, h: usize) -> Vec<bool> {
        let shadow = Mask::new(shadow.to_vec(), w, h);
        Mask::new(accent.to_vec(), w, h)
            .fit_ellipses(&shadow)
            .0
            .to_bools()
    }

    fn tone_counts(study: &MassStudy) -> [usize; 4] {
        let mut counts = [0; 4];
        for &index in study.indices() {
            counts[index as usize] += 1;
        }
        counts
    }

    fn study(rgba: &[u8], w: usize, h: usize, options: &MassOptions) -> MassStudy {
        let result = mass_study(rgba, w, h, options).unwrap();
        assert_eq!(result.indices().len(), result.w() * result.h());
        result
    }

    fn grid(rows: &[&str]) -> Vec<bool> {
        rows.iter()
            .flat_map(|row| row.bytes().map(|c| c == b'#'))
            .collect()
    }

    fn drawn_ellipse(
        w: usize,
        h: usize,
        cx: f64,
        cy: f64,
        a: f64,
        b: f64,
        angle: f64,
    ) -> Vec<bool> {
        let mut mask = vec![false; w * h];
        let (vy, vx) = angle.sin_cos();
        for y in 0..h {
            for x in 0..w {
                let dx = x as f64 + 0.5 - cx;
                let dy = y as f64 + 0.5 - cy;
                let u = dx * vx + dy * vy;
                let t = -dx * vy + dy * vx;
                mask[y * w + x] = (u / a).powi(2) + (t / b).powi(2) <= 1.0;
            }
        }
        mask
    }

    #[test]
    fn fits_drawn_ellipses() {
        for (name, w, h, a, b, angle) in [
            ("rotated ellipse", 60, 40, 20.0, 12.5, 30.0_f64.to_radians()),
            ("circle", 40, 40, 12.0, 12.0, 0.0),
            ("upright ellipse", 40, 40, 8.0, 16.0, 0.0),
        ] {
            let accent = drawn_ellipse(w, h, w as f64 / 2.0, h as f64 / 2.0, a, b, angle);
            let shadow = Mask::new(accent.clone(), w, h).dilate(2).to_bools();
            assert_eq!(fitted(&accent, &shadow, w, h), accent, "{name}");
            // A missing interior cell makes acceptance observable without changing the outline.
            let mut chipped = accent.clone();
            let chip = (h / 2) * w + w / 2;
            assert!(accent[chip], "{name}: chip must remove a drawn cell");
            chipped[chip] = false;
            let fitted = fitted(&chipped, &shadow, w, h);
            assert!(fitted[chip], "{name}: fit must restore the chipped cell");
            assert_eq!(fitted, accent, "{name}");
        }
    }

    #[test]
    fn fits_an_upright_ellipse_off_the_pixel_grid() {
        let accent = drawn_ellipse(40, 40, 20.0, 20.2, 8.0, 16.0, 0.0);
        let shadow = Mask::new(accent.clone(), 40, 40).dilate(2).to_bools();
        let mut chipped = accent.clone();
        chipped[12 * 40 + 19] = false;
        chipped[12 * 40 + 20] = false;
        let fitted = fitted(&chipped, &shadow, 40, 40);
        assert!(fitted[12 * 40 + 19] && fitted[12 * 40 + 20]);
        let changed = fitted.iter().zip(&accent).filter(|(a, b)| a != b).count();
        assert!(
            changed <= 8,
            "{changed} cells differ from the drawn ellipse"
        );
    }

    #[test]
    fn keeps_an_earlier_ellipse_when_a_later_fit_clears_cells() {
        let (w, h) = (80, 60);
        let mut first = drawn_ellipse(w, h, 40.0, 25.0, 25.0, 16.0, 0.0);
        let mut second = drawn_ellipse(w, h, 38.0, 33.0, 3.0, 3.0, 0.0);
        second[28 * w + 38] = true;
        second[29 * w + 38] = true;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                if second[y * w + x] {
                    for ny in y - 1..=y + 1 {
                        for nx in x - 1..=x + 1 {
                            first[ny * w + nx] = false;
                        }
                    }
                }
            }
        }
        let shadow = vec![true; w * h];
        let fitted_first = fitted(&first, &shadow, w, h);
        let fitted_second = fitted(&second, &shadow, w, h);
        assert_ne!(fitted_first, first);
        assert_ne!(fitted_second, second);
        let mut accent = vec![false; w * h];
        let mut expected = vec![false; w * h];
        let mut overlap = 0;
        for p in 0..accent.len() {
            accent[p] = first[p] || second[p];
            expected[p] = fitted_first[p] || fitted_second[p];
            overlap += usize::from(fitted_first[p] && second[p] && !fitted_second[p]);
        }
        assert!(overlap > 0);
        assert_eq!(
            Mask::new(accent.clone(), w, h)
                .foreground_components()
                .len(),
            2
        );
        assert_eq!(fitted(&accent, &shadow, w, h), expected);
    }

    #[test]
    fn leaves_thin_border_and_small_components_unchanged() {
        let mut bar = vec![false; 60 * 40];
        for y in 18..22 {
            for x in 10..50 {
                bar[y * 60 + x] = true;
            }
        }
        let mut edge = drawn_ellipse(60, 40, 30.0, 20.0, 20.0, 12.0, 30.0_f64.to_radians());
        let mut left = 60;
        for (p, &cell) in edge.iter().enumerate() {
            if cell {
                left = left.min(p % 60);
            }
        }
        let mut translated = vec![false; edge.len()];
        for p in 0..edge.len() {
            if edge[p] {
                translated[p - left] = true;
            }
        }
        edge = translated;
        assert!(edge.iter().step_by(60).any(|&cell| cell));
        for accent in [bar, edge] {
            assert_eq!(fitted(&accent, &[true; 60 * 40], 60, 40), accent);
        }
        let small = grid(&["....", ".##.", ".##.", "...."]);
        assert_eq!(fitted(&small, &[true; 16], 4, 4), small);
    }

    #[test]
    fn rejects_an_ellipse_outside_shadow() {
        let accent = drawn_ellipse(40, 40, 20.0, 20.0, 12.0, 12.0, 0.0);
        let mut shadow = accent.clone();
        let mut area = 0;
        for &cell in &accent {
            area += usize::from(cell);
        }
        let mut removed = 0;
        for cell in &mut shadow {
            if *cell && removed < area / 10 {
                *cell = false;
                removed += 1;
            }
        }
        let mut chipped = accent.clone();
        chipped[20 * 40 + 20] = false;
        assert_ne!(fitted(&chipped, &accent, 40, 40), chipped);
        assert_eq!(fitted(&chipped, &shadow, 40, 40), chipped);
    }

    #[test]
    fn ellipse_option_preserves_old_indices_and_ancestor_masks() {
        let (w, h) = (60, 40);
        let mut accent = drawn_ellipse(w, h, 30.0, 20.0, 20.0, 12.0, 30.0_f64.to_radians());
        for y in 18..22 {
            for x in 28..32 {
                accent[y * w + x] = false;
            }
        }
        let shadow = Mask::new(accent.clone(), w, h).dilate(2).to_bools();
        let mut rgba = Vec::new();
        let mut expected = Vec::new();
        for p in 0..accent.len() {
            let (v, index) = if accent[p] {
                (0, 3)
            } else if shadow[p] {
                (50, 2)
            } else {
                (255, 0)
            };
            rgba.extend_from_slice(&[v, v, v, 255]);
            expected.push(index);
        }
        let options = MassOptions {
            sigma: 0.0,
            ellipses: false,
            ..MassOptions::default()
        };
        let old = study(&rgba, w, h, &options);
        assert_eq!(old.indices(), expected);
        let fitted = study(
            &rgba,
            w,
            h,
            &MassOptions {
                ellipses: true,
                ..options
            },
        );
        assert_ne!(old.indices(), fitted.indices());
        for (&a, &b) in old.indices().iter().zip(fitted.indices()) {
            assert!(a == b || ((a == 2 || a == 3) && (b == 2 || b == 3)));
        }
    }

    #[test]
    fn palette_tones_match_expected_gradients() {
        let mut reversed = WARM;
        reversed.reverse();
        let shuffled = [WARM[2], WARM[0], WARM[3], WARM[1]];
        let two = [
            PaletteColor { rgb: [0, 10, 20] },
            PaletteColor {
                rgb: [100, 110, 120],
            },
        ];
        let blended = [[100, 110, 120], [67, 77, 87], [33, 43, 53], [0, 10, 20]]
            .map(|rgb| PaletteColor { rgb });
        let mut inverted = blended;
        inverted.reverse();
        let sixteen: [_; 16] = std::array::from_fn(|i| PaletteColor {
            rgb: [i as u8 * 16; 3],
        });
        for (name, palette, invert, expected) in [
            ("reversed four colors", reversed.as_slice(), false, WARM),
            ("shuffled", shuffled.as_slice(), false, WARM),
            ("two colors", two.as_slice(), false, blended),
            (
                "sixteen colors",
                sixteen.as_slice(),
                false,
                [sixteen[15], sixteen[10], sixteen[5], sixteen[0]],
            ),
            ("inverted", two.as_slice(), true, inverted),
            ("empty", &[], false, MONO),
            ("empty inverted", &[], true, MONO),
            ("single color", &WARM[..1], false, MONO),
            ("single color inverted", &WARM[..1], true, MONO),
        ] {
            assert_eq!(
                tones_from_palette(
                    palette,
                    &MassOptions {
                        invert,
                        ..MassOptions::default()
                    }
                ),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn validates_input() {
        let options = MassOptions::default();
        assert_eq!(mass_study(&[], 0, 2, &options), Err(MassError::EmptyImage));
        assert_eq!(mass_study(&[], 2, 0, &options), Err(MassError::EmptyImage));
        assert_eq!(
            mass_study(&[0; 4], 0, 1, &options),
            Err(MassError::EmptyImage)
        );
        assert_eq!(
            mass_study(&[0; 4], 1, 0, &options),
            Err(MassError::EmptyImage)
        );
        for sigma in [-1.0, f32::NAN, f32::INFINITY] {
            let error = mass_study(
                &[0; 4],
                1,
                1,
                &MassOptions {
                    sigma,
                    ..options.clone()
                },
            )
            .unwrap_err();
            let MassError::InvalidSigma { sigma: actual } = error else {
                panic!("{error}")
            };
            assert_eq!(actual.to_bits(), sigma.to_bits());
            assert_eq!(
                error.to_string(),
                format!("sigma must be finite and nonnegative, got {sigma}")
            );
        }
        for thresholds in [
            [0.0, 0.5, 1.0],
            [0.5, 0.5, 1.0],
            [0.6, 0.5, 1.0],
            [0.2, 0.5, 1.1],
            [0.2, f32::NAN, 1.0],
            [0.2, 0.5, f32::INFINITY],
        ] {
            let error = mass_study(
                &[0; 4],
                1,
                1,
                &MassOptions {
                    thresholds,
                    ..options.clone()
                },
            )
            .unwrap_err();
            let MassError::InvalidThresholds { thresholds: actual } = error else {
                panic!("{error}")
            };
            assert_eq!(actual.map(f32::to_bits), thresholds.map(f32::to_bits));
            assert_eq!(
                error.to_string(),
                format!(
                    "thresholds must be finite, strictly increasing and in (0, 1], got {thresholds:?}"
                )
            );
        }
    }

    #[test]
    #[should_panic(expected = "rgba has 3 bytes, expected 1x1x4 = 4")]
    fn rejects_length_mismatch() {
        let _ = mass_study(&[0; 3], 1, 1, &MassOptions::default());
    }

    #[test]
    fn uniform_images_and_threshold_equality() {
        let options = MassOptions {
            sigma: 0.0,
            thresholds: [0.25, 0.5, 1.0],
            ..MassOptions::default()
        };
        assert_eq!(
            study(&[0, 0, 0, 255].repeat(12), 4, 3, &options).indices(),
            vec![0; 12]
        );
        assert_eq!(study(&[255; 48], 4, 3, &options).indices(), vec![0; 12]);
        assert_eq!(study(&[0; 48], 4, 3, &options).indices(), vec![0; 12]);
        let mut rgba = [17, 17, 17, 255].repeat(6);
        rgba.extend_from_slice(&[245, 245, 245, 255].repeat(6));
        assert_eq!(
            study(&rgba, 4, 3, &options).indices(),
            [vec![3; 6], vec![0; 6]].concat()
        );
        assert_eq!(
            study(
                &[0, 0, 0, 255, 64, 64, 64, 255, 128, 128, 128, 255],
                3,
                1,
                &options
            )
            .indices(),
            [3, 2, 0]
        );
    }

    #[test]
    fn stretches_visible_luma_before_scaling_alpha() {
        let rgba = [
            0, 0, 0, 128, 64, 64, 64, 255, 128, 128, 128, 255, 255, 255, 255, 0,
        ];
        for invert in [false, true] {
            let options = MassOptions {
                sigma: 0.0,
                thresholds: [0.25, 0.5, 1.0],
                invert,
                ..MassOptions::default()
            };
            assert_eq!(
                study(&rgba, 4, 1, &options).indices(),
                if invert { [0, 2, 3, 0] } else { [2, 2, 0, 0] }
            );
            assert_eq!(
                study(&[17, 17, 17, 255].repeat(4), 4, 1, &options).indices(),
                [0; 4]
            );
            assert_eq!(
                study(&[0, 0, 0, 0, 255, 255, 255, 0], 2, 1, &options).indices(),
                [0; 2]
            );
        }
    }

    #[test]
    fn cleans_masks() {
        for (name, rows, w, h, (radius, min_area, cap, max_hole), expected) in [
            (
                "removes small components and breaks ties by first cell",
                &["##...##", ".......", "...#..."][..],
                7,
                3,
                (0, 2, 1, 0),
                &["##.....", ".......", "......."][..],
            ),
            (
                "removes all components below minimum area",
                &["##...##", ".......", "...#..."],
                7,
                3,
                (0, 3, 3, 0),
                &[".......", ".......", "......."],
            ),
            (
                "fills only small enclosed holes",
                &["#.######", "###.####", "########", "##..####", "########"],
                8,
                5,
                (0, 1, 1, 1),
                &["#.######", "########", "########", "##..####", "########"],
            ),
            (
                "keeps diagonally connected foreground",
                &["#..", ".#.", "..#"],
                3,
                3,
                (0, 3, 1, 0),
                &["#..", ".#.", "..#"],
            ),
            (
                "fills diagonally separated background holes",
                &[".####", "#.###", "##.##", "#####", "#####"],
                5,
                5,
                (0, 1, 1, 1),
                &[".####", "#####", "#####", "#####", "#####"],
            ),
            (
                "closing replicates edges and joins a gap",
                &["##.##", "##.##", "##.##"],
                5,
                3,
                (1, 1, 1, 0),
                &["#####", "#####", "#####"],
            ),
        ] {
            assert_eq!(
                Mask::new(grid(rows), w, h)
                    .clean(radius, min_area, cap, max_hole)
                    .to_bools(),
                grid(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn intersects_masks_after_component_caps() {
        let mut density = vec![0.0; 100 * 100];
        for region in 0..4 {
            for y in 10..16 {
                for x in (10 + region * 20)..(16 + region * 20) {
                    density[y * 100 + x] = if region == 3 { 1.0 } else { 0.8 };
                }
            }
        }
        let (masks, _) = masks(&density, 100, 100, &[0.25, 0.72, 0.90], false);
        assert_eq!(masks[0].foreground_components().len(), 3);
        assert_eq!(masks[0], masks[1]);
        assert!(masks[2].words.iter().all(|&word| word == 0));
    }

    #[test]
    fn blur_reflects_without_repeating_edges() {
        assert_eq!(
            (0..7).map(|i| reflect(i - 2, 3)).collect::<Vec<_>>(),
            [2, 1, 0, 1, 2, 1, 0]
        );
        let field = blur(vec![0.0, 1.0, 0.0], 3, 1, 0.5);
        assert!((field[0] - field[2]).abs() < 1e-6);
        assert!(field[0] > 0.2 && field[0] < 0.22);
        let singleton = blur(vec![0.75], 1, 1, 4.5);
        assert_eq!(singleton, [0.75]);
    }

    #[test]
    fn invert_preserves_geometry() {
        let mut rgba = Vec::new();
        for y in 0..20 {
            for x in 0..30 {
                let v = ((x * 19 + y * 31) % 256) as u8;
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let options = MassOptions {
            sigma: 0.0,
            ..MassOptions::default()
        };
        let first = study(&rgba, 30, 20, &options);
        for pixel in rgba.as_chunks_mut::<4>().0 {
            for channel in &mut pixel[..3] {
                *channel = 255 - *channel;
            }
        }
        assert_eq!(
            first,
            study(
                &rgba,
                30,
                20,
                &MassOptions {
                    invert: true,
                    ..options
                }
            )
        );
    }

    #[test]
    fn rendering_and_counts_accept_any_consistent_grid() {
        let result = study(
            &[
                255, 255, 255, 255, 170, 170, 170, 255, 85, 85, 85, 255, 0, 0, 0, 255,
            ],
            2,
            2,
            &MassOptions {
                sigma: 0.0,
                thresholds: [0.25, 0.5, 0.9],
                invert: false,
                ..MassOptions::default()
            },
        );
        assert_eq!(tone_counts(&result), [1; 4]);
        let rgba = result.rgba(4, 4, &WARM);
        for y in 0..4 {
            for x in 0..4 {
                let offset = (y * 4 + x) * 4;
                assert_eq!(&rgba[offset..offset + 3], &WARM[(y / 2) * 2 + x / 2].rgb);
                assert_eq!(rgba[offset + 3], 255);
            }
        }
        assert!(result.rgba(0, 2, &MONO).is_empty());
    }

    #[test]
    fn analysis_height_rounds_ties_to_even() {
        let result = study(&[255; 4].repeat(900 * 5), 900, 5, &MassOptions::default());
        assert_eq!((result.w(), result.h()), (450, 2));
    }
}
