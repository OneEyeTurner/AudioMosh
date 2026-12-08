//! Undoing an app's own OS volume, so friends hear a shared app at its full level however loud
//! the sharer listens. Pure, so tests run on every OS.
//!
//! The OS scales an app's samples by a linear factor before AudioMosh reads them. Multiplying by
//! the inverse restores them: in `f32` the round trip is exact to a rounding step. A muted app
//! stays silent, and so does an app turned down past [`FLOOR`], so the boost never passes
//! `1 / FLOOR`.

use std::sync::atomic::{AtomicU32, Ordering};

/// The quietest app volume AudioMosh restores, −60 dB. Desktop mixers map their sliders to the
/// cube of the linear factor, so this is 10% on a PulseAudio, GNOME or KDE app slider; +40 dB
/// would already silence an app at 21%. Below it the app counts as silent.
pub(crate) const FLOOR: f32 = 0.001;

/// The gain that undoes an app volume, given as the linear factor the OS applied to the app's
/// samples. A factor under [`FLOOR`], or one that is not a number, gives 0: silence.
pub(crate) fn undo(applied: f32) -> f32 {
    if applied >= FLOOR { 1.0 / applied } else { 0.0 }
}

/// One sample scaled by its gain. A boosted sample (gain over 1) is clamped to full scale: the OS
/// changes an app's volume a period or so before AudioMosh hears of it, so for that period a
/// boost can meet audio the app already plays louder. The clamp keeps that from going past full
/// scale. Gain 0 is silence.
pub(crate) fn apply(x: f32, g: f32) -> f32 {
    if g == 0.0 {
        0.0
    } else if g > 1.0 {
        (x * g).clamp(-1.0, 1.0)
    } else {
        x * g
    }
}

/// One stereo frame from one frame of slot channels, laid out slot after slot as left, right:
/// each channel through [`apply`] with its gain, summed. A channel with gain 0 is skipped.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn mix_frame(frame: &[f32], gains: &[f32]) -> [f32; 2] {
    let mut out = [0.0f32; 2];
    for (pair, g) in frame
        .as_chunks::<2>()
        .0
        .iter()
        .zip(gains.as_chunks::<2>().0)
    {
        for side in 0..2 {
            if g[side] != 0.0 {
                out[side] += apply(pair[side], g[side]);
            }
        }
    }
    out
}

/// `N` gains as `f32` bits. A watch thread stores them and the capture reads them, so neither
/// ever waits.
pub(crate) struct Gains<const N: usize>([AtomicU32; N]);

impl<const N: usize> Gains<N> {
    pub(crate) fn new(gain: f32) -> Self {
        Gains(std::array::from_fn(|_| AtomicU32::new(gain.to_bits())))
    }

    pub(crate) fn store(&self, gains: &[f32; N]) {
        for (a, g) in self.0.iter().zip(gains) {
            a.store(g.to_bits(), Ordering::Relaxed);
        }
    }

    pub(crate) fn load(&self) -> [f32; N] {
        std::array::from_fn(|i| f32::from_bits(self.0[i].load(Ordering::Relaxed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inverse_restores_the_samples() {
        for applied in [1.0f32, 0.25, 0.015625, 0.1, 0.0011, 1.5, 10.0] {
            let g = undo(applied);
            for x in [0.5f32, -0.123_456, 0.999_9, 1e-3] {
                let back = (x * applied) * g;
                assert!(
                    (back - x).abs() <= x.abs() * 4.0 * f32::EPSILON,
                    "{x} at {applied} came back as {back}"
                );
            }
        }
    }

    #[test]
    fn under_the_floor_is_silence_and_the_boost_is_capped() {
        assert_eq!(undo(FLOOR), 1.0 / FLOOR);
        assert!(undo(FLOOR) <= 1000.0 + 1e-3);
        for applied in [
            FLOOR * 0.999,
            0.0005,
            0.0,
            -0.5,
            f32::NAN,
            f32::NEG_INFINITY,
        ] {
            assert_eq!(undo(applied), 0.0, "{applied}");
        }
        assert_eq!(undo(f32::INFINITY), 0.0);
    }

    #[test]
    fn a_mute_is_a_factor_of_zero_and_stays_silent() {
        let g = undo(0.0);
        assert_eq!(mix_frame(&[0.0, 0.0], &[g, g]), [0.0, 0.0]);
        // Even if a sample got through, a muted slot adds nothing.
        assert_eq!(mix_frame(&[0.7, -0.7], &[g, g]), [0.0, 0.0]);
    }

    #[test]
    fn several_apps_at_different_volumes_each_come_back_at_full_level() {
        // Three apps play 0.5, -0.4 and 0.3 on both sides, at volumes 0.25, 0.01 and 1.
        let original = [0.5f32, -0.4, 0.3];
        let volumes = [0.25f32, 0.01, 1.0];
        let frame: Vec<f32> = original
            .iter()
            .zip(volumes)
            .flat_map(|(x, v)| [x * v, x * v])
            .collect();
        let gains: Vec<f32> = volumes.iter().flat_map(|&v| [undo(v), undo(v)]).collect();
        let [l, r] = mix_frame(&frame, &gains);
        let want: f32 = original.iter().sum();
        assert!(
            (l - want).abs() < 1e-6 && (r - want).abs() < 1e-6,
            "{l} {r}"
        );
        // One gain after PipeWire's sum cannot do this: the sum is 0.121, and no single factor
        // turns it into 0.4 while keeping each app's share.
    }

    #[test]
    fn left_and_right_take_their_own_gains() {
        let [l, r] = mix_frame(&[0.25, 0.05], &[undo(0.5), undo(0.1)]);
        assert!((l - 0.5).abs() < 1e-6 && (r - 0.5).abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn a_boosted_slot_is_clamped_to_full_scale_and_an_unboosted_one_is_not() {
        // The app went from 0.01 to full volume a period before its gain caught up.
        assert_eq!(mix_frame(&[0.8, -0.8], &[100.0, 100.0]), [1.0, -1.0]);
        // Unity and cuts pass as they are, as before the undo existed.
        assert_eq!(mix_frame(&[1.5, -1.5], &[1.0, 1.0]), [1.5, -1.5]);
        assert_eq!(
            mix_frame(&[1.5, 0.0, 1.5, 0.0], &[1.0, 1.0, 1.0, 1.0]),
            [3.0, 0.0]
        );
    }

    #[test]
    fn gains_round_trip_through_the_atomics() {
        let g = Gains::<3>::new(1.0);
        assert_eq!(g.load(), [1.0; 3]);
        g.store(&[0.0, 4.0, 1000.0]);
        assert_eq!(g.load(), [0.0, 4.0, 1000.0]);
    }

    #[test]
    fn unused_slots_add_nothing() {
        let frame = [0.1, 0.2, 0.9, 0.9];
        assert_eq!(mix_frame(&frame, &[1.0, 1.0, 0.0, 0.0]), [0.1, 0.2]);
    }
}
