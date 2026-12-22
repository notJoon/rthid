//! Error diffusion with selectable neighbor weights and scan direction.
//!
//! Each kernel is a table in its own file with a next pixel weight, the other
//! `(dx, dy, weight)` taps and an explicit divisor. Every kernel and both
//! quantization modes run through the one loop in `run`, so traversal and
//! numeric behavior stay identical across them.
//!
//! Adding a kernel means adding a table file with its `is_valid` assert, a
//! `Kernel` variant with its entry in `Kernel::with_weights`, and contract and
//! golden tests. There is no public kernel trait on purpose. The supported set
//! is a closed enum.

mod atkinson;
mod floyd_steinberg;
mod jarvis_judice_ninke;
mod sierra_lite;
mod stucki;

use atkinson::ATKINSON;
use floyd_steinberg::FLOYD_STEINBERG;
use jarvis_judice_ninke::JARVIS_JUDICE_NINKE;
use sierra_lite::SIERRA_LITE;
use stucki::STUCKI;

use super::{QuantizeInput, nearest, tone_level};

/// Error diffusion settings. Defaults to serpentine Atkinson at strength 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Diffusion {
    /// Weights and neighbors that receive error.
    pub kernel: Kernel,
    /// Rows 1, 3, 5 (counting from 0) run right to left and every tap `dx`
    /// is mirrored. Without the mirror, error would go to pixels already done.
    pub serpentine: bool,
    /// Scales the error before it is spread. 1 uses the kernel's own weights,
    /// so Atkinson still spreads 3/4 of the error. 0 is plain quantization
    /// with no diffusion. Dithering panics outside 0..=1 or for nonfinite values.
    pub strength: f64,
}

impl Default for Diffusion {
    fn default() -> Self {
        Self {
            kernel: Kernel::default(),
            serpentine: true,
            strength: 1.0,
        }
    }
}

/// Error diffusion weights. Atkinson is the default.
///
/// The fractions below hold for interior pixels. Taps that fall outside
/// the image are dropped, not redistributed to the remaining taps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Kernel {
    /// Six taps, weight sum 6, divisor 8. Spreads 3/4 of the error.
    #[default]
    Atkinson,
    /// Four taps, weight sum 16, divisor 16. Spreads all of the error.
    #[doc(alias = "Floyd-Steinberg")]
    FloydSteinberg,
    /// Twelve taps, weight sum 48, divisor 48. Spreads all of the error.
    #[doc(alias = "JJN")]
    #[doc(alias = "Jarvis")]
    JarvisJudiceNinke,
    /// Twelve taps, weight sum 42, divisor 42. Spreads all of the error.
    Stucki,
    /// Three taps, weight sum 4, divisor 4. Spreads all of the error.
    #[doc(alias = "Sierra-2-4A")]
    SierraLite,
}

impl Kernel {
    // Hands the kernel's static table to `apply`.
    fn with_weights<T>(self, apply: impl FnOnce(&'static Weights) -> T) -> T {
        match self {
            Self::Atkinson => apply(&ATKINSON),
            Self::FloydSteinberg => apply(&FLOYD_STEINBERG),
            Self::JarvisJudiceNinke => apply(&JARVIS_JUDICE_NINKE),
            Self::Stucki => apply(&STUCKI),
            Self::SierraLite => apply(&SIERRA_LITE),
        }
    }
}

// A kernel table written for left to right rows. Right to left serpentine rows
// use it mirrored through `ScanTaps`. The assert next to each table checks it
// with `is_valid` at compile time.
//
// (next_pixel + tap weights) / divisor is the fraction of error spread. The
// divisor is explicit rather than the weight sum because Atkinson spreads 6/8
// on purpose. Taps outside the image are dropped, so the fraction holds for
// interior pixels only.
struct Weights {
    // Weight for the pixel right after the current one in scan order,
    // kept out of `taps` because `run` carries it.
    next_pixel: u8,
    // Every other neighbor as (dx, dy, weight). dx is measured for a left to
    // right row and dy counts rows down.
    taps: &'static [(isize, usize, u8)],
    // Shared denominator for `next_pixel` and every tap weight.
    divisor: u8,
}

impl Weights {
    const fn reach(&self) -> (usize, usize) {
        let (mut reach_x, mut reach_y) = (1, 0); // Include the next pixel.
        let mut i = 0;
        while i < self.taps.len() {
            let (dx, dy, _) = self.taps[i];
            let dx = dx.unsigned_abs();
            if dx > reach_x {
                reach_x = dx;
            }
            if dy > reach_y {
                reach_y = dy;
            }
            i += 1;
        }
        (reach_x, reach_y)
    }

