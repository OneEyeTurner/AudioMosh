//! Band levels for the stage visualizer: seven log-spaced bands of what a member hears, with
//! attack and decay, and a count of its bass onsets, published without a lock.
//!
//! The mix thread feeds an [`Analyzer`] every block it renders, off the real-time callback, and
//! stores the [`Reading`] in [`Levels`], which any thread reads.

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
/// An onset needs the lowest band's rise to beat the mean of the last 100 rises by this many
/// standard deviations, and to be at least [`ONSET_FLOOR`].
const ONSET_K: f32 = 3.0;
/// A rise of the lowest band's target smaller than this is never an onset, however quiet the past.
const ONSET_FLOOR: f32 = 0.2;
/// Two onsets are at least this far apart: a kick drum's tail never counts twice.
const ONSET_MIN_GAP_S: f32 = 0.27;
/// How many blocks of rises the onset threshold remembers: a second at 100 blocks a second.
const ONSET_HISTORY: usize = 100;

/// What the stage visualizer reads: the band levels and how many bass onsets the song has had.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub bands: [f32; BANDS],
    /// Counts bass onsets, one more for each, and wraps from 255 to 0. A reader sees a beat when
    /// it changes.
    pub beats: u8,
}

/// Which analyzer measured a [`Reading`]: each keeps a beat count of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meter {
    /// Nothing measures: the stage is empty.
    None,
    /// The tap on my own live share while it holds the stage.
    Tap,
    /// The mixer, on the stage stream this member hears.
    Mixer,
}

/// One beat count across the analyzers that take turns measuring the stage. Each analyzer counts
/// on its own, so a reader that went from one to the other would see the count jump, and take
/// the jump for a beat. This one moves only by what the same analyzer counted since its last
/// reading; the first reading from another analyzer moves it by nothing. Packs into a `u32`, so a
/// reader on any thread can keep it in an atomic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarriedBeats {
    meter: Meter,
    /// The count `meter` gave last.
    raw: u8,
    /// The count the reader sees.
    shown: u8,
}

impl CarriedBeats {
    pub const START: Self = Self {
        meter: Meter::None,
        raw: 0,
        shown: 0,
    };

    /// After a reading of `raw` from `meter`.
    pub fn next(self, meter: Meter, raw: u8) -> Self {
        let shown = if meter == self.meter {
            self.shown.wrapping_add(raw.wrapping_sub(self.raw))
        } else {
            self.shown
        };
        Self { meter, raw, shown }
    }

    /// The count the reader sees.
    pub fn shown(self) -> u8 {
        self.shown
    }

    pub fn to_bits(self) -> u32 {
        let meter = match self.meter {
            Meter::None => 0,
            Meter::Tap => 1,
            Meter::Mixer => 2,
        };
        (meter << 16) | (u32::from(self.raw) << 8) | u32::from(self.shown)
    }

    pub fn from_bits(bits: u32) -> Self {
        let meter = match bits >> 16 {
            1 => Meter::Tap,
            2 => Meter::Mixer,
            _ => Meter::None,
        };
        Self {
            meter,
            raw: (bits >> 8) as u8,
            shown: bits as u8,
        }
    }
}

/// Finds the kick drum: a sudden rise of the lowest band's target well above its recent rises.
/// Fixed storage, so it never allocates.
struct Onsets {
    /// The last `n` rises, a ring whose next slot is `at`.
    rises: [f32; ONSET_HISTORY],
    n: usize,
    at: usize,
    prev: Option<f32>,
    /// Time since the last onset.
    since_s: f32,
}

impl Onsets {
    fn new() -> Self {
        Self {
            rises: [0.0; ONSET_HISTORY],
            n: 0,
            at: 0,
            prev: None,
            since_s: f32::INFINITY,
        }
    }

    /// Takes the lowest band's raw target for a block that covers `dt_s` seconds, and says
    /// whether a beat starts in it. The first target only sets the level to rise from.
    fn push(&mut self, target: f32, dt_s: f32) -> bool {
        self.since_s += dt_s;
        let Some(prev) = self.prev.replace(target) else {
            return false;
        };
        let rise = (target - prev).max(0.0);
        let seen = &self.rises[..self.n];
        let mean = seen.iter().sum::<f32>() / self.n.max(1) as f32;
        let var = seen.iter().map(|r| r * r).sum::<f32>() / self.n.max(1) as f32 - mean * mean;
        let threshold = ONSET_FLOOR.max(mean + ONSET_K * var.max(0.0).sqrt());
        self.rises[self.at] = rise;
        self.at = (self.at + 1) % ONSET_HISTORY;
        self.n = (self.n + 1).min(ONSET_HISTORY);
        let beat = rise > threshold && self.since_s >= ONSET_MIN_GAP_S;
        if beat {
            self.since_s = 0.0;
        }
        beat
    }

