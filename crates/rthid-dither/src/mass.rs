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

use std::fmt;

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
    sorted.sort_by(|a, b| luma(a.rgb).total_cmp(&luma(b.rgb)));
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

/// Rec. 601 luma of stored sRGB bytes in [0, 1], shared by ink extraction and tone
/// ordering so both agree on which color is darker.
fn luma([r, g, b]: [u8; 3]) -> f32 {
    (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0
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
            return self
                .indices
                .iter()
                .map(|&i| colors[usize::from(i)])
                .collect::<Vec<_>>()
                .into_flattened();
        }

        let x_runs: Vec<_> = scaled_runs(self.w, out_w).collect();
        let mut rgba = Vec::with_capacity(pixels);
        let mut cached_row: Option<(&[u8], usize)> = None;
        for (sy, y_count) in scaled_runs(self.h, out_h) {
            let row = &self.indices[sy * self.w..(sy + 1) * self.w];
            let (row_start, remaining) = match cached_row {
                Some((prev_row, prev_start)) if prev_row == row => (prev_start, y_count),
                _ => {
                    let start = rgba.len();
                    paint_scaled_row(&mut rgba, row, &x_runs, &colors);
                    cached_row = Some((row, start));
                    (start, y_count - 1)
                }
            };
            repeat_painted_row(&mut rgba, row_start, out_w, remaining);
        }

        rgba.into_flattened()
    }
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

/// Appends one scaled scanline into `rgba` using precomputed horizontal `x_runs`.
///
/// Adjacent runs whose source columns share the same tone index in `row` are merged into a single
/// [`std::iter::repeat_n`] span so flat posterized regions write contiguous `[u8; 4]` blocks.
fn paint_scaled_row(
    rgba: &mut Vec<[u8; 4]>,
    row: &[u8],
    x_runs: &[(usize, usize)],
    colors: &[[u8; 4]; 4],
) {
    let mut iter = x_runs.iter().copied();
    let Some((first_sx, mut run_len)) = iter.next() else {
        return;
    };
    let mut current_tone = row[first_sx];
    for (sx, count) in iter {
        let tone = row[sx];
        if tone == current_tone {
            run_len += count;
        } else {
            rgba.extend(std::iter::repeat_n(
                colors[usize::from(current_tone)],
                run_len,
            ));
            current_tone = tone;
            run_len = count;
        }
    }

    rgba.extend(std::iter::repeat_n(
        colors[usize::from(current_tone)],
        run_len,
    ));
}