    // Checked at compile time by the assert next to each table. Every tap must
    // - land on a later pixel than the next one in scan order, so dy > 0, or
    //   dy == 0 and dx >= 2. Earlier pixels are already quantized, so error
    //   sent there is lost. The next pixel (1, 0) is read into `run`'s carried
    //   value before taps are spread, so a tap there is lost as well.
    // - use a position no other tap uses. A repeat adds error there twice and
    //   hides a table typo that the weight sum test still passes.
    // The table's reach determines the interior bounds in `run`.
    // Weight sums and the divisor are not checked here. A test covers the sums.
    const fn is_valid(&self) -> bool {
        let mut i = 0;
        while i < self.taps.len() {
            let (dx, dy, _) = self.taps[i];
            if dy == 0 && dx <= 1 {
                return false;
            }
            let mut j = 0;
            while j < i {
                if self.taps[j].0 == dx && self.taps[j].1 == dy {
                    return false;
                }
                j += 1;
            }
            i += 1;
        }
        true
    }
}

// A table tap prepared for one scan direction, with dx negated on right to
// left rows. `dy` stays unsigned because error never goes to earlier rows.
struct DirectedTap {
    dx: isize,
    dy: usize,
    // dy * w + dx. Used only inside the bounds given by the table's reach.
    index_offset: isize,
    // Weight in the form `share` expects, the raw weight for Tone or
    // weight / divisor for Color.
    factor: f64,
}

// Kernel taps prepared once per call for each scan direction. Offsets depend
// on the image width, so a value is valid for one width only.
struct ScanTaps {
    reach: (usize, usize),
    // Factor for the next pixel.
    next_pixel: f64,
    // Taps for left to right rows.
    forward: Vec<DirectedTap>,
    // Taps for right to left rows, present only for serpentine scans.
    mirrored: Option<Vec<DirectedTap>>,
}

impl ScanTaps {
    // `factor` maps a raw table weight to the value stored in each tap, which
    // is where Tone and Color choose their rounding.
    fn new(weights: &Weights, w: usize, serpentine: bool, factor: impl Fn(u8) -> f64) -> Self {
        let prepare = |step| {
            weights
                .taps
                .iter()
                .map(|&(dx, dy, raw)| {
                    let dx = dx * step;
                    DirectedTap {
                        dx,
                        dy,
                        index_offset: (dy * w) as isize + dx,
                        factor: factor(raw),
                    }
                })
                .collect()
        };
        Self {
            reach: weights.reach(),
            next_pixel: factor(weights.next_pixel),
            forward: prepare(1),
            mirrored: serpentine.then(|| prepare(-1)),
        }
    }
}

/// Dithers `input` with the kernel and scan settings and returns one palette
/// index per pixel.
///
/// Each pixel's error goes only to pixels later in scan order, so the output
/// depends on that order. Tiling or parallel traversal would change it.
///
/// The exact rounding is part of the golden output:
/// - Channels are stored as `f32` and the math runs in `f64`. Every sum is
///   rounded back to `f32` right away, including the value carried to the next
///   pixel.
/// - Tone computes each share as `error * weight / divisor`.
/// - Color computes `weight / divisor` first and then multiplies by the error,
///   so the two modes round differently.
pub(super) fn diffuse(input: QuantizeInput, w: usize, h: usize, settings: &Diffusion) -> Vec<u8> {
    settings.kernel.with_weights(|weights| {
        let divisor = f64::from(weights.divisor);
        match input {
            QuantizeInput::Tone { luma, levels } => {
                // Value of each tone level, q / levels, computed once instead of per pixel.
                let targets: Vec<_> = (0..=levels as usize).map(|q| q as f64 / levels).collect();
                run(
                    [luma],
                    w,
                    h,
                    settings.strength,
                    ScanTaps::new(weights, w, settings.serpentine, f64::from),
                    |[v]| {
                        let q = tone_level(v, levels, 0.5);
                        (q, [targets[q]])
                    },
                    |error, weight| error * weight / divisor,
                )
            }
            QuantizeInput::Color { rgb, colors } => run(
                rgb,
                w,
                h,
                settings.strength,
                ScanTaps::new(weights, w, settings.serpentine, |weight| {
                    f64::from(weight) / divisor
                }),
                |px| {
                    let q = nearest(px, &colors);
                    (q, colors[q])
                },
                |error, fraction| error * fraction,
            ),
        }
    })
}

// Target index for edge pixels, or None when the tap falls outside the image.
fn checked_neighbor(x: usize, y: usize, w: usize, h: usize, tap: &DirectedTap) -> Option<usize> {
    let xx = x.wrapping_add_signed(tap.dx);
    let yy = y + tap.dy;
    (xx < w && yy < h).then(|| yy * w + xx)
}

// Adds error to every tap target `index` resolves. The index rule is a
// parameter so interior and edge pixels share one loop.
fn spread(
    taps: &[DirectedTap],
    index: impl Fn(&DirectedTap) -> Option<usize>,
    mut add: impl FnMut(usize, f64),
) {
    for tap in taps {
        if let Some(j) = index(tap) {
            add(j, tap.factor);
        }
    }
}

// Quantizes `work` in scan order and spreads each pixel's error to later
// pixels. `quantize` returns the palette index and the value it stands for.
// `share` scales one channel's error by a tap factor.
//
// The next pixel's updated value is never written back to `work`. It is
// carried in `pending`, saving a store and reload per pixel, and is rounded to
// f32 like a store so the output is unchanged. A tap at that position would
// update `work` after the read, so its contribution would be lost.
#[inline(always)]
fn run<const N: usize>(
    mut work: [Vec<f32>; N],
    w: usize,
    h: usize,
    strength: f64,
    scan: ScanTaps,
    quantize: impl Fn([f64; N]) -> (usize, [f64; N]),
    share: impl Fn(f64, f64) -> f64,
) -> Vec<u8> {
    // The table's reach keeps index offsets inside the image for either scan direction.
    let (reach_x, reach_y) = scan.reach;
    let interior_x = reach_x..w.saturating_sub(reach_x);
    let interior_y = 0..h.saturating_sub(reach_y);
    let mut out = vec![0; w * h];
    for y in 0..h {
        let row = y * w;
        let row_is_interior = interior_y.contains(&y);
        let (mut x, step, taps) = match &scan.mirrored {
            Some(taps) if y % 2 == 1 => (w - 1, -1, taps),
            _ => (0, 1, &scan.forward),
        };
        let mut pending: [f32; N] = std::array::from_fn(|c| work[c][row + x]);
        for k in 0..w {
            let i = row + x;
            let pixel = pending.map(f64::from);
            let (q, target) = quantize(pixel);
            out[i] = q as u8;
            let errors: [f64; N] = std::array::from_fn(|c| (pixel[c] - target[c]) * strength);

            // Carry the next pixel with its share of the error.
            if k + 1 < w {
                let next = i.wrapping_add_signed(step);
                pending = std::array::from_fn(|c| {
                    (f64::from(work[c][next]) + share(errors[c], scan.next_pixel)) as f32
                });
            }
            let add = |j: usize, factor| {
                for c in 0..N {
                    let v = &mut work[c][j];
                    *v = (f64::from(*v) + share(errors[c], factor)) as f32;
                }
            };
            if row_is_interior && interior_x.contains(&x) {
                spread(
                    taps,
                    |tap| Some(i.wrapping_add_signed(tap.index_offset)),
                    add,
                );
            } else {
                spread(taps, |tap| checked_neighbor(x, y, w, h, tap), add);
            }
            x = x.wrapping_add_signed(step);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Algorithm, Mode, Options, dither};
    use super::*;

    const KERNELS: [Kernel; 5] = [
        Kernel::Atkinson,
        Kernel::FloydSteinberg,
        Kernel::JarvisJudiceNinke,
        Kernel::Stucki,
        Kernel::SierraLite,
    ];

    #[test]
    fn kernel_tables_preserve_error_fraction() {
        for kernel in KERNELS {
            let weights = kernel.with_weights(|weights| weights);
            let sum = if kernel == Kernel::Atkinson {
                6
            } else {
                weights.divisor
            };
            assert_eq!(
                weights.next_pixel + weights.taps.iter().map(|tap| tap.2).sum::<u8>(),
                sum
            );
        }
    }

    #[test]
    fn serpentine_mirrors_the_second_row() {
        let w = 17;
        let row: Vec<_> = (0..w)
            .map(|x| {
                [
                    (x * 13 + 17) as u8,
                    (x * 7 + 3) as u8,
                    (x * 11 + 37) as u8,
                    255,
                ]
            })
            .collect();
        let rgba: Vec<_> = [vec![[0, 0, 0, 255]; w], row.clone()]
            .concat()
            .into_iter()
            .flatten()
            .collect();
        let mirrored: Vec<_> = [vec![[0, 0, 0, 255]; w], row.into_iter().rev().collect()]
            .concat()
            .into_iter()
            .flatten()
            .collect();
        for kernel in KERNELS {
            for mode in [Mode::Tone, Mode::Color] {
                let mut options = Options {
                    mode,
                    algorithm: Algorithm::Diffusion(Diffusion {
                        kernel,
                        ..Diffusion::default()
                    }),
                    ..Options::default()
                };
                let forward = dither(&rgba, w, 2, &options);
                options.algorithm = Algorithm::Diffusion(Diffusion {
                    kernel,
                    serpentine: false,
                    ..Diffusion::default()
                });
                let reverse = dither(&mirrored, w, 2, &options);
                assert_eq!(
                    &forward[w..],
                    reverse[w..].iter().rev().copied().collect::<Vec<_>>(),
                    "{kernel:?} {mode:?}"
                );
            }
        }
    }
}
