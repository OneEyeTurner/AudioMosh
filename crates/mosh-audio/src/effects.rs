//! Effects on a queued track, run by its owner's queue playback thread between `FileSource::read`
//! and `Sender::push`, so the room hears them through the same stream. Never in an audio callback.
//!
//! The chain is speed, then bass boost, then reverb, then a soft limiter:
//! - Speed is a `rubato` resample: the thread reads the decoder faster or slower and resamples to
//!   48 kHz, so the pitch moves with the speed. 125 % is nightcore, about four semitones up.
//! - Bass boost is an RBJ low shelf at 150 Hz with S = 1: the full gain at 60 Hz within 0.4 dB,
//!   and 1 kHz within 0.05 dB of untouched.
//! - Reverb is Freeverb (Jezar's public domain design): 8 combs and 4 allpasses per channel, its
//!   delays scaled from 44.1 to 48 kHz.
//!
//! A chain with every effect off passes audio through bit for bit.

use mosh_core::room::Effects;
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, SAMPLE_RATE};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Adjustable, Async, FixedAsync, Resampler};

use crate::codec::FRAME_LEN;
use crate::resample::SINC;

/// Where the bass shelf turns, in Hz.
const SHELF_HZ: f32 = 150.0;
/// Speeds span 0.5 to 2 times, so the resample ratio may move 4 times from where it started.
const MAX_RATIO_SPAN: f64 = 4.0;
/// The limiter leaves samples below this alone and bends louder ones toward 1.
const KNEE: f32 = 0.8;

/// A transposed direct form II biquad.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// The RBJ cookbook low shelf with slope 1, keeping the filter's state.
    fn set_low_shelf(&mut self, f0: f32, gain_db: f32) {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * f0 / SAMPLE_RATE as f32;
        let (sin, cos) = w0.sin_cos();
        // S = 1: alpha = sin(w0) / 2 * sqrt(2).
        let alpha = sin / 2.0 * std::f32::consts::SQRT_2;
        let sq = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * cos + sq;
        self.b0 = a * ((a + 1.0) - (a - 1.0) * cos + sq) / a0;
        self.b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos) / a0;
        self.b2 = a * ((a + 1.0) - (a - 1.0) * cos - sq) / a0;
        self.a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos) / a0;
        self.a2 = ((a + 1.0) + (a - 1.0) * cos - sq) / a0;
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

struct Comb {
    buf: Vec<f32>,
    at: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            at: 0,
            store: 0.0,
        }
    }

    fn run(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.at];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.at] = x + self.store * feedback;
        self.at = (self.at + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    at: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len],
            at: 0,
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let delayed = self.buf[self.at];
        self.buf[self.at] = x + delayed * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        delayed - x
    }
}

/// Freeverb with a large, fairly dark room. `mix` is 0 to 1.
struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
}

impl Reverb {
    const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
    const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
    const SPREAD: usize = 23;
    const FEEDBACK: f32 = 0.28 * 0.85 + 0.7;
    const DAMP: f32 = 0.4 * 0.5;
    const INPUT_GAIN: f32 = 0.015;
    /// Freeverb's wet scale, so a full mix is about as loud as the dry signal.
    const WET_SCALE: f32 = 3.0;

    fn new() -> Self {
        let scale = |n: usize| n * SAMPLE_RATE as usize / 44_100;
        let side = |spread: usize| {
            (
                Self::COMBS
                    .iter()
                    .map(|&n| Comb::new(scale(n + spread)))
                    .collect(),
                Self::ALLPASSES
                    .iter()
                    .map(|&n| Allpass::new(scale(n + spread)))
                    .collect(),
            )
        };
        let (cl, al) = side(0);
        let (cr, ar) = side(Self::SPREAD);
        Self {
            combs: [cl, cr],
            allpasses: [al, ar],
        }
    }

    /// The wet signal of one stereo frame.
    fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let input = (l + r) * Self::INPUT_GAIN;
        let mut out = [0.0f32; 2];
        for (ch, o) in out.iter_mut().enumerate() {
            let mut acc = 0.0;
            for c in &mut self.combs[ch] {
                acc += c.run(input, Self::FEEDBACK, Self::DAMP);
            }
            for a in &mut self.allpasses[ch] {
                acc = a.run(acc);
            }
            *o = acc * Self::WET_SCALE;
        }
        (out[0], out[1])
    }
}

