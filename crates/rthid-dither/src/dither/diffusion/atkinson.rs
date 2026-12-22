//! Atkinson kernel, divisor 8.

/// Next pixel and five taps, each weight 1 over divisor 8, so 6/8 of the error
/// is spread on purpose.
pub(super) const ATKINSON: super::Weights = super::Weights {
    next_pixel: 1,
    taps: &[(2, 0, 1), (-1, 1, 1), (0, 1, 1), (1, 1, 1), (0, 2, 1)],
    divisor: 8,
};

const _: () = assert!(ATKINSON.is_valid());
