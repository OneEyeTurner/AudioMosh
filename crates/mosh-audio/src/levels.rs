//! Band levels for the stage visualizer: seven log-spaced bands of what a member hears, with
//! attack and decay, published without a lock.
//!
//! The mix thread feeds an [`Analyzer`] every block it renders, off the real-time callback, and
//! stores the result in [`Levels`], which any thread reads.

use std::f32::consts::TAU;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use mosh_core::wire::CHANNELS;
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

pub const BANDS: usize = 7;

/// Band edges in Hz: geometric from 40 Hz to 10 kHz, 2.2 times wider each band, with the lowest
/// band open down to 20 Hz and the top band up to 16 kHz. A kick drum's fundamental lands in the
/// first band, its click higher up, and a hi-hat in the last.
pub const EDGES_HZ: [f32; BANDS + 1] =
    [20.0, 88.0, 194.0, 426.0, 937.0, 2_062.0, 4_537.0, 16_000.0];

/// Silence brings every band to 0 within this time: the fall from full height plus the 50 ms
/// window still holding the last sound.
pub const DECAY_MS: u32 = 500;

/// A band this far below a full-scale sine, or quieter, is level 0.
const FLOOR_DB: f32 = -50.0;
/// A band this loud or louder, a sine of amplitude 0.32, is level 1.
const FULL_DB: f32 = -10.0;
/// A rising band closes 63% of its gap in this time.
const ATTACK_S: f32 = 0.015;
/// A falling band drops from 1 to 0 in this time.
const FALL_S: f32 = 0.4;
/// The window spans this long at every device rate, so its bins sit 20 Hz apart and a song reads
/// the same on any output. A tone on a bin spills only into its two neighbors, so 40 to 80 Hz stay
/// in the lowest band, which holds the bins at 20, 40, 60 and 80 Hz.
const WINDOW_S: f32 = 0.05;

/// Turns blocks of interleaved stereo audio into band levels from 0 to 1. Each block moves the
/// levels by the time it covers: one FFT over the last window of audio sets each band's target, a
/// band rises toward it quickly and falls toward it at a fixed rate. Allocates only in `new`.
pub struct Analyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// The last `window.len()` mono samples, a ring whose oldest sample is at `at`.
    history: Vec<f32>,
    at: usize,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// The bins of each band. A band above the Nyquist frequency has none and stays at 0.
    bins: [Range<usize>; BANDS],
    /// Scales a band's summed bin power so that a sine of amplitude `a` in it reads `a²`.
    norm: f32,
    rate: f32,
    /// Samples since the last one that was not zero, at most the window length. A window of
    /// silence needs no FFT.
    quiet: usize,
    levels: [f32; BANDS],
}

impl Analyzer {
    /// For audio at `rate` Hz.
    pub fn new(rate: u32) -> Self {
        assert!(rate > 0, "a sample rate");
        let rate = rate as f32;
        // 2400 points at 48 kHz and 2205 at 44.1 kHz: `realfft` takes any length.
        let n = ((rate * WINDOW_S).round() as usize).max(16);
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        // A periodic Hann window: its squares sum to 3n/8.
        let window = (0..n)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos())
            .collect();
        let bin = |hz: f32| ((hz * n as f32 / rate).ceil() as usize).clamp(1, n / 2 + 1);
        let bins = std::array::from_fn(|b| bin(EDGES_HZ[b])..bin(EDGES_HZ[b + 1]));
        Self {
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            history: vec![0.0; n],
            at: 0,
            bins,
            // A sine's power is spread over the bins as n²a²·3/32 on one side of the spectrum.
            norm: 32.0 / (3.0 * (n * n) as f32),
            rate,
            quiet: n,
            levels: [0.0; BANDS],
        }
    }

    /// Takes the next block of interleaved stereo frames.
    pub fn push(&mut self, stereo: &[f32]) {
        let n = self.history.len();
        for frame in stereo.as_chunks::<CHANNELS>().0 {
            let mono = frame.iter().sum::<f32>() / CHANNELS as f32;
            self.history[self.at] = mono;
            self.at = (self.at + 1) % n;
            self.quiet = if mono == 0.0 {
                (self.quiet + 1).min(n)
            } else {
                0
            };
        }
        self.advance(stereo.len() / CHANNELS);
    }

    /// Lets `frames` frames of silence pass, as when the stream renders nothing.
    pub fn silence(&mut self, frames: usize) {
        let n = self.history.len();
        // Once the whole window is quiet, more zeros change nothing.
        for _ in 0..frames.min(n - self.quiet) {
            self.history[self.at] = 0.0;
            self.at = (self.at + 1) % n;
        }
        self.quiet = (self.quiet + frames).min(n);
        self.advance(frames);
    }

    pub fn levels(&self) -> [f32; BANDS] {
        self.levels
    }

    /// Forgets what it heard: every band drops to 0 at once.
    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.quiet = self.history.len();
        self.levels = [0.0; BANDS];
    }

    /// Moves the levels by `frames` frames of time toward what the window holds now.
    fn advance(&mut self, frames: usize) {
        let quiet = self.quiet == self.history.len();
        if quiet && self.levels == [0.0; BANDS] {
            return;
        }
        let target = if quiet { [0.0; BANDS] } else { self.measure() };
        let dt = frames as f32 / self.rate;
        let rise = 1.0 - (-dt / ATTACK_S).exp();
        let fall = dt / FALL_S;
        for (level, target) in self.levels.iter_mut().zip(target) {
            *level = if target > *level {
                *level + (target - *level) * rise
            } else {
                (*level - fall).max(target)
            };
        }
    }

    /// The level each band of the window would show at once.
    fn measure(&mut self) -> [f32; BANDS] {
        let (newer, older) = self.history.split_at(self.at);
        for ((dst, src), w) in self
            .input
            .iter_mut()
            .zip(older.iter().chain(newer))
            .zip(&self.window)
        {
            *dst = src * w;
        }
        self.fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .expect("buffers made by the plan");
        std::array::from_fn(|b| {
            let power: f32 = self.spectrum[self.bins[b].clone()]
                .iter()
                .map(Complex::norm_sqr)
                .sum();
            level_of(power * self.norm)
        })
    }
}