/// Appends `copies` duplicates of the painted scanline at `rgba[row_start..row_start + row_width]`.
///
/// `row_start` must point to a contiguous block of at least one `row_width` scanline ending at
/// `rgba.len()` (or an earlier identical block of `row_width` pixels). Each step copies up to
/// `available` rows at once, doubling `available` (`1, 2, 4, ...`) so large upscale factors issue
/// `O(log copies)` bulk copies instead of `copies` single-row copies.
fn repeat_painted_row(
    rgba: &mut Vec<[u8; 4]>,
    row_start: usize,
    row_width: usize,
    mut copies: usize,
) {
    let mut available = 1;
    while copies > 0 {
        let batch = copies.min(available);
        rgba.extend_from_within(row_start..row_start + batch * row_width);
        copies -= batch;
        available += batch;
    }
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
    let indices = base
        .cells
        .into_iter()
        .zip(shadow.cells)
        .zip(accent.cells)
        .map(|((b, s), a)| u8::from(b) + u8::from(s) + u8::from(a))
        .collect();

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
fn extract_ink(rgba: &[u8], invert: bool) -> Option<Vec<f32>> {
    let pixels = rgba.as_chunks::<4>().0;
    let (lo, hi) = pixels
        .iter()
        .filter(|pixel| pixel[3] > 0)
        .map(|&[r, g, b, _]| luma([r, g, b]))
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), y| {
            (lo.min(y), hi.max(y))
        });

    if hi <= lo {
        return None;
    }

    let span = hi - lo;
    Some(
        pixels
            .iter()
            .map(|&[r, g, b, a]| {
                if a == 0 {
                    0.0
                } else {
                    let y = luma([r, g, b]);
                    let contrast = if invert { y - lo } else { hi - y };
                    contrast / span * (f32::from(a) / 255.0)
                }
            })
            .collect(),
    )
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
/// The kernel is cut off at four sigma and normalized via [`gaussian_kernel`], so a uniform field
/// keeps its value. Each pass reads past the edges through [`reflect`]. Results are clamped to
/// `[0.0, 1.0]` because float rounding can push density slightly past one. A zero `sigma` returns
/// `density` untouched without allocating intermediate buffers.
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
fn blur(mut density: Vec<f32>, w: usize, h: usize, sigma: f64) -> Vec<f32> {
    if sigma == 0.0 {
        return density;
    }
    let radius = (4.0 * sigma).ceil() as i64;
    let kernel = gaussian_kernel(sigma, radius);
    let mut horizontal = vec![0.0; density.len()];
    let padded_x: Vec<_> = (-radius..w as i64 + radius)
        .map(|x| reflect(x, w))
        .collect();
    let mut padded = vec![0.0; padded_x.len()];
    let mut sums = vec![0.0; w];
    for (row, dest) in density.chunks_exact(w).zip(horizontal.chunks_exact_mut(w)) {
        for (value, &x) in padded.iter_mut().zip(&padded_x) {
            *value = f64::from(row[x]);
        }
        for (k, &weight) in kernel.iter().enumerate() {
            for (sum, &v) in dest.iter_mut().zip(&padded[k..k + w]) {
                *sum += weight * v;
            }
        }
    }
    for (y, row) in density.chunks_exact_mut(w).enumerate() {
        sums.fill(0.0);
        for (k, &weight) in kernel.iter().enumerate() {
            let start = reflect(y as i64 + k as i64 - radius, h) * w;
            for (sum, &v) in sums.iter_mut().zip(&horizontal[start..start + w]) {
                *sum += weight * v;
            }
        }
        for (pixel, &sum) in row.iter_mut().zip(&sums) {
            *pixel = sum.clamp(0.0, 1.0) as f32;
        }
    }
    density
}

/// Normalized 1D Gaussian weights over `-radius..=radius` (`2 * radius + 1` taps summing to 1).
fn gaussian_kernel(sigma: f64, radius: i64) -> Vec<f64> {
    let raw: Vec<f64> = (-radius..=radius)
        .map(|offset| (-0.5 * (offset as f64 / sigma).powi(2)).exp())
        .collect();
    let sum: f64 = raw.iter().sum();
    raw.into_iter().map(|weight| weight / sum).collect()
}

/// Cuts the blurred density at each threshold and returns the cleaned base, shadow and
/// accent masks, each nested inside the one before it.
///
/// Every tier goes through [`Mask::clean`] on its own raw threshold mask and is then
/// clipped to the tier below. Closing radius is three cells at 450 columns, so grids of
/// 75 columns or fewer skip closing. Regions smaller than 0.3 percent of the grid are
/// dropped, and base, shadow and accent keep at most 3, 6 and 5 regions. Accent allows
/// regions half as small so small dark accents survive. Holes up to 0.3 percent of the
/// grid are filled in every tier.
///
/// The accent cap applies before [`Mask::fit_ellipses`]. An ellipse can merge nearby blobs, so
/// the count usually stays within the cap. It is not a hard bound, since clipping an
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
    let clean_tier = |threshold: f32, min_share: f64, cap: usize| {
        Mask::from_threshold(density, w, h, threshold).clean(
            radius,
            (min_share * area).ceil() as usize,
            cap,
            max_hole,
        )
    };

    // Each tier is cleaned on its own threshold before it is clipped to the tier below.
    // The region cap counts regions of the tier itself. Clipping only removes cells,
    // which keeps the tiers nested.
    let base = clean_tier(thresholds[0], 0.003, 3);
    let shadow = clean_tier(thresholds[1], 0.003, 6).clip(&base);
    let accent_clipped = clean_tier(thresholds[2], 0.0015, 5).clip(&shadow);
    let (accent, accepted) = if ellipses {
        accent_clipped.fit_ellipses(&shadow)
    } else {
        (accent_clipped, Vec::new())
    };

    ([base, shadow, accent], accepted)
}

