//! Floyd Steinberg kernel, divisor 16.

/// Next pixel and tap weights sum to the divisor, so all of the error is spread.
pub(super) const FLOYD_STEINBERG: super::Weights = super::Weights {
    next_pixel: 7,
    taps: &[(-1, 1, 3), (0, 1, 5), (1, 1, 1)],
    divisor: 16,
};

const _: () = assert!(FLOYD_STEINBERG.is_valid());