/// Bends samples past the knee toward ±1, so a bass boost or a reverb never clips the encoder.
/// Continuous, with slope 1 at the knee.
fn limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let room = 1.0 - KNEE;
    x.signum() * (KNEE + room * ((a - KNEE) / room).tanh())
}

/// The effects chain of one play. Build it when the play starts and change it with [`Chain::set`]
/// while it plays.
pub struct Chain {
    fx: Effects,
    /// Built the first time the speed leaves 100 %, and kept after, so going back to normal
    /// speed does not jump.
    speed: Option<Async<f32>>,
    bass: [Biquad; 2],
    reverb: Option<Reverb>,
    /// Decoded input not used yet, interleaved stereo.
    pending: Vec<f32>,
    resample_in: Vec<f32>,
    ended: bool,
}

impl Chain {
    pub fn new(fx: Effects) -> Self {
        let mut chain = Self {
            fx: Effects::default(),
            speed: None,
            bass: [Biquad::default(); 2],
            reverb: None,
            pending: Vec::with_capacity(4 * FRAME_LEN),
            resample_in: Vec::new(),
            ended: false,
        };
        chain.set(fx);
        chain
    }

    pub fn effects(&self) -> Effects {
        self.fx
    }

    /// Takes new settings at the next frame. A speed change ramps over one frame.
    pub fn set(&mut self, fx: Effects) {
        if fx.speed != 100 && self.speed.is_none() {
            let resampler = Async::<f32>::new_sinc(
                ratio(fx.speed),
                MAX_RATIO_SPAN,
                &SINC,
                FRAME_SAMPLES,
                CHANNELS,
                FixedAsync::Output,
            )
            .expect("the shared sinc settings build for any ratio in range");
            self.resample_in = vec![0.0; resampler.input_frames_max() * CHANNELS];
            self.speed = Some(resampler);
        } else if let Some(r) = &mut self.speed
            && fx.speed != self.fx.speed
        {
            r.set_resample_ratio(ratio(fx.speed), true)
                .expect("speeds in range stay within the ratio span");
        }
        if fx.bass_db != self.fx.bass_db {
            for b in &mut self.bass {
                b.set_low_shelf(SHELF_HZ, f32::from(fx.bass_db));
                // A shelf that was off still holds the state it had then: start it clean.
                if self.fx.bass_db == 0 {
                    (b.z1, b.z2) = (0.0, 0.0);
                }
            }
        }
        // A reverb turned off lets its tail go, so turning it on again never replays an old one.
        if fx.reverb == 0 {
            self.reverb = None;
        } else if self.reverb.is_none() {
            self.reverb = Some(Reverb::new());
        }
        self.fx = fx;
    }

    /// Fills `out` with the next 20 ms, reading the decoder through `read` as the speed needs.
    /// Returns false once the input has ended and nothing of it is left. The last frame is padded
    /// with silence.
    pub fn frame(&mut self, read: &mut dyn FnMut(&mut Vec<f32>) -> usize, out: &mut [f32]) -> bool {
        assert_eq!(out.len(), FRAME_LEN, "one 20 ms frame");
        let need = match &self.speed {
            Some(r) => r.input_frames_next() * CHANNELS,
            None => FRAME_LEN,
        };
        while self.pending.len() < need && !self.ended {
            if read(&mut self.pending) == 0 {
                self.ended = true;
            }
        }
        if self.pending.is_empty() {
            return false;
        }
        let take = need.min(self.pending.len());
        match &mut self.speed {
            None => {
                out[..take].copy_from_slice(&self.pending[..take]);
                out[take..].fill(0.0);
            }
            Some(r) => {
                self.resample_in[..take].copy_from_slice(&self.pending[..take]);
                self.resample_in[take..need].fill(0.0);
                let input = InterleavedSlice::new(&self.resample_in, CHANNELS, need / CHANNELS)
                    .expect("input holds input_frames_max frames");
                let mut output = InterleavedSlice::new_mut(out, CHANNELS, FRAME_SAMPLES)
                    .expect("output holds one frame");
                r.process_into_buffer(&input, &mut output, None)
                    .expect("buffers sized by the resampler");
            }
        }
        self.pending.drain(..take);
        self.shape(out);
        true
    }