/// Row-major `w` by `h` binary mask whose `cells` length always equals `w * h`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mask {
    /// Foreground (`true`) / background (`false`) flags in row-major order.
    cells: Vec<bool>,
    /// Grid width in cells.
    w: usize,
    /// Grid height in cells.
    h: usize,
}

/// One accent component accepted for moment-ellipse replacement by [`fit_component`].
struct AcceptedFit {
    /// Sorted cell indices of the original accent component, cleared before painting any ellipses
    /// so a later component's removal never erases cells painted by an earlier ellipse.
    original: Vec<usize>,
    /// Cell indices covered by the rasterized ellipse prior to clipping against the shadow mask.
    painted: Vec<usize>,
    /// Geometric ellipse parameters recorded in [`MassStudy::ellipses`].
    ellipse: Ellipse,
}

impl Mask {
    /// Wraps `cells` as a `w` by `h` mask. In debug builds, asserts `cells.len() == w * h`.
    fn new(cells: Vec<bool>, w: usize, h: usize) -> Self {
        debug_assert_eq!(w * h, cells.len());
        Self { cells, w, h }
    }

    /// Builds a `w` by `h` mask marking every cell whose `density` is at least `threshold`.
    fn from_threshold(density: &[f32], w: usize, h: usize, threshold: f32) -> Self {
        Self::new(
            density.iter().map(|&value| value >= threshold).collect(),
            w,
            h,
        )
    }

    /// Simplifies one threshold mask into a few solid regions.
    ///
    /// Closing (dilate, then erode by the same disk) bridges gaps narrower than the disk.
    /// Then the largest eight-connected regions of at least `min_area` cells are kept, up to
    /// `cap` of them. Last, four-connected background holes of at most `max_hole` cells that
    /// do not touch the border are filled. Dropped islands inside a kept region become part
    /// of its hole and can be filled.
    fn clean(self, radius: usize, min_area: usize, cap: usize, max_hole: usize) -> Self {
        self.close(radius)
            .keep_largest(min_area, cap)
            .fill_small_holes(max_hole)
    }

    /// Closes narrow gaps by dilating and then eroding with the same disk `radius`.
    /// Returns `self` without allocating when `radius == 0`.
    fn close(self, radius: usize) -> Self {
        if radius != 0 {
            return self.dilate(radius).erode(radius);
        }
        self
    }

    /// Grows foreground (`true`) regions by a Euclidean disk of `radius` cells.
    fn dilate(&self, radius: usize) -> Self {
        self.morphology(radius, true)
    }

    /// Shrinks foreground (`true`) regions by a Euclidean disk of `radius` cells, clamping out-of-
    /// bounds reads to the nearest border cell so border-touching masses are not eroded from
    /// outside the frame.
    fn erode(&self, radius: usize) -> Self {
        self.morphology(radius, false)
    }

    /// Retains up to `cap` largest eight-connected foreground regions of at least `min_area`
    /// cells, breaking area ties by earliest cell index in row-major scan order.
    fn keep_largest(self, min_area: usize, cap: usize) -> Self {
        let mut regions = self.foreground_components();
        regions.sort_by_key(|cells| (std::cmp::Reverse(cells.len()), cells[0]));
        let mut cells = vec![false; self.cells.len()];
        for p in regions
            .into_iter()
            .filter(|region| region.len() >= min_area)
            .take(cap)
            .flatten()
        {
            cells[p] = true;
        }
        Self::new(cells, self.w, self.h)
    }

