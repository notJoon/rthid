//! Quantization with ordered or seeded thresholds, without changing channels.
//!
//! Bayer and noise share this path. Each pixel is compared against its own
//! threshold `t` in [0, 1) and no neighbor is ever written, so pixels are
//! independent of each other.

pub(super) mod bayer;
pub(super) mod noise;

use super::{QuantizeInput, nearest, tone_level};

/// Quantizes prepared channels in rows from left to right.
///
/// With N output levels, Tone picks `floor(v * (N - 1) + t)` clamped to
/// 0..=N - 1. Color adds the offset `(t - 0.5) * 1.6 / (N - 1)` equally to
/// R, G and B, then picks the nearest palette color. N is at least 2. This is
/// not an optimized ordered quantizer that mixes the two closest colors.
pub(super) fn threshold(
    input: QuantizeInput,
    w: usize,
    h: usize,
    threshold: impl Fn(usize, usize) -> f64,
) -> Vec<u8> {
    match input {
        QuantizeInput::Tone { luma, levels } => {
            run([luma], w, h, threshold, |[v], t| tone_level(v, levels, t))
        }
        QuantizeInput::Color { rgb, colors } => {
            let spread = 1.6 / (colors.len() - 1) as f64;
            run(rgb, w, h, threshold, |px, t| {
                let d = (t - 0.5) * spread;
                nearest(px.map(|v| v + d), &colors)
            })
        }
    }
}

// Calls `quantize` with each pixel and its threshold. Channels are only read.
fn run<const N: usize>(
    channels: [Vec<f32>; N],
    w: usize,
    h: usize,
    threshold: impl Fn(usize, usize) -> f64,
    quantize: impl Fn([f64; N], f64) -> usize,
) -> Vec<u8> {
    let mut out = vec![0; w * h];
    for (y, row) in out.chunks_exact_mut(w).enumerate() {
        for (x, index) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let pixel = std::array::from_fn(|c| f64::from(channels[c][i]));
            *index = quantize(pixel, threshold(x, y)) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Algorithm, BayerSize, Mode, Options, dither, tests::gradient};

    const ALGORITHMS: [Algorithm; 4] = [
        Algorithm::Bayer(BayerSize::Two),
        Algorithm::Bayer(BayerSize::Four),
        Algorithm::Bayer(BayerSize::Eight),
        Algorithm::Noise { seed: 0 },
    ];

    #[test]
    fn thresholds_repeat_and_noise_changes_with_seed() {
        let rgba = gradient();
        for mode in [Mode::Tone, Mode::Color] {
            for algorithm in ALGORITHMS {
                let mut options = Options {
                    mode,
                    algorithm,
                    ..Options::default()
                };
                let indices = dither(&rgba, 16, 8, &options);
                assert_eq!(indices, dither(&rgba, 16, 8, &options));
                if matches!(algorithm, Algorithm::Noise { .. }) {
                    options.algorithm = Algorithm::Noise { seed: 1 };
                    assert_ne!(indices, dither(&rgba, 16, 8, &options));
                }
            }
        }
    }
}
