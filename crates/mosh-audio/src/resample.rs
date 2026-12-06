//! Resampler settings that playback, capture and file decoding share.

use rubato::{SincInterpolationParameters, SincInterpolationType, WindowFunction};

/// Device and file rates the resamplers are built for. Blocks are 10 ms, so the rate also bounds
/// the block size.
pub(crate) const RATE_RANGE: std::ops::RangeInclusive<u32> = 8_000..=384_000;

pub(crate) const SINC: SincInterpolationParameters = SincInterpolationParameters {
    sinc_len: 128,
    f_cutoff: Some(0.95),
    oversampling_factor: 128,
    interpolation: SincInterpolationType::Linear,
    window: WindowFunction::BlackmanHarris2,
};