    /// Intersects `self` with `parent` in place and returns the clipped mask.
    fn clip(mut self, parent: &Self) -> Self {
        debug_assert_eq!((self.w, self.h), (parent.w, parent.h));
        for (cell, &p) in self.cells.iter_mut().zip(&parent.cells) {
            *cell &= p;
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
    fn fit_ellipses(mut self, shadow: &Self) -> (Self, Vec<Ellipse>) {
        debug_assert_eq!((self.w, self.h), (shadow.w, shadow.h));
        let accepted: Vec<AcceptedFit> = self
            .foreground_components()
            .into_iter()
            .filter_map(|cells| fit_component(cells, shadow))
            .collect();
        // Clear every accepted component before painting so later fits cannot erase earlier ellipses.
        for fit in &accepted {
            for &p in &fit.original {
                self.cells[p] = false;
            }
        }
        let fits = accepted
            .into_iter()
            .map(|fit| {
                for p in fit.painted {
                    self.cells[p] = shadow.cells[p];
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
    /// whether the disk covers at least one target cell (`cell == dilate`), flipping the resulting
    /// hit map once at the end for erosion.
    ///
    /// Positions past the left or right edge clamp to the nearest edge cell, which never changes
    /// whether a chord `[x - e, x + e]` contains a hit because `x = 0` or `x = w - 1` already lies
    /// inside the chord. Padding each row's prefix-sum array with `radius + 1` leading zeros and
    /// `radius` trailing copies of the row total makes every chord difference in-bounds without
    /// per-column clamping. A zero `radius` returns a clone unchanged.
    ///
    /// ```text
    /// radius r = 2 disk     row half-width e = round_ties_even(sqrt(r^2 - dy^2))
    /// . . # . .
    /// # # # # #             padded prefix row (stride = w + 2r + 1):
    /// # # # # #               [0 ..= r: 0] [r + 1 ..= r + w: prefix sums] [r + w + 1 ..: total]
    /// # # # # #             chord [x - e, x + e] hit <=> row[r + e + 1 + x] != row[r - e + x]
    /// . . # . .
    /// ```
    fn morphology(&self, radius: usize, dilate: bool) -> Self {
        let (w, h) = (self.w, self.h);
        if radius == 0 || self.cells.is_empty() {
            return self.clone();
        }
        // Disk symmetry means `|-dy| == |dy|`, so compute each row half-width once.
        let r2 = radius * radius;
        let extents: Vec<usize> = (0..=radius)
            .map(|dy| ((r2 - dy * dy) as f64).sqrt().round_ties_even() as usize)
            .collect();

        // Prefix counts of target cells (`cell == dilate`), padded by `radius` repeated edge
        // counts on both sides so every chord reads two in-bounds slots without clamping.
        let stride = w + 2 * radius + 1;
        let mut prefix = vec![0u32; stride * h];
        for (mask_row, prefix_row) in self
            .cells
            .chunks_exact(w)
            .zip(prefix.chunks_exact_mut(stride))
        {
            let mut count = 0u32;
            for (&cell, slot) in mask_row.iter().zip(&mut prefix_row[radius + 1..]) {
                count += u32::from(cell == dilate);
                *slot = count;
            }
            prefix_row[radius + 1 + w..].fill(count);
        }
        let prefix_row = |y: usize| &prefix[y * stride..(y + 1) * stride];

        // A hit means the disk around the cell covers at least one target cell.
        let mut hits = vec![false; self.cells.len()];
        for (y, hit_row) in hits.chunks_exact_mut(w).enumerate() {
            // Every disk includes its own center, so a full center row hits everywhere.
            if prefix_row(y)[stride - 1] == w as u32 {
                hit_row.fill(true);
                continue;
            }
            // Rows past the grid are skipped: clamping would land on row `0` or `h - 1`, which
            // the disk already visits with a wider chord.
            for (offset, &extent) in extents.iter().enumerate() {
                let below = (offset > 0 && y + offset < h).then_some(y + offset);
                for ny in [y.checked_sub(offset), below].into_iter().flatten() {
                    let row = prefix_row(ny);
                    if row[stride - 1] == 0 {
                        continue;
                    }
                    let right = &row[radius + extent + 1..][..w];
                    let left = &row[radius - extent..][..w];
                    for ((hit, &r), &l) in hit_row.iter_mut().zip(right).zip(left) {
                        *hit |= r != l;
                    }
                }
            }
        }

        if !dilate {
            hits.iter_mut().for_each(|hit| *hit = !*hit);
        }

        Self::new(hits, w, h)
    }

    /// Scanline flood fill from `first` over cells equal to `target`, calling
    /// `on_span(row, left, right)` once for each maximal horizontal span `left..right` (within the
    /// row starting at `row = y * w`) belonging to the connected component.
    ///
    /// `diagonal` selects eight-connectivity (`true`) vs. four-connectivity (`false`):
    ///
    /// ```text
    /// diagonal = true (8-connected)    diagonal = false (4-connected)
    ///   n n n                            . n .
    ///   n p n                            n p n
    ///   n n n                            . n .
    /// ```
    ///
    /// Callers must pass an unvisited `first` cell matching `target`, a `seen` slice of length
    /// `self.cells.len()`, and an empty `stack` (which is drained back to empty before returning).
    fn flood_spans(
        &self,
        first: usize,
        target: bool,
        diagonal: bool,
        seen: &mut [bool],
        stack: &mut Vec<usize>,
        mut on_span: impl FnMut(usize, usize, usize),
    ) {
        let (w, len) = (self.w, self.cells.len());
        let pad = usize::from(diagonal);

        stack.push(first);
        while let Some(p) = stack.pop() {
            if seen[p] {
                continue;
            }
            let row = p / w * w;
            let row_end = row + w;
            let mut left = p;
            let mut right = p + 1;
            while left > row && self.cells[left - 1] == target {
                left -= 1;
            }
            while right < row_end && self.cells[right] == target {
                right += 1;
            }
            seen[left..right].fill(true);
            on_span(row, left, right);
            let start = (left - row).saturating_sub(pad);
            let end = (right - row + pad).min(w);
            // One seed is enough for each overlapping run on the adjacent rows.
            for neighbor in [row.checked_sub(w), (row_end < len).then_some(row_end)]
                .into_iter()
                .flatten()
            {
                let mut in_run = false;
                for q in neighbor + start..neighbor + end {
                    let hit = !seen[q] && self.cells[q] == target;
                    if hit && !in_run {
                        stack.push(q);
                    }
                    in_run = hit;
                }
            }
        }
    }

    /// Returns eight-connected foreground (`true`) regions as cell index lists in scan order.
    ///
    /// Each region's first cell is its topmost, then leftmost cell, which gives a stable key for
    /// ordering. The other cells follow in no particular order.
    fn foreground_components(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.cells.len()];
        let mut stack = Vec::new();
        let mut result = Vec::new();
        for first in 0..self.cells.len() {
            if seen[first] || !self.cells[first] {
                continue;
            }
            let mut cells = Vec::new();
            self.flood_spans(
                first,
                true,
                true,
                &mut seen,
                &mut stack,
                |_, left, right| {
                    cells.extend(left..right);
                },
            );
            result.push(cells);
        }
        result
    }

    /// Fills four-connected `false` components of at most `max_hole` cells that do not touch the
    /// grid border, reusing one bounded scratch vector instead of allocating exterior background
    /// regions.
    ///
    /// Seeds are only started on interior cells (`1..w - 1`, `1..h - 1`): background components
    /// without interior cells lie entirely on the border and cannot be enclosed holes, while
    /// interior-seeded components that reach the border or exceed `max_hole` clear `enclosed` and
    /// stop buffering indices while [`Self::flood_spans`] finishes marking `seen`.
    ///
    /// Holes use four-neighbor links while foreground regions use eight, so a diagonal gap never
    /// counts as both a region link and a way out of a hole.
    fn fill_small_holes(mut self, max_hole: usize) -> Self {
        let (w, h) = (self.w, self.h);
        if max_hole == 0 || w < 3 || h < 3 {
            return self;
        }
        let len = self.cells.len();
        let mut seen = vec![false; len];
        let mut stack = Vec::new();
        let mut hole = Vec::with_capacity(max_hole);

        for y in 1..h - 1 {
            let row_start = y * w;
            for first in row_start + 1..row_start + w - 1 {
                if seen[first] || self.cells[first] {
                    continue;
                }
                hole.clear();
                let mut enclosed = true;
                self.flood_spans(
                    first,
                    false,
                    false,
                    &mut seen,
                    &mut stack,
                    |row, left, right| {
                        let on_border =
                            row == 0 || row + w == len || left == row || right == row + w;
                        if enclosed && (on_border || hole.len() + right - left > max_hole) {
                            enclosed = false;
                        } else if enclosed {
                            hole.extend(left..right);
                        }
                    },
                );
                if enclosed {
                    for &p in &hole {
                        self.cells[p] = true;
                    }
                }
            }
        }
        self
    }
}

/// Attempts to fit a moment ellipse to one eight-connected accent component within `shadow`.
///
/// Rejects the component (`None`) if any of the following holds:
/// - It has fewer than 5 cells.
/// - Any cell lies on the grid border (`x == 0`, `x == w - 1`, `y == 0`, or `y == h - 1`).
/// - Its covariance minor eigenvalue is nonpositive or `major / minor > ELLIPSE_MAX_ASPECT_SQUARED`.
/// - The rasterized ellipse is empty, has IoU below [`ELLIPSE_MIN_IOU`] with `cells`, or has
///   shadow containment below [`ELLIPSE_MIN_CONTAINMENT`].
///
/// Sorting `cells` ascending fixes floating-point summation order for deterministic centroids and
/// covariances, and allows linear two-pointer intersection counting as `p = y * w + x` advances
/// monotonically across the ellipse's axis-aligned bounding window.
fn fit_component(mut cells: Vec<usize>, shadow: &Mask) -> Option<AcceptedFit> {
    if cells.len() < 5 {
        return None;
    }
    let (w, h) = (shadow.w, shadow.h);
    // Sorted cells fix summation order and allow a linear merge check for intersections below.
    cells.sort_unstable();
    let min_y = cells[0] / w;
    let max_y = cells[cells.len() - 1] / w;
    if min_y == 0 || max_y == h - 1 {
        return None;
    }
    let (min_x, max_x, sum_x, sum_y) =
        cells
            .iter()
            .fold((w, 0, 0.0, 0.0), |(min_x, max_x, sum_x, sum_y), &p| {
                let (x, y) = (p % w, p / w);
                (
                    min_x.min(x),
                    max_x.max(x),
                    sum_x + (x as f64 + 0.5),
                    sum_y + (y as f64 + 0.5),
                )
            });
    // A component cut by the border is a crop, so its moments do not describe its shape.
    if min_x == 0 || max_x == w - 1 {
        return None;
    }

    let n = cells.len() as f64;
    let (cx, cy) = (sum_x / n, sum_y / n);
    let (sum_xx, sum_xy, sum_yy) = cells.iter().fold((0.0, 0.0, 0.0), |(sxx, sxy, syy), &p| {
        let dx = (p % w) as f64 + 0.5 - cx;
        let dy = (p / w) as f64 + 0.5 - cy;
        (sxx + dx * dx, sxy + dx * dy, syy + dy * dy)
    });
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
    let (mut intersection, mut contained) = (0usize, 0usize);
    let mut remaining = cells.as_slice();
    for y in y_start..=y_end {
        let dy = y as f64 + 0.5 - cy;
        for x in x_start..=x_end {
            let dx = x as f64 + 0.5 - cx;
            let u = dx * vx + dy * vy;
            let t = -dx * vy + dy * vx;
            if (u / a).powi(2) + (t / b).powi(2) <= 1.0 {
                let p = y * w + x;
                painted.push(p);
                while remaining.first().is_some_and(|&c| c < p) {
                    remaining = &remaining[1..];
                }
                intersection += usize::from(remaining.first() == Some(&p));
                contained += usize::from(shadow.cells[p]);
            }
        }
    }
    if painted.is_empty() {
        return None;
    }

    let iou = intersection as f64 / (painted.len() + cells.len() - intersection) as f64;
    let containment = contained as f64 / painted.len() as f64;
    (iou >= ELLIPSE_MIN_IOU && containment >= ELLIPSE_MIN_CONTAINMENT).then(|| AcceptedFit {
        original: cells,
        painted,
        ellipse: Ellipse {
            center: [cx, cy],
            radii: [a, b],
            angle: vy.atan2(vx),
        },
    })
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
                        let mask = Mask::new(cells, w, h);
                        for radius in (0..=6).chain([big + 1, big + 3]) {
                            for dilate in [false, true] {
                                assert_eq!(
                                    mask.morphology(radius, dilate).cells,
                                    morphology_naive(&mask.cells, w, h, radius, dilate),
                                    "{w}x{h}, density {density}, sample {sample}, radius {radius}, dilate {dilate}"
                                );
                            }
                        }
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
            .cells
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
            let shadow = Mask::new(accent.clone(), w, h).dilate(2).cells;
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
        let shadow = Mask::new(accent.clone(), 40, 40).dilate(2).cells;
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
        let shadow = Mask::new(accent.clone(), w, h).dilate(2).cells;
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
                    .cells,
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
        assert!(masks[2].cells.iter().all(|&cell| !cell));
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
