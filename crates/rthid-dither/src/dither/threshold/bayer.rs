//! Recursive Bayer matrices for ordered thresholds.
//!
//! Each matrix grows from `[[0]]` by doubling. Every step multiplies the
//! previous ranks by 4 and adds the quadrant offsets `0 2 / 3 1`.

/// Ordered dithering matrix size.
///
/// Only 2, 4 and 8 exist, so an unsupported size cannot be expressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BayerSize {
    /// Repeats every two rows and columns.
    Two,
    /// Repeats every four rows and columns.
    #[default]
    Four,
    /// Repeats every eight rows and columns.
    Eight,
}

fn matrix(size: BayerSize) -> ([[u8; 8]; 8], usize) {
    let n = match size {
        BayerSize::Two => 2,
        BayerSize::Four => 4,
        BayerSize::Eight => 8,
    };
    let mut matrix = [[0; 8]; 8];
    let mut k = 1;
    while k < n {
        let previous = matrix;
        for y in 0..k * 2 {
            for x in 0..k * 2 {
                matrix[y][x] = previous[y % k][x % k] * 4
                    + [[0, 2], [3, 1]][usize::from(y >= k)][usize::from(x >= k)];
            }
        }
        k *= 2;
    }
    (matrix, n)
}

/// Prepares a matrix once for all pixels in an image.
///
/// Rank r of an n by n matrix maps to the threshold `(r + 0.5) / n²`. The
/// table is built once per call and the pattern repeats with `x % n` and `y % n`.
pub(in crate::dither) fn threshold(size: BayerSize) -> impl Fn(usize, usize) -> f64 {
    let (matrix, n) = matrix(size);
    let thresholds: [[f64; 8]; 8] =
        matrix.map(|row| row.map(|m| (f64::from(m) + 0.5) / (n * n) as f64));
    move |x, y| thresholds[y % n][x % n]
}

// For two unadjusted tone levels, compare byte luma directly to 1 - threshold.
// The closest unequal integer luma and cutoff differ by at least 1/16 in
// these units, larger than both f32 rounding errors combined (< 0.016).
// At equality normalized u8 channels round upward or exactly, preserving >=.
pub(in crate::dither) fn binary_tone(rgba: &[u8], w: usize, size: BayerSize) -> Vec<u8> {
    let threshold = threshold(size);
    let cutoffs: [[u32; 8]; 8] = std::array::from_fn(|y| {
        std::array::from_fn(|x| ((1.0 - threshold(x, y)) * 255_000.0).ceil() as u32)
    });
    let pixels = rgba.as_chunks::<4>().0;
    let mut output = vec![0; pixels.len()];
    for (y, (row, dest)) in pixels
        .chunks_exact(w)
        .zip(output.chunks_exact_mut(w))
        .enumerate()
    {
        let cutoffs = &cutoffs[y % 8];
        let quantize = |[r, g, b, _]: [u8; 4], cutoff| {
            let luma = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
            u8::from(luma >= cutoff)
        };
        let (blocks, tail) = row.as_chunks::<8>();
        let (blocks_out, tail_out) = dest.as_chunks_mut::<8>();
        for (block, out) in blocks.iter().zip(blocks_out) {
            *out = std::array::from_fn(|x| quantize(block[x], cutoffs[x]));
        }
        for (x, out) in tail_out.iter_mut().enumerate() {
            *out = quantize(tail[x], cutoffs[x]);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_tone_agrees_at_cutoffs_and_row_tails() {
        use crate::dither::{luma, tone_level};
        for size in [BayerSize::Two, BayerSize::Four, BayerSize::Eight] {
            let threshold = threshold(size);
            let w = 259;
            let mut rgba = Vec::new();
            let mut expected = Vec::new();
            for y in 0..256 {
                for x in 0..w {
                    let t = threshold(x, y);
                    let r = (x * 37 % 256) as u8;
                    let g = y as u8;
                    let boundary =
                        ((1.0 - t) * 255000.0 - 299.0 * f64::from(r) - 587.0 * f64::from(g))
                            / 114.0;
                    let b = if x % 2 == 0 {
                        boundary.ceil()
                    } else {
                        boundary.floor()
                    } as u8;
                    rgba.extend_from_slice(&[r, g, b, 0]);
                    let v =
                        luma([r, g, b].map(|c| f64::from((f64::from(c) / 255.0) as f32))) as f32;
                    expected.push(tone_level(f64::from(v), 1.0, t) as u8);
                }
            }
            assert_eq!(binary_tone(&rgba, w, size), expected);
        }
    }

    #[test]
    fn recursive_matrices_have_expected_ranks() {
        for (size, expected) in [
            (BayerSize::Two, vec![vec![0, 2], vec![3, 1]]),
            (
                BayerSize::Four,
                vec![
                    vec![0, 8, 2, 10],
                    vec![12, 4, 14, 6],
                    vec![3, 11, 1, 9],
                    vec![15, 7, 13, 5],
                ],
            ),
        ] {
            let (matrix, n) = matrix(size);
            let rows: Vec<_> = matrix[..n].iter().map(|row| row[..n].to_vec()).collect();
            assert_eq!(rows, expected);
        }
        let (matrix, _) = matrix(BayerSize::Eight);
        let mut ranks = matrix.into_iter().flatten().collect::<Vec<_>>();
        ranks.sort_unstable();
        assert_eq!(ranks, (0..64).collect::<Vec<_>>());
    }
}