/// Maps a band's power, 1 for a full-scale sine, onto 0 to 1 by its loudness in decibels.
fn level_of(power: f32) -> f32 {
    if power <= 0.0 {
        return 0.0;
    }
    let db = 10.0 * power.log10();
    ((db - FLOOR_DB) / (FULL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// The latest band levels, from 0 to 1. Stores and loads take no lock and may come from any thread:
/// the mix thread stores a mixer's, and my sources' threads store mine in turn as the stage moves
/// between them. A load can mix bands from two stores a block apart, which no one sees in a
/// visualizer.
#[derive(Debug, Default)]
pub struct Levels([AtomicU32; BANDS]);

impl Levels {
    pub fn store(&self, levels: &[f32; BANDS]) {
        for (slot, level) in self.0.iter().zip(levels) {
            slot.store(level.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn load(&self) -> [f32; BANDS] {
        std::array::from_fn(|b| f32::from_bits(self.0[b].load(Ordering::Relaxed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testutil::sine_stereo;

    /// Feeds `ms` of `signal(frame)` in 10 ms blocks of interleaved stereo.
    fn feed(a: &mut Analyzer, rate: u32, start_ms: u32, ms: u32, signal: impl Fn(usize) -> f32) {
        let block = rate as usize / 100;
        let first = start_ms as usize * rate as usize / 1000;
        for b in 0..(ms / 10) as usize {
            let stereo: Vec<f32> = (0..block)
                .flat_map(|i| {
                    let s = signal(first + b * block + i);
                    [s, s]
                })
                .collect();
            a.push(&stereo);
        }
    }

    fn sine(hz: f32, amp: f32, rate: u32) -> impl Fn(usize) -> f32 {
        move |i| amp * (TAU * hz * i as f32 / rate as f32).sin()
    }

    /// A sine at the geometric middle of every band, each of amplitude 0.25.
    fn every_band(rate: u32) -> impl Fn(usize) -> f32 {
        move |i| {
            (0..BANDS)
                .map(|b| {
                    let hz = (EDGES_HZ[b] * EDGES_HZ[b + 1]).sqrt();
                    0.25 * (TAU * hz * i as f32 / rate as f32).sin()
                })
                .sum()
        }
    }

    #[test]
    fn a_60_hz_tone_lifts_the_lowest_band_and_leaves_the_top_band_low() {
        for rate in [44_100, 48_000, 96_000] {
            let mut a = Analyzer::new(rate);
            feed(&mut a, rate, 0, 300, sine(60.0, 0.5, rate));
            let l = a.levels();
            assert!(l[0] > 0.9, "{rate} Hz: lowest band {l:?}");
            assert!(l[BANDS - 1] < 0.05, "{rate} Hz: top band {l:?}");
            // Nothing spills past the lowest band, not even into the second.
            assert!(l[1..].iter().all(|&x| x < 0.05), "{rate} Hz: {l:?}");
        }
    }

    #[test]
    fn a_song_reads_the_same_at_every_device_rate() {
        // The window is 50 ms at every rate, so its bins sit at the same frequencies, and a tone
        // between two bins spills into the next band by the same amount everywhere.
        let at = |rate: u32, hz: f32| {
            let mut a = Analyzer::new(rate);
            feed(&mut a, rate, 0, 300, sine(hz, 0.5, rate));
            a.levels()
        };
        for hz in [50.0, 70.0, 440.0, 1_000.0, 3_000.0] {
            let want = at(48_000, hz);
            for rate in [8_000, 16_000, 22_050, 44_100, 96_000, 192_000, 384_000] {
                let got = at(rate, hz);
                let worst = got
                    .iter()
                    .zip(want)
                    .map(|(g, w)| (g - w).abs())
                    .fold(0.0, f32::max);
                assert!(
                    worst < 0.02,
                    "{hz} Hz at {rate} Hz: {got:?}, at 48 kHz {want:?}"
                );
            }
        }
    }

    #[test]
    fn a_5_khz_tone_lifts_the_top_band_and_leaves_the_lowest_band_low() {
        for rate in [44_100, 48_000, 96_000] {
            let mut a = Analyzer::new(rate);
            feed(&mut a, rate, 0, 300, sine(5_000.0, 0.5, rate));
            let l = a.levels();
            assert!(l[BANDS - 1] > 0.9, "{rate} Hz: top band {l:?}");
            assert!(l[0] < 0.05, "{rate} Hz: lowest band {l:?}");
            assert!(l[..5].iter().all(|&x| x < 0.1), "{rate} Hz: {l:?}");
        }
    }

    #[test]
    fn silence_decays_every_band_to_near_zero_within_the_decay_time() {
        let rate = 48_000;
        for rendered in [true, false] {
            let mut a = Analyzer::new(rate);
            feed(&mut a, rate, 0, 300, every_band(rate));
            let l = a.levels();
            assert!(l.iter().all(|&x| x > 0.8), "every band lit: {l:?}");
            // The bars fall, they do not vanish: 100 ms in, every band still shows.
            let step = |a: &mut Analyzer, ms: u32| {
                if rendered {
                    feed(a, rate, 0, ms, |_| 0.0);
                } else {
                    (0..ms / 10).for_each(|_| a.silence(rate as usize / 100));
                }
            };
            step(&mut a, 100);
            assert!(a.levels().iter().all(|&x| x > 0.3), "{:?}", a.levels());
            step(&mut a, DECAY_MS - 100);
            let l = a.levels();
            assert!(l.iter().all(|&x| x < 0.01), "after {DECAY_MS} ms: {l:?}");
        }
    }

    #[test]
    fn every_band_reads_the_same_for_the_same_sine_level() {
        // A band's level is its power, so a quiet tone reads low wherever it is, and a pink
        // spectrum, as music roughly has, lights every bar about equally.
        let rate = 48_000;
        for b in 0..BANDS {
            let hz = (EDGES_HZ[b] * EDGES_HZ[b + 1]).sqrt();
            let mut a = Analyzer::new(rate);
            feed(&mut a, rate, 0, 300, sine(hz, 0.1, rate));
            // -20 dB sits a quarter of the way down from full.
            let got = a.levels()[b];
            assert!((got - 0.75).abs() < 0.03, "band {b} at {hz} Hz: {got}");
        }
    }

    #[test]
    fn levels_cross_threads_without_a_lock() {
        let levels = Arc::new(Levels::default());
        assert_eq!(levels.load(), [0.0; BANDS]);
        let writer = {
            let levels = levels.clone();
            std::thread::spawn(move || levels.store(&[0.5, 0.25, 1.0, 0.0, 0.125, 0.75, 0.375]))
        };
        writer.join().unwrap();
        assert_eq!(levels.load(), [0.5, 0.25, 1.0, 0.0, 0.125, 0.75, 0.375]);
    }

    #[test]
    fn a_low_device_rate_leaves_the_bands_past_nyquist_empty() {
        let rate = 8_000;
        let mut a = Analyzer::new(rate);
        feed(&mut a, rate, 0, 300, sine(60.0, 0.5, rate));
        let l = a.levels();
        assert!(l[0] > 0.9 && l[BANDS - 1] == 0.0, "{l:?}");
        // The top band starts above 4 kHz, so it has no bins at 8 kHz.
        assert!(a.bins[BANDS - 1].is_empty());
    }

    #[test]
    fn stereo_blocks_of_any_size_land_where_the_tone_is() {
        let rate = 48_000;
        let mut a = Analyzer::new(rate);
        // 960-frame blocks, the size of a 20 ms Opus frame, as a source of mine sends.
        for k in 0..20 {
            a.push(&sine_stereo(60.0, 48_000.0, 0.5, k * 960, 960));
        }
        assert!(a.levels()[0] > 0.9, "{:?}", a.levels());
    }

    /// Cost of one 10 ms block at 48 kHz. Run in release:
    /// `cargo test -p mosh-audio --release --lib levels::tests::cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cost() {
        use std::time::Instant;
        let rate = 48_000;
        let signal = every_band(rate);
        let block: Vec<f32> = (0..480).flat_map(|i| [signal(i), signal(i)]).collect();
        let mut a = Analyzer::new(rate);
        for _ in 0..1_000 {
            a.push(&block);
        }
        let blocks = 100_000;
        let start = Instant::now();
        for _ in 0..blocks {
            a.push(std::hint::black_box(&block));
        }
        let per = start.elapsed().as_secs_f64() / f64::from(blocks);
        let silent = vec![0.0; 960];
        let mut q = Analyzer::new(rate);
        let start = Instant::now();
        for _ in 0..blocks {
            q.push(std::hint::black_box(&silent));
        }
        let quiet = start.elapsed().as_secs_f64() / f64::from(blocks);
        println!(
            "levels: {:.2} us per 10 ms block with sound ({:.3}% of one core at 100 blocks/s), \
             {:.2} us in silence",
            per * 1e6,
            per * 100.0 * 100.0,
            quiet * 1e6
        );
    }
}
