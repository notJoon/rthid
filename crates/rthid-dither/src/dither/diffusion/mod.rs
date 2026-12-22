//! Error diffusion with selectable neighbor weights and scan direction.
//!
//! Each kernel names the next pixel weight separately from its remaining taps.
//! Both quantization modes use the same scan loop. Each row selects prepared
//! offsets for its direction and carries the next pixel in scan order.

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
    // Dispatch outside the pixel loop so each instantiation sees constant taps and divisor.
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

struct Weights {
    // Weight for the next pixel in scan order, carried in a register by `run`.
    next_pixel: u8,
    // Every other neighbor as (dx, dy, weight), excluding the next pixel.
    taps: &'static [(isize, usize, u8)],
    divisor: u8,
}

impl Weights {
    const fn is_valid(&self) -> bool {
        let mut i = 0;
        while i < self.taps.len() {
            let (dx, dy, _) = self.taps[i];
            if dx.unsigned_abs() > 2 || dy > 2 || (dy == 0 && dx <= 1) {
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

// A kernel tap mirrored for one scan direction, with its index offset for the
// image width. `dy` stays unsigned because error never goes to earlier rows.
struct DirectedTap {
    dx: isize,
    dy: usize,
    index_offset: isize,
    factor: f64,
}

struct ScanTaps {
    next_pixel: f64,
    forward: Vec<DirectedTap>,
    mirrored: Option<Vec<DirectedTap>>,
}

impl ScanTaps {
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
            next_pixel: factor(weights.next_pixel),
            forward: prepare(1),
            mirrored: serpentine.then(|| prepare(-1)),
        }
    }
}

/// Prepares directional taps and scans one luma channel or three RGB channels.
///
/// Error only reaches pixels not yet processed, so the result depends on the
/// scan order. Tiling or parallel traversal would change the output.
/// Channels are stored as f32, the math runs in f64, and each sum is
/// rounded to f32 immediately, including the value carried to the next pixel.
/// Tone shares are error * weight / divisor. Color rounds weight / divisor first.
pub(super) fn diffuse(input: QuantizeInput, w: usize, h: usize, settings: &Diffusion) -> Vec<u8> {
    settings.kernel.with_weights(|weights| {
        let divisor = f64::from(weights.divisor);
        match input {
            QuantizeInput::Tone { luma, levels } => {
                // Each level has one reconstruction value for the entire scan.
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

fn checked_neighbor(x: usize, y: usize, w: usize, h: usize, tap: &DirectedTap) -> Option<usize> {
    let xx = x.wrapping_add_signed(tap.dx);
    let yy = y + tap.dy;
    (xx < w && yy < h).then(|| yy * w + xx)
}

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
    // Table validation bounds every displacement to two pixels.
    let interior_x = 2..w.saturating_sub(2);
    let interior_y = 0..h.saturating_sub(2);
    let mut out = vec![0; w * h];
    for y in 0..h {
        let (mut x, step, taps) = match &scan.mirrored {
            Some(taps) if y % 2 == 1 => (w - 1, -1, taps),
            _ => (0, 1, &scan.forward),
        };
        let mut pending: [f32; N] = std::array::from_fn(|c| work[c][y * w + x]);
        for k in 0..w {
            let i = y * w + x;
            let pixel = pending.map(f64::from);
            let (q, target) = quantize(pixel);
            out[i] = q as u8;
            let errors: [f64; N] = std::array::from_fn(|c| (pixel[c] - target[c]) * strength);

            // Carry the rounded next value directly into the next iteration.
            if k + 1 < w {
                let next = i.wrapping_add_signed(step);
                pending = std::array::from_fn(|c| {
                    (f64::from(work[c][next]) + share(errors[c], scan.next_pixel)) as f32
                });
            }
            let add = |j: usize, weight| {
                for c in 0..N {
                    let v = &mut work[c][j];
                    *v = (f64::from(*v) + share(errors[c], weight)) as f32;
                }
            };
            if interior_y.contains(&y) && interior_x.contains(&x) {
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
    fn kernel_tables_preserve_error_fraction_and_bounds() {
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