    /// Bass, reverb and the limiter, in place. Untouched when both are off.
    fn shape(&mut self, out: &mut [f32]) {
        let (bass, mix) = (self.fx.bass_db > 0, f32::from(self.fx.reverb) / 100.0);
        if !bass && mix == 0.0 {
            return;
        }
        let (frames, _) = out.as_chunks_mut::<CHANNELS>();
        for f in frames {
            let (mut l, mut r) = (f[0], f[1]);
            if bass {
                l = self.bass[0].run(l);
                r = self.bass[1].run(r);
            }
            if mix > 0.0
                && let Some(rev) = &mut self.reverb
            {
                let (wl, wr) = rev.run(l, r);
                let dry = 1.0 - 0.4 * mix;
                l = l * dry + wl * mix;
                r = r * dry + wr * mix;
            }
            f[0] = limit(l);
            f[1] = limit(r);
        }
    }
}

/// The resample ratio, output over input rate, that plays `speed` percent as fast.
fn ratio(speed: u16) -> f64 {
    100.0 / f64::from(speed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = SAMPLE_RATE as f64;

    fn fx(speed: u16, bass_db: u8, reverb: u8) -> Effects {
        Effects {
            speed,
            bass_db,
            reverb,
        }
    }

    /// `secs` of a stereo sine at `amp`.
    fn tone(hz: f64, secs: f64, amp: f32) -> Vec<f32> {
        (0..(RATE * secs) as usize)
            .flat_map(|i| {
                let s = (std::f64::consts::TAU * hz * i as f64 / RATE).sin() as f32 * amp;
                [s, s]
            })
            .collect()
    }

    /// Runs `input` through a chain, read in decoder-sized pieces, until it ends.
    fn run(chain: &mut Chain, input: &[f32]) -> Vec<f32> {
        let mut pieces = input.chunks(2 * 1152);
        let mut read = |buf: &mut Vec<f32>| match pieces.next() {
            Some(p) => {
                buf.extend_from_slice(p);
                p.len()
            }
            None => 0,
        };
        let (mut out, mut frame) = (Vec::new(), vec![0.0; FRAME_LEN]);
        while chain.frame(&mut read, &mut frame) {
            out.extend_from_slice(&frame);
        }
        out
    }

    fn left(x: &[f32]) -> Vec<f32> {
        x.iter().step_by(2).copied().collect()
    }

    /// Frequency from rising zero crossings with linear interpolation.
    fn frequency(x: &[f32]) -> f64 {
        let mut crossings = Vec::new();
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                crossings.push(i as f64 - 1.0 + f64::from(-x[i - 1] / (x[i] - x[i - 1])));
            }
        }
        assert!(crossings.len() > 10, "no tone");
        (crossings.len() - 1) as f64 * RATE / (crossings[crossings.len() - 1] - crossings[0])
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// The level change, in dB, a chain makes to a steady tone: RMS over the last second.
    fn gain_db(chain: &mut Chain, hz: f64) -> f64 {
        let input = tone(hz, 3.0, 0.1);
        let out = left(&run(chain, &input));
        let n = RATE as usize;
        let a = rms(&out[out.len() - n - FRAME_SAMPLES..out.len() - FRAME_SAMPLES]);
        20.0 * (a / rms(&left(&input)[..n])).log10()
    }

    #[test]
    fn no_effects_pass_audio_through_bit_for_bit() {
        let input = tone(440.0, 1.003, 0.5);
        let out = run(&mut Chain::new(Effects::default()), &input);
        assert_eq!(&out[..input.len()], &input[..]);
        assert!(
            out[input.len()..].iter().all(|s| *s == 0.0),
            "only padding after"
        );
        assert_eq!(out.len() % FRAME_LEN, 0);
    }

    #[test]
    fn nightcore_plays_a_440_hz_tone_at_550_hz_in_four_fifths_of_the_time() {
        let input = tone(440.0, 4.0, 0.5);
        let out = left(&run(&mut Chain::new(fx(125, 0, 0)), &input));
        let hz = frequency(&out[4800..out.len() - 9600]);
        assert!((hz - 550.0).abs() < 1.0, "{hz} Hz");
        let secs = out.len() as f64 / RATE;
        assert!((secs - 3.2).abs() <= 0.03, "{secs} s for 4 s at 1.25 times");
    }

    #[test]
    fn slowing_down_lowers_the_pitch_and_stretches_the_time() {
        let input = tone(440.0, 2.0, 0.5);
        let out = left(&run(&mut Chain::new(fx(80, 0, 0)), &input));
        let hz = frequency(&out[4800..out.len() - 9600]);
        assert!((hz - 352.0).abs() < 1.0, "{hz} Hz");
        let secs = out.len() as f64 / RATE;
        assert!((secs - 2.5).abs() <= 0.03, "{secs} s");
    }

    #[test]
    fn bass_boost_raises_60_hz_by_its_gain_and_leaves_1_khz_alone() {
        for db in [6, 12] {
            let low = gain_db(&mut Chain::new(fx(100, db, 0)), 60.0);
            assert!(
                (low - f64::from(db)).abs() < 0.5,
                "+{db} dB: 60 Hz moved {low:.2} dB"
            );
            let mid = gain_db(&mut Chain::new(fx(100, db, 0)), 1000.0);
            assert!(mid.abs() < 0.5, "+{db} dB: 1 kHz moved {mid:.2} dB");
        }
    }

    #[test]
    fn a_loud_bass_boost_never_clips() {
        let input = tone(60.0, 1.0, 1.0);
        let out = run(&mut Chain::new(fx(100, 12, 0)), &input);
        assert!(out.iter().all(|s| s.abs() <= 1.0));
        assert!(out.iter().any(|s| s.abs() > 0.95), "still loud");
    }

    #[test]
    fn reverb_rings_on_after_a_click_and_none_does_not() {
        let mut click = vec![0.0f32; 2 * 48_000];
        click[0] = 1.0;
        click[1] = 1.0;
        let tail = |reverb| {
            let out = left(&run(&mut Chain::new(fx(100, 0, reverb)), &click));
            rms(&out[4800..24_000]) // 100 to 500 ms after the click
        };
        assert_eq!(tail(0), 0.0);
        let wet = tail(60);
        assert!(wet > 1e-4, "tail rms {wet}");
        assert!(tail(100) > wet, "more mix, more tail");
    }

    #[test]
    fn an_effect_turned_off_and_on_again_starts_clean() {
        let mut click = vec![0.0f32; FRAME_LEN];
        click[..2].fill(1.0);
        let silence = vec![0.0f32; FRAME_LEN];
        let mut chain = Chain::new(fx(100, 12, 100));
        let mut out = vec![0.0; FRAME_LEN];
        let mut frame = |chain: &mut Chain, input: &[f32]| {
            let mut once = Some(input);
            let mut read = |buf: &mut Vec<f32>| {
                once.take().map_or(0, |i| {
                    buf.extend_from_slice(i);
                    i.len()
                })
            };
            assert!(chain.frame(&mut read, &mut out));
            out.iter().map(|x| x.abs()).fold(0.0f32, f32::max)
        };
        assert!(frame(&mut chain, &click) > 0.0);
        assert!(
            frame(&mut chain, &silence) > 0.0,
            "the shelf and the reverb ring on"
        );
        chain.set(Effects::NONE);
        assert_eq!(frame(&mut chain, &silence), 0.0);
        chain.set(fx(100, 12, 100));
        assert_eq!(frame(&mut chain, &silence), 0.0, "no old tail comes back");
    }

    #[test]
    fn settings_change_while_it_plays() {
        let mut chain = Chain::new(Effects::default());
        let input = tone(440.0, 6.0, 0.5);
        let mut pieces = input.chunks(2048);
        let mut read = |buf: &mut Vec<f32>| {
            pieces.next().map_or(0, |p| {
                buf.extend_from_slice(p);
                p.len()
            })
        };
        let mut frame = vec![0.0; FRAME_LEN];
        let mut grab = |chain: &mut Chain, frames: usize| {
            let mut out = Vec::new();
            for _ in 0..frames {
                assert!(chain.frame(&mut read, &mut frame));
                out.extend(frame.iter().step_by(2));
            }
            out
        };
        grab(&mut chain, 25);
        chain.set(fx(125, 6, 30));
        grab(&mut chain, 5); // the ramp
        let fast = grab(&mut chain, 50);
        assert!(
            (frequency(&fast) - 550.0).abs() < 2.0,
            "{}",
            frequency(&fast)
        );
        chain.set(Effects::default());
        grab(&mut chain, 5);
        let back = grab(&mut chain, 50);
        assert!(
            (frequency(&back) - 440.0).abs() < 2.0,
            "{}",
            frequency(&back)
        );
        assert_eq!(chain.effects(), Effects::default());
    }

    #[test]
    fn the_limiter_is_continuous_and_bounded() {
        assert_eq!(limit(0.5), 0.5);
        assert_eq!(limit(-KNEE), -KNEE);
        assert!((limit(KNEE + 1e-4) - (KNEE + 1e-4)).abs() < 1e-5);
        assert!(limit(10.0) <= 1.0 && limit(-10.0) >= -1.0);
    }
}