    fn reset(&mut self) {
        *self = Self::new();
    }
}

/// Turns blocks of interleaved stereo audio into band levels from 0 to 1. Each block moves the
/// levels by the time it covers: one FFT over the last window of audio sets each band's target, a
/// band rises toward it quickly and falls toward it at a fixed rate. Each block's raw lowest-band
/// target also feeds an onset finder that counts the song's kick drum. Allocates only in `new`.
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
    onsets: Onsets,
    beats: u8,
    /// Multiplies every band's power: see [`Analyzer::hear_at`].
    makeup: f32,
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
            onsets: Onsets::new(),
            beats: 0,
            makeup: 1.0,
        }
    }

    /// Reads the audio as `gain` times its amplitude from the next block on, for a stream that
    /// plays under the level its bands should show. It changes no sample. [`Analyzer::reset`]
    /// keeps it.
    pub fn hear_at(&mut self, gain: f32) {
        self.makeup = gain * gain;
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

    /// How many bass onsets it has heard since it was built, modulo 256. [`Analyzer::reset`] keeps
    /// it, so a reader never sees the count jump back.
    pub fn beats(&self) -> u8 {
        self.beats
    }

    pub fn reading(&self) -> Reading {
        Reading {
            bands: self.levels,
            beats: self.beats,
        }
    }

    /// Forgets what it heard: every band drops to 0 at once and the onset finder starts over. The
    /// beat count stays.
    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.quiet = self.history.len();
        self.levels = [0.0; BANDS];
        self.onsets.reset();
    }

    /// Moves the levels by `frames` frames of time toward what the window holds now, and counts a
    /// beat when the lowest band's target jumps. The target is the window's own, before attack and
    /// fall, so the jump is as sharp as the kick. A block that is quiet with every band at 0 feeds
    /// the onset finder nothing.
    fn advance(&mut self, frames: usize) {
        let quiet = self.quiet == self.history.len();
        if quiet && self.levels == [0.0; BANDS] {
            return;
        }
        let target = if quiet { [0.0; BANDS] } else { self.measure() };
        let dt = frames as f32 / self.rate;
        if self.onsets.push(target[0], dt) {
            self.beats = self.beats.wrapping_add(1);
        }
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
            level_of(power * self.norm * self.makeup)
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

/// The latest [`Reading`]. Stores and loads take no lock and may come from any thread: the mix
/// thread stores a mixer's, and my sources' threads [`Levels::add`] mine in turn as the stage moves
/// between them. A load can mix bands from two stores a block apart, or bands and a beat count from
/// two, which no one sees in a visualizer.
#[derive(Debug, Default)]
pub struct Levels {
    bands: [AtomicU32; BANDS],
    /// The beat count modulo 256 in its low byte.
    beats: AtomicU32,
}

impl Levels {
    /// One analyzer's reading, its count and all.
    pub fn store(&self, reading: &Reading) {
        self.store_bands(&reading.bands);
        self.beats
            .store(u32::from(reading.beats), Ordering::Relaxed);
    }

    /// For analyzers that take turns: stores `reading`'s bands, and adds to the count they share
    /// what `reading`'s own count moved since `counted`, which each analyzer keeps for itself. Each
    /// counts on its own, so storing its count would jump the shared one when the turn passes, and
    /// a store from the last turn that lands late would jump it back.
    pub fn add(&self, reading: &Reading, counted: &mut u8) {
        let onsets = reading.beats.wrapping_sub(*counted);
        *counted = reading.beats;
        self.store_bands(&reading.bands);
        self.beats.fetch_add(u32::from(onsets), Ordering::Relaxed);
    }

    fn store_bands(&self, bands: &[f32; BANDS]) {
        for (slot, level) in self.bands.iter().zip(bands) {
            slot.store(level.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn load(&self) -> Reading {
        Reading {
            bands: std::array::from_fn(|b| f32::from_bits(self.bands[b].load(Ordering::Relaxed))),
            beats: self.beats.load(Ordering::Relaxed) as u8,
        }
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
    fn a_tone_heard_at_twice_its_amplitude_reads_like_one_twice_as_strong() {
        let rate = 48_000;
        let read = |amp: f32, gain: f32| {
            let mut a = Analyzer::new(rate);
            a.hear_at(gain);
            feed(&mut a, rate, 0, 300, sine(500.0, amp, rate));
            a.reset();
            feed(&mut a, rate, 300, 300, sine(500.0, amp, rate));
            a.levels()
        };
        let (made_up, strong) = (read(0.05, 2.0), read(0.1, 1.0));
        for (a, b) in made_up.iter().zip(strong) {
            assert!((a - b).abs() < 1e-3, "{made_up:?} against {strong:?}");
        }
        // 6 dB is 0.15 of the 40 dB the bars span.
        let quiet = read(0.05, 1.0);
        assert!((made_up[3] - quiet[3] - 0.15).abs() < 0.005, "{quiet:?}");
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
    fn a_reading_crosses_threads_without_a_lock() {
        let levels = Arc::new(Levels::default());
        assert_eq!(levels.load(), Reading::default());
        let reading = Reading {
            bands: [0.5, 0.25, 1.0, 0.0, 0.125, 0.75, 0.375],
            beats: 200,
        };
        let writer = {
            let levels = levels.clone();
            std::thread::spawn(move || levels.store(&reading))
        };
        writer.join().unwrap();
        assert_eq!(levels.load(), reading);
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

    const RATE: u32 = 48_000;

    /// A kick drum at `at_ms` into a signal: a 60 Hz burst that dies away in about 100 ms.
    fn kick(ms_into: f32) -> f32 {
        if ms_into < 0.0 {
            return 0.0;
        }
        let t = ms_into / 1000.0;
        0.8 * (-t / 0.04).exp() * (TAU * 60.0 * t).sin()
    }

    /// A kick every `every_ms`, the first at 0.
    fn kicks(every_ms: f32) -> impl Fn(usize) -> f32 {
        move |i| {
            let ms = i as f32 * 1000.0 / RATE as f32;
            kick(ms % every_ms)
        }
    }

    /// A 5 kHz tick every 125 ms: the hi-hat, with nothing below it.
    fn hats(i: usize) -> f32 {
        let ms = i as f32 * 1000.0 / RATE as f32 % 125.0;
        let t = ms / 1000.0;
        0.8 * (-t / 0.02).exp() * (TAU * 5_000.0 * t).sin()
    }

    fn beats_in(ms: u32, signal: impl Fn(usize) -> f32) -> u8 {
        let mut a = Analyzer::new(RATE);
        feed(&mut a, RATE, 0, ms, signal);
        a.beats()
    }

    #[test]
    fn a_kick_every_half_second_counts_ten_beats_in_five_seconds() {
        let beats = beats_in(5_000, kicks(500.0));
        assert!((9..=11).contains(&beats), "{beats} beats");
    }

    #[test]
    fn a_kick_counts_at_every_device_rate() {
        for rate in [44_100, 48_000, 96_000] {
            let mut a = Analyzer::new(rate);
            let signal = move |i: usize| kick((i as f32 * 1000.0 / rate as f32) % 500.0);
            feed(&mut a, rate, 0, 5_000, signal);
            assert!(
                (9..=11).contains(&a.beats()),
                "{rate} Hz: {} beats",
                a.beats()
            );
        }
    }

    #[test]
    fn a_steady_60_hz_tone_counts_one_beat_at_its_start_and_no_more() {
        assert_eq!(beats_in(5_000, sine(60.0, 0.5, RATE)), 1);
    }

    #[test]
    fn a_hi_hat_pattern_alone_counts_no_beat() {
        assert_eq!(beats_in(5_000, hats), 0);
    }

    #[test]
    fn silence_counts_no_beat() {
        assert_eq!(beats_in(5_000, |_| 0.0), 0);
        let mut a = Analyzer::new(RATE);
        for _ in 0..500 {
            a.silence(RATE as usize / 100);
        }
        assert_eq!(a.reading(), Reading::default());
    }

    #[test]
    fn kicks_150_ms_apart_count_at_most_one_beat_per_270_ms() {
        let ms = 3_000;
        let beats = u32::from(beats_in(ms, kicks(150.0)));
        // One at 0 ms, then at most one more in each 270 ms after it.
        assert!(beats <= ms / 270 + 1, "{beats} beats");
        assert!(beats >= 5, "{beats} beats");
    }

    #[test]
    fn a_kick_after_a_silence_counts_again() {
        let mut a = Analyzer::new(RATE);
        feed(&mut a, RATE, 0, 1_000, kicks(500.0));
        let before = a.beats();
        feed(&mut a, RATE, 1_000, 2_000, |_| 0.0);
        assert_eq!(a.beats(), before);
        feed(&mut a, RATE, 3_000, 1_000, kicks(500.0));
        assert!(a.beats() > before, "{} then {}", before, a.beats());
    }

    #[test]
    fn the_beat_count_wraps_from_255_to_0_and_survives_a_reset() {
        let mut a = Analyzer::new(RATE);
        let signal = kicks(400.0);
        let (mut last, mut wrapped) = (a.beats(), false);
        let block = RATE as usize / 100;
        for b in 0..30_000 {
            let stereo: Vec<f32> = (0..block)
                .flat_map(|i| {
                    let s = signal(b * block + i);
                    [s, s]
                })
                .collect();
            a.push(&stereo);
            let now = a.beats();
            assert!(
                now == last || now == last.wrapping_add(1),
                "{last} then {now}"
            );
            wrapped |= last == 255 && now == 0;
            last = now;
            if wrapped {
                break;
            }
        }
        assert!(wrapped, "stopped at {last}");
        let at = a.beats();
        a.reset();
        assert_eq!(a.reading().beats, at);
        assert_eq!(a.reading().bands, [0.0; BANDS]);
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

    #[test]
    fn a_carried_count_moves_with_one_analyzer_and_not_when_another_takes_over() {
        let c = CarriedBeats::START.next(Meter::Mixer, 40);
        assert_eq!(c.shown(), 0, "the first reading is a baseline");
        let c = c.next(Meter::Mixer, 42);
        assert_eq!(c.shown(), 2, "two beats in the mixer");
        let c = c.next(Meter::Tap, 7);
        assert_eq!(c.shown(), 2, "the tap takes over: no beat");
        let c = c.next(Meter::Tap, 8);
        assert_eq!(c.shown(), 3, "one beat in the tap");
        let c = c.next(Meter::None, 0).next(Meter::Mixer, 43);
        assert_eq!(
            c.shown(),
            3,
            "an empty stage, then the mixer again: no beat"
        );
        let c = c.next(Meter::Mixer, 44);
        assert_eq!(c.shown(), 4);
    }

    #[test]
    fn analyzers_that_take_turns_add_to_one_count() {
        let levels = Levels::default();
        let (mut a, mut b) = (0, 0);
        let heard = |beats| Reading {
            bands: [0.5; BANDS],
            beats,
        };
        levels.add(&heard(37), &mut a);
        assert_eq!(levels.load().beats, 37);
        // The stage moves to B, and A's last store lands after B's first.
        levels.add(&heard(2), &mut b);
        levels.add(&heard(37), &mut a);
        assert_eq!(levels.load().beats, 39);
        levels.add(&heard(5), &mut b);
        assert_eq!(levels.load().beats, 42);
        // Back to A, which hears 220 more: its own count wraps past 255, and so does the shared one.
        levels.add(&heard(1), &mut a);
        assert_eq!(levels.load().beats, 6);
    }

    #[test]
    fn a_carried_count_wraps_with_the_analyzers_and_survives_its_bits() {
        let mut c = CarriedBeats::START.next(Meter::Tap, 250);
        for raw in [253u8, 255, 1, 4] {
            c = c.next(Meter::Tap, raw);
        }
        assert_eq!(c.shown(), 10, "250 to 4 is ten beats across the wrap");
        for raw in 5u8..=255 {
            c = c.next(Meter::Tap, raw);
        }
        assert_eq!(
            c.shown(),
            5,
            "251 beats more: 261, wrapped from 255 to 0 as the analyzers do"
        );
        for meter in [Meter::None, Meter::Tap, Meter::Mixer] {
            let c = CarriedBeats::START.next(meter, 77).next(meter, 80);
            assert_eq!(CarriedBeats::from_bits(c.to_bits()), c);
        }
    }
}
