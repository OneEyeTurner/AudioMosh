//! Effects on a queued track, run by its owner's queue playback thread between `FileSource::read`
//! and `Sender::push`, so the room hears them through the same stream. Never in an audio callback.
//!
//! The chain is speed and pitch, then bass boost, then reverb, then a limiter:
//! - Speed reads the decoder faster or slower. With the pitch moving along (`pitch: None`) it is a
//!   `rubato` resample, as on a record: 125 % is nightcore, about four semitones up. `rubato`
//!   fixes a resampler's anti-alias filter from the ratio it is built with, so each speed gets a
//!   resampler of its own. With the pitch apart (`pitch: Some(semitones)`) it is an `audio-stretch`
//!   time-stretch, which keeps the pitch at any speed and moves it by the semitones. Each way keeps
//!   its own place in the track, and a change of way starts the new one where the old one plays,
//!   primed with the input around there, and crossfades to it over a frame.
//! - Bass boost is an RBJ low shelf at 150 Hz with S = 1: the full gain at 60 Hz within 0.4 dB,
//!   and 1 kHz within 0.05 dB of untouched.
//! - Reverb is Freeverb (Jezar's public domain design): 8 combs and 4 allpasses per channel, its
//!   delays scaled from 44.1 to 48 kHz. Its tail rings on for up to 2 s after the track ends, and
//!   fades out over the last 200 ms of that.
//! - The limiter turns the whole signal down while a peak would pass the ceiling, so a boosted,
//!   resampled or stretched loud track gets quieter instead of distorted.
//!
//! A chain with every effect off passes audio through bit for bit.

use audio_stretch::{AudioInput, AudioOutput, Stretch};
use mosh_core::room::Effects;
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, SAMPLE_RATE};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, FixedAsync, Resampler};

use crate::codec::FRAME_LEN;
use crate::resample::SINC;

/// Where the bass shelf turns, in Hz.
const SHELF_HZ: f32 = 150.0;
/// A resampler plays one speed for its whole life: its filter is cut for that ratio.
const RATIO_SPAN: f64 = 1.0;
/// How far a resampler plays behind the last input frame it read: half its sinc filter.
const RESAMPLE_LAG: i64 = SINC.sinc_len as i64 / 2;
/// Input frames kept behind where the track is read, for a new path to start from where the room
/// is: more than a stretcher at 200 % plays behind what it read (8640 frames), plus what a
/// resampler is primed with.
const KEEP: usize = 16_384;
/// Played input is let go of this many frames at a time.
const FORGET: usize = 4096;
/// The frames a stretcher has made and not yet played: its output latency, 2880 samples.
const HELD: usize = 3;
/// No sample leaves a chain with any effect on louder than this. A resampler's filter and a
/// stretcher's phases both raise a loud track's peaks, by up to 4 dB.
pub(crate) const CEILING: f32 = 0.9;
const HOLD_BASS_HZ: u32 = 40;
/// How long a reverb may ring on after the track ends, in frames, and how quiet it must get to
/// end sooner (-60 dBFS).
const TAIL_FRAMES: u32 = 100;
const TAIL_FLOOR: f32 = 0.001;
/// A tail still loud at the cap fades out over its last frames instead of stopping.
const TAIL_FADE: u32 = 10;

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

/// A stereo-linked peak limiter: instant attack, a hold, then a 100 ms release. While a peak would
/// pass the ceiling it scales both channels by the same gain, so the waveform keeps its shape.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limiter {
    ceiling: f32,
    env: f32,
    hold: u32,
    hold_frames: u32,
    release: f32,
}

impl Limiter {
    pub(crate) fn new(rate: u32, ceiling: f32) -> Self {
        Self {
            ceiling,
            env: 0.0,
            hold: 0,
            hold_frames: rate / HOLD_BASS_HZ,
            release: (-1.0 / (0.1 * rate as f32)).exp(),
        }
    }

    pub(crate) fn reset(&mut self) {
        (self.env, self.hold) = (0.0, 0);
    }

    pub(crate) fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs());
        if peak >= self.env {
            (self.env, self.hold) = (peak, self.hold_frames);
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.env = (self.env * self.release).max(peak);
        }
        // The envelope is never below this sample's peak, so the gain brings it to the ceiling at
        // most. The clamp only catches the last bit of rounding.
        let c = self.ceiling;
        if self.env <= c {
            (l, r)
        } else {
            let g = c / self.env;
            ((l * g).clamp(-c, c), (r * g).clamp(-c, c))
        }
    }
}

/// What plays the track's samples out: as they are, resampled for a speed, or time-stretched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Speed 100 and the track's own pitch.
    Direct,
    /// A speed with the pitch moving along, as on a record.
    Resample(u16),
    /// A speed and a pitch apart.
    Stretch,
}

impl Way {
    fn of(fx: Effects) -> Self {
        match fx.pitch {
            None | Some(0) if fx.speed == 100 => Self::Direct,
            None => Self::Resample(fx.speed),
            Some(_) => Self::Stretch,
        }
    }
}

/// The decoded track around where it plays: frames from `base` on, interleaved. Positions are
/// frames from the start of the track, and the track is silent before its start and after its end.
struct Input {
    buf: Vec<f32>,
    base: i64,
    ended: bool,
}

impl Input {
    /// The frame after the last one read.
    fn end(&self) -> i64 {
        self.base + (self.buf.len() / CHANNELS) as i64
    }

    /// Reads until frame `upto` is in, or the track ends.
    fn fill(&mut self, upto: i64, read: &mut dyn FnMut(&mut Vec<f32>) -> usize) {
        while !self.ended && self.end() < upto {
            if read(&mut self.buf) == 0 {
                self.ended = true;
            }
        }
    }

    /// Sets `out` to the `n` frames from `from`.
    fn copy(&self, from: i64, n: usize, out: &mut Vec<f32>) {
        out.clear();
        out.resize(n * CHANNELS, 0.0);
        let lo = from.max(self.base);
        let hi = (from + n as i64).min(self.end());
        if lo < hi {
            let (src, dst) = ((lo - self.base) as usize, (lo - from) as usize);
            let len = (hi - lo) as usize;
            out[dst * CHANNELS..(dst + len) * CHANNELS]
                .copy_from_slice(&self.buf[src * CHANNELS..(src + len) * CHANNELS]);
        }
    }

    /// Lets go of the frames before `frame`, [`FORGET`] or more at a time.
    fn forget(&mut self, frame: i64) {
        let n = (frame - self.base).max(0) as usize;
        if n >= FORGET {
            let n = n.min(self.buf.len() / CHANNELS);
            self.buf.drain(..n * CHANNELS);
            self.base += n as i64;
        }
    }
}

/// Interleaved frames as the stretcher reads and writes them.
struct Frames<'a>(&'a [f32]);
struct FramesMut<'a>(&'a mut [f32]);

impl AudioInput<f32> for Frames<'_> {
    fn channels(&self) -> usize {
        CHANNELS
    }
    fn sample(&self, channel: usize, index: usize) -> f32 {
        self.0[index * CHANNELS + channel]
    }
}

impl AudioOutput<f32> for FramesMut<'_> {
    fn channels(&self) -> usize {
        CHANNELS
    }
    fn sample(&self, channel: usize, index: usize) -> f32 {
        self.0[index * CHANNELS + channel]
    }
    fn set_sample(&mut self, channel: usize, index: usize, value: f32) {
        self.0[index * CHANNELS + channel] = value;
    }
}

enum Kind {
    Direct,
    Resampled(Box<Async<f32>>),
    Stretched {
        stretch: Box<Stretch>,
        pitch: i8,
        /// Hundredths of an input frame owed to the next frame, at speeds 960 frames do not
        /// divide evenly.
        carry: u32,
        /// The input frames each of the last [`HELD`] frames took, oldest first: what the
        /// stretcher has read past what it plays, at the speeds it read them.
        held: [usize; HELD],
    },
}

/// One way through, with its own place in the track.
struct Path {
    way: Way,
    kind: Kind,
    speed: u16,
    /// The next input frame it reads.
    cursor: i64,
}

impl Path {
    /// A path for `fx` whose first frame plays the track from frame `at`. A resampler or a
    /// stretcher is primed with the input around `at`, so the path continues the track where
    /// the one before it is, instead of fading in from silence or a moment off.
    fn new(
        fx: Effects,
        at: i64,
        input: &mut Input,
        read: &mut dyn FnMut(&mut Vec<f32>) -> usize,
        scratch: &mut Vec<f32>,
    ) -> Self {
        let way = Way::of(fx);
        let (kind, cursor) = match way {
            Way::Direct => (Kind::Direct, at),
            Way::Resample(speed) => {
                let mut r = Async::<f32>::new_sinc(
                    ratio(speed),
                    RATIO_SPAN,
                    &SINC,
                    FRAME_SAMPLES,
                    CHANNELS,
                    FixedAsync::Output,
                )
                .expect("the shared sinc settings build for any speed in range");
                // A resampler plays the frame half its filter back from the last one it read.
                let to = at + RESAMPLE_LAG;
                let need = r.input_frames_next();
                input.fill(to, read);
                input.copy(to - need as i64, need, scratch);
                render_resampled(&mut r, scratch, &mut vec![0.0; FRAME_LEN]);
                (Kind::Resampled(Box::new(r)), to)
            }
            Way::Stretch => {
                let mut stretch = Box::new(Stretch::with_seed(1));
                stretch.preset_default(CHANNELS, SAMPLE_RATE as f32, false);
                let pitch = fx.pitch.unwrap_or(0);
                stretch.set_transpose_semitones(f32::from(pitch), 0.0);
                // The stretcher plays its input latency behind what it has read, so it reads up
                // to `to` to play from `at`. Its seek takes a whole analysis block of the track
                // before `to`, so it starts on the track as it goes. `output_seek` would start it
                // as if the track began at `at`, silent before, and a pitch shift would step as it
                // settles, up to 60 ms in.
                let to = at + stretch.input_latency() as i64;
                let len = stretch.seek_length();
                input.fill(to, read);
                input.copy(to - len as i64, len, scratch);
                stretch.seek(&Frames(scratch), len, f64::from(rate(fx.speed)));
                debug_assert_eq!(stretch.output_latency(), HELD * FRAME_SAMPLES);
                let kind = Kind::Stretched {
                    stretch,
                    pitch,
                    carry: 0,
                    held: [0; HELD],
                };
                (kind, to)
            }
        };
        let mut path = Self {
            way,
            kind,
            speed: fx.speed,
            cursor,
        };
        if way == Way::Stretch {
            // A stretcher's first frames after a seek rise from silence over its output
            // latency. They play here unheard, and the path goes on from `at`.
            let mut unheard = vec![0.0; FRAME_LEN];
            for _ in 0..HELD {
                path.render(input, read, scratch, &mut unheard);
            }
        }
        path
    }

    /// Whether it plays `fx` as they are now. A stretcher follows a new speed and pitch in place.
    fn plays(&self, fx: Effects) -> bool {
        self.way == Way::of(fx)
    }

    /// Takes a new speed and pitch in place: only a stretcher can. The frames it holds keep the
    /// speed they were read at.
    fn follow(&mut self, fx: Effects) {
        if let Kind::Stretched { stretch, pitch, .. } = &mut self.kind {
            self.speed = fx.speed;
            let p = fx.pitch.unwrap_or(0);
            if *pitch != p {
                stretch.set_transpose_semitones(f32::from(p), 0.0);
                *pitch = p;
            }
        }
    }

    /// The input frames the next output frame takes.
    fn need(&self) -> usize {
        match &self.kind {
            Kind::Direct => FRAME_SAMPLES,
            Kind::Resampled(r) => r.input_frames_next(),
            Kind::Stretched { carry, .. } => {
                ((carry + FRAME_SAMPLES as u32 * u32::from(self.speed)) / 100) as usize
            }
        }
    }

    /// Where in the track the next output frame starts: how far the path plays behind what it
    /// has read.
    fn position(&self) -> i64 {
        let behind = match &self.kind {
            Kind::Direct => 0,
            Kind::Resampled(_) => RESAMPLE_LAG,
            Kind::Stretched { stretch, held, .. } => {
                (stretch.input_latency() + held.iter().sum::<usize>()) as i64
            }
        };
        self.cursor - behind
    }

    /// The next output frame.
    fn render(
        &mut self,
        input: &mut Input,
        read: &mut dyn FnMut(&mut Vec<f32>) -> usize,
        scratch: &mut Vec<f32>,
        out: &mut [f32],
    ) {
        let n = self.need();
        input.fill(self.cursor + n as i64, read);
        input.copy(self.cursor, n, scratch);
        match &mut self.kind {
            Kind::Direct => out.copy_from_slice(scratch),
            Kind::Resampled(r) => render_resampled(r, scratch, out),
            Kind::Stretched {
                stretch,
                carry,
                held,
                ..
            } => {
                *carry = (*carry + FRAME_SAMPLES as u32 * u32::from(self.speed)) % 100;
                stretch.process(&Frames(scratch), n, &mut FramesMut(out), FRAME_SAMPLES);
                held.rotate_left(1);
                held[HELD - 1] = n;
            }
        }
        self.cursor += n as i64;
    }
}

/// One output frame from `input`, which holds exactly the frames the resampler needs.
fn render_resampled(r: &mut Async<f32>, input: &[f32], out: &mut [f32]) {
    let input = InterleavedSlice::new(input, CHANNELS, input.len() / CHANNELS)
        .expect("input holds whole frames");
    let mut output =
        InterleavedSlice::new_mut(out, CHANNELS, FRAME_SAMPLES).expect("output holds one frame");
    r.process_into_buffer(&input, &mut output, None)
        .expect("buffers sized by the resampler");
}

/// What [`Chain::shape`] played before a change of bass, reverb or the limiter: the settings, and
/// the bass shelves and the limiter with their state. The side of the fade the room heard runs on
/// them, so it goes on from where it was.
#[derive(Clone, Copy)]
struct Shaped {
    fx: Effects,
    bass: [Biquad; 2],
    limiter: Limiter,
}

/// The effects chain of one play. Build it when the play starts and change it with [`Chain::set`]
/// while it plays.
pub struct Chain {
    fx: Effects,
    /// The way the room hears the track. None before the first frame.
    path: Option<Path>,
    /// The way the room heard before the last change, faded out over the next frame.
    fading: Option<Path>,
    /// The bass, reverb and limiter the room heard before the last change, faded out over the
    /// next frame.
    shaped: Option<Shaped>,
    bass: [Biquad; 2],
    reverb: Option<Reverb>,
    limiter: Limiter,
    input: Input,
    /// One render's input.
    scratch: Vec<f32>,
    /// The fading path's frame.
    old: Vec<f32>,
    /// Frames the reverb may still ring after the end.
    tail: u32,
}

impl Chain {
    pub fn new(fx: Effects) -> Self {
        let mut chain = Self {
            fx: Effects::NONE,
            path: None,
            fading: None,
            shaped: None,
            bass: [Biquad::default(); 2],
            reverb: None,
            limiter: Limiter::new(SAMPLE_RATE, CEILING),
            input: Input {
                buf: Vec::with_capacity((KEEP + FORGET + 4 * FRAME_SAMPLES) * CHANNELS),
                base: 0,
                ended: false,
            },
            scratch: Vec::with_capacity(4 * FRAME_LEN),
            old: vec![0.0; FRAME_LEN],
            tail: TAIL_FRAMES,
        };
        chain.set(fx);
        chain
    }

    pub fn effects(&self) -> Effects {
        self.fx
    }

    /// Where in the track the next frame starts, in frames of the input read since the chain was
    /// built.
    pub fn position(&self) -> u64 {
        self.path.as_ref().map_or(0, |p| p.position().max(0) as u64)
    }

    /// Takes new settings at the next frame, and crossfades them in over that frame: a change of
    /// way (direct, a resampler for a speed, or a stretcher), of bass, of reverb, or of whether
    /// the limiter runs.
    pub fn set(&mut self, fx: Effects) {
        // A second change before the next frame keeps the first record: that is what the room
        // heard. Before the first frame it heard nothing, so there is nothing to fade from.
        let shaping = |fx: Effects| (fx.bass_db, fx.reverb, limits(fx));
        if self.shaped.is_none() && self.path.is_some() && shaping(fx) != shaping(self.fx) {
            self.shaped = Some(Shaped {
                fx: self.fx,
                bass: self.bass,
                limiter: self.limiter,
            });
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
        if fx.reverb > 0 && self.reverb.is_none() {
            self.reverb = Some(Reverb::new());
        }
        self.fx = fx;
    }

    /// Fills `out` with the next 20 ms, reading the decoder through `read` as the speed needs.
    /// Returns false once the input has ended and nothing of it, or of a reverb's tail, is left.
    /// The last frame of the track is padded with silence.
    pub fn frame(&mut self, read: &mut dyn FnMut(&mut Vec<f32>) -> usize, out: &mut [f32]) -> bool {
        assert_eq!(out.len(), FRAME_LEN, "one 20 ms frame");
        let fx = self.fx;
        match &mut self.path {
            Some(p) if p.plays(fx) => p.follow(fx),
            _ => {
                // The new way starts where the room is in the track, and the old one fades out.
                let at = self.path.as_ref().map_or(0, Path::position);
                let next = Path::new(fx, at, &mut self.input, read, &mut self.scratch);
                self.fading = self.path.replace(next);
            }
        }
        let path = self.path.as_mut().expect("a path was set above");
        self.input.fill(path.cursor + path.need() as i64, read);
        if self.input.ended && path.position() >= self.input.end() {
            self.fading = None;
            return self.ring_out(out);
        }
        path.render(&mut self.input, read, &mut self.scratch, out);
        // Both paths play the same moment of the track, and the new one fades in across the frame.
        let way_changed = self.fading.is_some();
        if let Some(mut heard) = self.fading.take() {
            heard.render(&mut self.input, read, &mut self.scratch, &mut self.old);
            // With bass, reverb and the limiter as they were, both ways go through them mixed.
            // Otherwise `shape` takes each way through its own settings.
            if self.shaped.is_none() {
                let (frames, _) = out.as_chunks_mut::<CHANNELS>();
                let (old, _) = self.old.as_chunks::<CHANNELS>();
                for (i, (o, h)) in frames.iter_mut().zip(old).enumerate() {
                    let t = (i + 1) as f32 / FRAME_SAMPLES as f32;
                    for (x, y) in o.iter_mut().zip(h) {
                        *x = *x * t + y * (1.0 - t);
                    }
                }
            }
        }
        self.input.forget(path.cursor - KEEP as i64);
        self.shape(out, way_changed);
        true
    }

    /// A frame of the reverb's tail after the track has ended, while it is still audible.
    fn ring_out(&mut self, out: &mut [f32]) -> bool {
        if self.reverb.is_none() || self.tail == 0 {
            return false;
        }
        self.tail -= 1;
        out.fill(0.0);
        self.shape(out, false);
        if self.tail < TAIL_FADE {
            // From 1 down to 0 across the last frames, sample by sample.
            let (frames, _) = out.as_chunks_mut::<CHANNELS>();
            let span = (TAIL_FADE * FRAME_SAMPLES as u32) as f32;
            let left = (self.tail * FRAME_SAMPLES as u32) as f32;
            for (i, f) in frames.iter_mut().enumerate() {
                let g = (left + (FRAME_SAMPLES - 1 - i) as f32) / span;
                f.iter_mut().for_each(|s| *s *= g);
            }
        }
        out.iter().any(|s| s.abs() >= TAIL_FLOOR)
    }

    /// Bass, reverb and the limiter, in place. Untouched with every effect off. After a change of
    /// them the frame fades between two sides, each shaped on its own: the way the room heard
    /// (`self.old` if `way_changed`, else `out`) through the settings, shelves and limiter it
    /// heard, and `out` through the new ones. One reverb takes the blend of the two.
    fn shape(&mut self, out: &mut [f32], way_changed: bool) {
        let mut shaped = self.shaped.take();
        let was = shaped.map_or(self.fx, |s| s.fx);
        if !limits(was) && !limits(self.fx) {
            // The limiter forgets old peaks while nothing it shapes is on.
            self.limiter.reset();
            return;
        }
        let shelf = |b: &mut [Biquad; 2], fx: Effects, (l, r): (f32, f32)| {
            if fx.bass_db > 0 {
                (b[0].run(l), b[1].run(r))
            } else {
                (l, r)
            }
        };
        // The dry and the wet signal at one side's mix, limited if that side limits.
        let side = |fx: Effects, (l, r): (f32, f32), (wl, wr): (f32, f32), lim: &mut Limiter| {
            let (l, r) = if fx.reverb > 0 {
                let mix = f32::from(fx.reverb) / 100.0;
                let dry = 1.0 - 0.4 * mix;
                (l * dry + wl * mix, r * dry + wr * mix)
            } else {
                (l, r)
            };
            if limits(fx) { lim.run(l, r) } else { (l, r) }
        };
        let (frames, _) = out.as_chunks_mut::<CHANNELS>();
        let (old, _) = self.old.as_chunks::<CHANNELS>();
        for (i, f) in frames.iter_mut().enumerate() {
            let input = (f[0], f[1]);
            let now = shelf(&mut self.bass, self.fx, input);
            // The same ramp as a change of way.
            let (t, then) = match &mut shaped {
                Some(s) => {
                    let heard = if way_changed {
                        (old[i][0], old[i][1])
                    } else {
                        input
                    };
                    let t = (i + 1) as f32 / FRAME_SAMPLES as f32;
                    (t, shelf(&mut s.bass, was, heard))
                }
                None => (1.0, now),
            };
            let wet = match &mut self.reverb {
                Some(rev) if was.reverb > 0 || self.fx.reverb > 0 => {
                    // A reverb just turned on takes the track in from silence, so its combs'
                    // first echoes rise from nothing instead of starting with a step.
                    let fed = if was.reverb > 0 { then } else { (0.0, 0.0) };
                    let (l, r) = blend(fed, now, t);
                    rev.run(l, r)
                }
                _ => (0.0, 0.0),
            };
            let mut played = side(self.fx, now, wet, &mut self.limiter);
            if let Some(s) = &mut shaped {
                played = blend(side(was, then, wet, &mut s.limiter), played, t);
            }
            (f[0], f[1]) = played;
        }
        // Once the fade is done, what is off lets its state go, so turning it on again starts
        // clean: the limiter its peaks, and a reverb its tail.
        if !limits(self.fx) {
            self.limiter.reset();
        }
        if self.fx.reverb == 0 {
            self.reverb = None;
        }
    }
}

/// From `from` at `t` = 0 to exactly `to` at 1, in both channels.
fn blend((fl, fr): (f32, f32), (tl, tr): (f32, f32), t: f32) -> (f32, f32) {
    (fl * (1.0 - t) + tl * t, fr * (1.0 - t) + tr * t)
}

/// Whether `fx` can raise a peak, so the limiter runs: any effect but the track as it is.
fn limits(fx: Effects) -> bool {
    fx.bass_db > 0 || fx.reverb > 0 || Way::of(fx) != Way::Direct
}

/// The resample ratio, output over input rate, that plays `speed` percent as fast.
fn ratio(speed: u16) -> f64 {
    100.0 / f64::from(speed)
}

/// How many input frames `speed` plays in one output frame's time, as the stretcher takes it.
fn rate(speed: u16) -> f32 {
    f32::from(speed) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = SAMPLE_RATE as f64;

    fn fx(speed: u16, bass_db: u8, reverb: u8) -> Effects {
        Effects {
            speed,
            pitch: None,
            bass_db,
            reverb,
        }
    }

    /// Speed and pitch apart.
    fn apart(speed: u16, pitch: i8) -> Effects {
        Effects {
            speed,
            pitch: Some(pitch),
            ..Effects::NONE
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
        assert!(out.iter().all(|s| s.abs() <= CEILING));
        assert!(out.iter().any(|s| s.abs() > CEILING - 0.01), "still loud");
    }

    /// The level of `hz` in `x`, by correlation over whole cycles.
    fn level(x: &[f32], hz: f64) -> f64 {
        let n = ((x.len() as f64 * hz / RATE).floor() * RATE / hz) as usize;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in x[..n].iter().enumerate() {
            let w = std::f64::consts::TAU * hz * i as f64 / RATE;
            re += f64::from(*s) * w.cos();
            im += f64::from(*s) * w.sin();
        }
        2.0 * (re * re + im * im).sqrt() / n as f64
    }

    #[test]
    fn the_limiter_turns_a_loud_boost_down_without_bending_the_wave() {
        // Mastered music peaks near full scale, so +9 dB of bass would clip it.
        let input = tone(60.0, 2.0, 0.9);
        let out = left(&run(&mut Chain::new(fx(100, 9, 0)), &input));
        let steady = &out[RATE as usize..2 * RATE as usize];
        let (fundamental, third) = (level(steady, 60.0), level(steady, 180.0));
        let distortion = 20.0 * (third / fundamental).log10();
        assert!(distortion < -40.0, "third harmonic at {distortion:.1} dB");
        let peak = steady.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING && peak > CEILING - 0.02, "peak {peak}");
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
        frame(&mut chain, &silence); // the tail fades out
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
    fn the_limiter_leaves_quiet_audio_alone_and_never_passes_the_ceiling() {
        let mut l = Limiter::new(SAMPLE_RATE, CEILING);
        assert_eq!(l.run(0.5, -0.8), (0.5, -0.8));
        for x in [3.0f32, -7.0, 0.95, 100.0, -0.2] {
            let (a, b) = l.run(x, x / 2.0);
            assert!(a.abs() <= CEILING && b.abs() <= CEILING, "{x}: {a}, {b}");
            assert!((b - a / 2.0).abs() < 1e-6, "both channels by one gain");
        }
    }

    /// An endless stereo signal `f(t)` for a chain to read, in decoder-sized pieces.
    fn source(f: impl Fn(f64) -> f32) -> impl FnMut(&mut Vec<f32>) -> usize {
        let mut n = 0u64;
        move |buf| {
            for _ in 0..1152 {
                let s = f(n as f64 / RATE);
                buf.extend([s, s]);
                n += 1;
            }
            2304
        }
    }

    /// The left channel of the next `frames` frames.
    fn grab(
        chain: &mut Chain,
        read: &mut dyn FnMut(&mut Vec<f32>) -> usize,
        frames: usize,
    ) -> Vec<f32> {
        let mut frame = vec![0.0; FRAME_LEN];
        let mut out = Vec::new();
        for _ in 0..frames {
            assert!(chain.frame(read, &mut frame));
            out.extend(frame.iter().step_by(2));
        }
        out
    }

    fn sine(hz: f64, amp: f32) -> impl Fn(f64) -> f32 {
        move |t| (std::f64::consts::TAU * hz * t).sin() as f32 * amp
    }

    #[test]
    fn each_speed_keeps_its_own_anti_alias_filter() {
        // Back to 100 % after 200 %: 15 kHz plays at its level again, not under 200 %'s filter.
        let mut chain = Chain::new(fx(200, 0, 0));
        let mut read = source(sine(15_000.0, 0.5));
        let gone = level(
            &grab(&mut chain, &mut read, 25)[4800..],
            30_000.0 - 15_000.0,
        );
        assert!(
            gone < 0.005,
            "15 kHz at 200 % is 30 kHz, above Nyquist: {gone}"
        );
        chain.set(Effects::NONE);
        let back = grab(&mut chain, &mut read, 25);
        let db = 20.0 * (level(&back[960..], 15_000.0) / 0.5).log10();
        assert!(db.abs() < 0.5, "15 kHz at 100 % after 200 %: {db:.1} dB");

        // 200 % after 85 %: 16 kHz would play at 32 kHz, so it must go, not fold back to 16 kHz.
        let mut chain = Chain::new(fx(85, 0, 0));
        let mut read = source(sine(16_000.0, 0.5));
        grab(&mut chain, &mut read, 25);
        chain.set(fx(200, 0, 0));
        let fast = grab(&mut chain, &mut read, 25);
        let alias = 20.0 * (level(&fast[960..], 16_000.0) / 0.5).log10();
        assert!(alias < -50.0, "16 kHz alias at {alias:.1} dB");
    }

    #[test]
    fn a_speed_change_continues_the_track_without_a_gap_or_a_click() {
        // A steady level stays steady through every change: the new resampler starts primed with
        // what just played, not from silence.
        let mut chain = Chain::new(Effects::NONE);
        let mut read = source(|_| 0.5);
        let mut out = grab(&mut chain, &mut read, 10);
        for speed in [125, 200, 50, 100, 85] {
            chain.set(fx(speed, 0, 0));
            out.extend(grab(&mut chain, &mut read, 10));
        }
        let worst = out.iter().map(|s| (s - 0.5).abs()).fold(0.0f32, f32::max);
        assert!(worst < 0.005, "the level moved {worst} at a change");

        // A tone turns into the new speed's tone without a jump: no step between samples is
        // larger than the faster tone's own steepest step.
        let mut chain = Chain::new(Effects::NONE);
        let mut read = source(sine(440.0, 0.5));
        let mut out = grab(&mut chain, &mut read, 10);
        for speed in [125, 200, 50, 100] {
            chain.set(fx(speed, 0, 0));
            out.extend(grab(&mut chain, &mut read, 10));
        }
        let steepest = 0.5 * std::f32::consts::TAU * 880.0 / RATE as f32;
        let step = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(step < steepest * 1.1, "a step of {step} against {steepest}");
    }

    #[test]
    fn a_reverb_rings_on_past_the_end_of_the_track() {
        let input = tone(440.0, 0.5, 0.5);
        let dry = run(&mut Chain::new(Effects::NONE), &input).len();
        assert_eq!(dry, 25 * FRAME_LEN, "no reverb, no tail");
        let wet = run(&mut Chain::new(fx(100, 0, 40)), &input);
        let tail = (wet.len() - dry) / FRAME_LEN;
        assert!(
            (10..=TAIL_FRAMES as usize).contains(&tail),
            "{tail} frames of tail"
        );
        let last = &wet[wet.len() - FRAME_LEN..];
        assert!(last.iter().all(|s| s.abs() < 0.05), "it fades out");
    }

    /// How far `hz` is from `want`, in cents: a hundredth of a semitone.
    fn cents(hz: f64, want: f64) -> f64 {
        1200.0 * (hz / want).log2()
    }

    /// The tone's frequency and how long it sounds: from the first to the last 10 ms window over
    /// half its level.
    fn measure(out: &[f32], amp: f32) -> (f64, f64) {
        let w = 480;
        let loud: Vec<bool> = out
            .chunks(w)
            .map(|c| rms(c) > f64::from(amp) / 2.0 / 2f64.sqrt())
            .collect();
        let first = loud.iter().position(|&l| l).expect("a tone");
        let last = loud.iter().rposition(|&l| l).expect("a tone");
        let (a, b) = (first * w, (last + 1) * w);
        let margin = (b - a) / 10;
        let hz = frequency(&out[a + margin..b - margin]);
        (hz, (b - a) as f64 / RATE)
    }

    #[test]
    fn pitch_apart_from_speed_moves_the_tone_and_keeps_its_length() {
        let input = tone(440.0, 2.0, 0.5);
        for (pitch, want) in [(12, 880.0), (-12, 220.0), (7, 659.26)] {
            let out = left(&run(&mut Chain::new(apart(100, pitch)), &input));
            let (hz, secs) = measure(&out, 0.5);
            assert!(cents(hz, want).abs() < 10.0, "{pitch:+} st: {hz} Hz");
            assert!((secs - 2.0).abs() <= 0.03, "{pitch:+} st: {secs} s");
        }
    }

    #[test]
    fn speed_apart_from_pitch_keeps_the_tone_and_changes_its_length() {
        let input = tone(440.0, 2.0, 0.5);
        for (speed, secs_want) in [(125, 1.6), (80, 2.5)] {
            let out = left(&run(&mut Chain::new(apart(speed, 0)), &input));
            let (hz, secs) = measure(&out, 0.5);
            assert!((hz - 440.0).abs() < 1.0, "{speed} %: {hz} Hz");
            assert!((secs - secs_want).abs() <= 0.03, "{speed} %: {secs} s");
        }
        // Both at once: up a fifth and 25 % faster.
        let out = left(&run(&mut Chain::new(apart(125, 7)), &input));
        let (hz, secs) = measure(&out, 0.5);
        assert!(cents(hz, 659.26).abs() < 10.0, "{hz} Hz");
        assert!((secs - 1.6).abs() <= 0.03, "{secs} s");
    }

    #[test]
    fn a_change_of_way_picks_the_track_up_where_it_was() {
        // A slow ramp: each sample says where in the track it is, so a jump shows as a step.
        const SCALE: f32 = 262_144.0;
        let mut read = source(|t| (t * RATE) as f32 / SCALE);
        let mut chain = Chain::new(Effects::NONE);
        let mut out = grab(&mut chain, &mut read, 10);
        for speed in [125, 100, 85, 200, 100, 50] {
            let before = out[out.len() - 1] * SCALE;
            let old = f64::from(chain.effects().speed) / 100.0;
            chain.set(fx(speed, 0, 0));
            out.extend(grab(&mut chain, &mut read, 3));
            // The last sample of the crossfade is all the new path. A resampler's filter moves its
            // frames by up to one, and a jump would be its 64-frame lag.
            let at = out[out.len() - 2 * FRAME_SAMPLES - 1] * SCALE;
            let want = f64::from(before) + old + 959.0 * f64::from(speed) / 100.0;
            assert!(
                (f64::from(at) - want).abs() < 4.0,
                "to {speed} %: frame {at}, not {want}"
            );
        }
    }

    #[test]
    fn a_stretch_starts_and_stops_where_the_track_is() {
        // 440 Hz, and from 1.5 s on 660 Hz. The change lands at 1.5 s through a stretch from 0.5 s
        // to 1.0 s, so neither way in nor way out moved the track.
        let split = 1.5;
        let mut read = source(move |t| {
            let hz = if t < split { 440.0 } else { 660.0 };
            (std::f64::consts::TAU * hz * t).sin() as f32 * 0.5
        });
        let mut chain = Chain::new(Effects::NONE);
        let mut out = grab(&mut chain, &mut read, 25);
        chain.set(apart(100, 12));
        out.extend(grab(&mut chain, &mut read, 25));
        let stretched = &out[out.len() - 15 * FRAME_SAMPLES..];
        assert!((frequency(stretched) - 880.0).abs() < 2.0, "an octave up");
        chain.set(Effects::NONE);
        out.extend(grab(&mut chain, &mut read, 50));
        // Where the tone crosses 550 Hz after the stretch, in 5 ms windows.
        let w = 240;
        let change = (60..out.len() / w - 4)
            .map(|i| (i, frequency(&out[i * w - 4 * w..i * w + 4 * w])))
            .find(|&(i, hz)| i * w > (1.1 * RATE) as usize && hz > 550.0)
            .map(|(i, _)| i as f64 * w as f64 / RATE)
            .expect("the change");
        assert!((change - split).abs() < 0.01, "the change at {change} s");
        // No gap: the level never dips under half while the ways change.
        let worst = out[..out.len() - w]
            .chunks(w)
            .map(rms)
            .fold(f64::MAX, f64::min);
        assert!(worst > 0.5 / 2f64.sqrt() / 2.0, "a dip to {worst}");
    }

    #[test]
    fn a_stretch_follows_a_new_pitch_in_place() {
        let mut read = source(sine(440.0, 0.5));
        let mut chain = Chain::new(apart(100, 12));
        grab(&mut chain, &mut read, 25);
        chain.set(apart(110, 7));
        grab(&mut chain, &mut read, 10);
        let after = grab(&mut chain, &mut read, 25);
        let hz = frequency(&after);
        assert!(cents(hz, 659.26).abs() < 10.0, "{hz} Hz");
    }

    /// 440 Hz, and from 1 s on 660 Hz: a track whose place shows in what plays.
    fn marked() -> impl FnMut(&mut Vec<f32>) -> usize {
        source(|t| {
            let hz = if t < 1.0 { 440.0 } else { 660.0 };
            (std::f64::consts::TAU * hz * t).sin() as f32 * 0.5
        })
    }

    /// When, in seconds, `out` crosses `mid` Hz after its first `after` samples and the frame of
    /// crossfade that follows them, in 5 ms windows.
    fn crossing(out: &[f32], after: usize, mid: f64) -> f64 {
        let w = 240;
        ((after + FRAME_SAMPLES) / w + 4..out.len() / w - 4)
            .map(|i| (i, frequency(&out[i * w - 4 * w..i * w + 4 * w])))
            .find(|&(_, hz)| hz > mid)
            .map(|(i, _)| i as f64 * w as f64 / RATE)
            .expect("the change")
    }

    #[test]
    fn a_stretch_that_just_changed_speed_hands_over_where_the_track_is() {
        // A stretcher still plays what it made at the old speed for a few frames after a change,
        // so a way change right then must start the new way from there, not from where the new
        // speed would have put it.
        for (first, then, next) in [
            (50, apart(200, 0), Effects::NONE),
            (200, apart(50, 0), Effects::NONE),
            (50, apart(200, 0), fx(125, 0, 0)),
            (125, apart(80, 0), fx(100, 0, 0)),
        ] {
            let mut read = marked();
            let mut chain = Chain::new(apart(first, 0));
            let mut out = grab(&mut chain, &mut read, 20);
            chain.set(then);
            out.extend(grab(&mut chain, &mut read, 1));
            chain.set(next);
            let after = out.len();
            out.extend(grab(&mut chain, &mut read, 80));
            // A stretcher plays what it read three frames before, so the room has heard 21 frames
            // at the first speed, and the one at the new speed is still inside the stretcher.
            let played = 21 * FRAME_SAMPLES * usize::from(first) / 100;
            let rate = f64::from(next.speed) / 100.0;
            let want = (after as f64 + (RATE - played as f64) / rate) / RATE;
            let change = crossing(&out, after, 550.0 * rate);
            assert!(
                (change - want).abs() < 0.01,
                "{first} % then {then:?} then {next:?}: the change at {change} s, not {want} s"
            );
        }
    }

    #[test]
    fn a_stretch_starts_where_a_resampler_or_the_track_was() {
        for (first, next) in [
            (fx(200, 0, 0), apart(50, 0)),
            (fx(50, 0, 0), apart(200, 0)),
            (Effects::NONE, apart(125, 0)),
        ] {
            let mut read = marked();
            let mut chain = Chain::new(first);
            let mut out = grab(&mut chain, &mut read, 20);
            chain.set(next);
            let after = out.len();
            out.extend(grab(&mut chain, &mut read, 80));
            let played = 20 * FRAME_SAMPLES * usize::from(first.speed) / 100;
            let want =
                (after as f64 + (RATE - played as f64) * 100.0 / f64::from(next.speed)) / RATE;
            // The stretcher keeps the pitch, so the tone crosses 550 Hz.
            let change = crossing(&out, after, 550.0);
            assert!(
                (change - want).abs() < 0.01,
                "{first:?} then {next:?}: the change at {change} s, not {want} s"
            );
        }
    }

    #[test]
    fn a_stretch_follows_a_new_speed_in_place() {
        // 2 s of 440 Hz a fifth up, set to 200 % after 20 frames. The room hears three more frames
        // at 100 %, which the stretcher made before the change: 0.46 s of the track in 23 frames,
        // then the other 1.54 s at 200 % in 39, so 62 frames.
        let mut chain = Chain::new(apart(100, 7));
        let input = tone(440.0, 2.0, 0.5);
        let mut pieces = input.chunks(2 * 1152);
        let mut read = |buf: &mut Vec<f32>| match pieces.next() {
            Some(p) => {
                buf.extend_from_slice(p);
                p.len()
            }
            None => 0,
        };
        let (mut frames, mut frame) = (0, vec![0.0; FRAME_LEN]);
        while chain.frame(&mut read, &mut frame) {
            frames += 1;
            if frames == 20 {
                chain.set(apart(200, 7));
            }
        }
        let secs = frames as f64 * FRAME_SAMPLES as f64 / RATE;
        assert!((secs - 1.24).abs() < 0.03, "{secs} s");
    }

    /// 2 s of a loud chord with a click every 100 ms, mastered to peak at 0.98.
    fn loud() -> Vec<f32> {
        let chord = |t: f64| {
            let s: f64 = [220.0, 277.18, 329.63, 440.0]
                .iter()
                .map(|hz| (std::f64::consts::TAU * hz * t).sin())
                .sum();
            let click = if (t * 10.0).fract() < 0.001 { 1.0 } else { 0.0 };
            (s / 4.0 * 0.7 + click * 0.28) as f32
        };
        let mut input: Vec<f32> = (0..(2.0 * RATE) as usize)
            .flat_map(|i| {
                let s = chord(i as f64 / RATE);
                [s, s]
            })
            .collect();
        let loudest = input.iter().fold(0f32, |m, s| m.max(s.abs()));
        input.iter_mut().for_each(|s| *s *= 0.98 / loudest);
        input
    }

    #[test]
    fn speed_and_pitch_never_pass_the_ceiling() {
        // A resampler's filter and a stretcher's phases both add peak level, and the limiter takes
        // it back under the ceiling.
        let input = loud();
        for fx in [
            fx(125, 0, 0),
            fx(85, 0, 0),
            apart(125, 0),
            apart(85, 0),
            apart(100, 3),
            apart(100, -3),
        ] {
            let out = run(&mut Chain::new(fx), &input);
            let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!(peak <= CEILING, "{fx:?}: peak {peak}");
        }
    }

    #[test]
    fn a_way_fading_out_is_never_louder_than_the_track() {
        // A stretcher only a frame or two old can ring past the ceiling. Back to the track as it
        // is, it is limited on its own as it fades out, so the fade never passes the track's own
        // level, and the frames after it are the track untouched.
        for (from, frames) in [(apart(50, 7), 2), (apart(100, -12), 1), (fx(195, 0, 0), 1)] {
            let mut read = source(sine(440.0, 0.9));
            let mut chain = Chain::new(Effects::NONE);
            let mut frame = vec![0.0; FRAME_LEN];
            for n in 0..150 {
                let step = n % (frames + 3);
                if step == 0 {
                    chain.set(from);
                } else if step == frames {
                    chain.set(Effects::NONE);
                }
                assert!(chain.frame(&mut read, &mut frame));
                if step == frames {
                    let p = frame.iter().fold(0f32, |m, s| m.max(s.abs()));
                    assert!(p <= 0.9 + 1e-4, "{from:?} for {frames}, frame {n}: {p}");
                }
            }
        }
    }

    /// White noise at `amp`, the same in every run.
    fn noise(amp: f32) -> impl Fn(f64) -> f32 {
        move |t| {
            // SplitMix64 of the sample's index.
            let mut z = ((t * RATE).round() as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            ((z >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * amp
        }
    }

    #[test]
    fn a_way_fading_in_is_never_louder_than_the_track() {
        // Noise up to the ceiling: the track as it is never passes it, so no frame may. A
        // resampler or a stretcher rings past it from its first frame, the one it fades in over,
        // and is limited there too. The first change comes before the play's first frame.
        for on in [apart(100, 3), apart(85, -3), fx(125, 0, 0)] {
            let mut read = source(noise(CEILING));
            let mut chain = Chain::new(Effects::NONE);
            let mut frame = vec![0.0; FRAME_LEN];
            let mut over = Vec::new();
            for n in 0..200 {
                match n % 4 {
                    0 => chain.set(on),
                    2 => chain.set(Effects::NONE),
                    _ => {}
                }
                assert!(chain.frame(&mut read, &mut frame));
                let p = frame.iter().fold(0f32, |m, s| m.max(s.abs()));
                if p > CEILING {
                    over.push((n, p));
                }
            }
            assert!(over.is_empty(), "{on:?}: frames past the ceiling {over:?}");
        }
    }

    #[test]
    fn an_effect_turned_on_just_after_a_loud_boost_plays_at_its_own_level() {
        // Bass 12 holds a 60 Hz tone at 0.5 about 7 dB down. Nightcore, which leaves the tone
        // under the ceiling, comes on the frame after the boost fades out, and plays at its level
        // at once.
        let mut read = source(sine(60.0, 0.5));
        let mut chain = Chain::new(fx(100, 12, 0));
        grab(&mut chain, &mut read, 50);
        chain.set(Effects::NONE);
        grab(&mut chain, &mut read, 1);
        chain.set(fx(125, 0, 0));
        let on = grab(&mut chain, &mut read, 10);
        let steady = rms(&grab(&mut chain, &mut read, 30));
        let lowest = on.chunks(FRAME_SAMPLES).map(rms).fold(f64::MAX, f64::min);
        let dip = 20.0 * (lowest / steady).log10();
        assert!(dip > -2.0, "a frame {dip:.2} dB under the steady level");
    }

    #[test]
    fn a_tail_still_ringing_at_its_cap_fades_out_instead_of_stopping() {
        let wet = run(&mut Chain::new(fx(100, 0, 100)), &tone(440.0, 1.0, 0.9));
        let tail = wet.len() / FRAME_LEN - 50;
        assert!(
            tail + 1 >= TAIL_FRAMES as usize,
            "rings to its cap: {tail} frames"
        );
        let peak = |f: &[f32]| f.iter().fold(0f32, |m, s| m.max(s.abs()));
        let fade = (TAIL_FADE as usize + 1) * FRAME_LEN;
        let before = peak(&wet[wet.len() - fade..wet.len() - fade + FRAME_LEN]);
        let end = peak(&wet[wet.len() - 8 * CHANNELS..]);
        assert!(before > 0.01, "still ringing before the fade: {before}");
        assert!(end < before / 100.0, "ends at {end}, from {before}");
    }
}

#[cfg(test)]
mod mid_track_changes {
    use super::*;

    const RATE: f64 = SAMPLE_RATE as f64;

    fn fx(speed: u16, pitch: Option<i8>, bass_db: u8, reverb: u8) -> Effects {
        Effects {
            speed,
            pitch,
            bass_db,
            reverb,
        }
    }

    fn source(f: impl Fn(f64) -> f32) -> impl FnMut(&mut Vec<f32>) -> usize {
        let mut n = 0u64;
        move |buf| {
            for _ in 0..1152 {
                let s = f(n as f64 / RATE);
                buf.extend([s, s]);
                n += 1;
            }
            2304
        }
    }

    /// The left channel of a tone at `amp` through a chain over `frames` frames, changed from
    /// `start` to `change` at frame 50, when the tone is at `phase`.
    fn played(
        start: Effects,
        change: Effects,
        hz: f64,
        amp: f32,
        phase: f64,
        frames: usize,
    ) -> Vec<f32> {
        let mut chain = Chain::new(start);
        let mut read =
            source(move |t| ((std::f64::consts::TAU * hz * t) + phase).sin() as f32 * amp);
        let mut frame = vec![0.0; FRAME_LEN];
        let mut left = Vec::new();
        for n in 0..frames {
            if n == 50 {
                chain.set(change);
            }
            assert!(chain.frame(&mut read, &mut frame));
            left.extend(frame.iter().step_by(2).copied());
        }
        left
    }

    /// The largest step between two samples.
    fn step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    }

    /// The largest step between two samples of the left channel of a tone, over the 20 frames
    /// before a change made at frame 50, over the change, and over 20 frames well after it. The
    /// tone is at `phase` when the change comes.
    fn steps(start: Effects, change: Effects, hz: f64, amp: f32, phase: f64) -> (f32, f32, f32) {
        let left = played(start, change, hz, amp, phase, 100);
        let at = 50 * FRAME_SAMPLES;
        (
            step(&left[at - 20 * FRAME_SAMPLES..at - 1]),
            step(&left[at - 1..at + 2 * FRAME_SAMPLES]),
            step(&left[60 * FRAME_SAMPLES..80 * FRAME_SAMPLES]),
        )
    }

    #[test]
    fn a_bass_or_reverb_change_mid_track_is_not_a_click() {
        let cases = [
            (fx(100, None, 9, 0), Effects::NONE, "Bass boost preset off"),
            (fx(100, None, 12, 0), Effects::NONE, "bass +12 off"),
            (
                fx(85, None, 0, 40),
                fx(85, None, 0, 0),
                "reverb 40 off at 85 %",
            ),
            (fx(100, None, 0, 100), Effects::NONE, "reverb 100 off"),
            (
                fx(100, None, 0, 40),
                fx(100, None, 0, 100),
                "reverb 40 to 100",
            ),
            (
                fx(85, None, 0, 40),
                Effects::NONE,
                "Slowed + reverb preset to None",
            ),
            (Effects::NONE, fx(100, None, 9, 0), "Bass boost preset on"),
            (Effects::NONE, fx(100, None, 12, 0), "bass +12 on"),
            (Effects::NONE, fx(100, None, 0, 40), "reverb 40 on"),
            (Effects::NONE, fx(100, None, 0, 100), "reverb 100 on"),
            (
                Effects::NONE,
                fx(85, None, 0, 40),
                "Slowed + reverb preset on",
            ),
            (fx(100, None, 9, 0), fx(100, None, 12, 0), "bass 9 to 12"),
            (fx(100, None, 12, 0), fx(100, None, 9, 0), "bass 12 to 9"),
            (
                fx(100, None, 0, 100),
                fx(100, None, 0, 40),
                "reverb 100 to 40",
            ),
        ];
        no_clicks(&cases, 0.3, 0.0);
    }

    #[test]
    fn a_change_on_a_loud_track_is_not_a_click() {
        // A tone at 0.98, changed at its peak, where the limiter holds it down.
        let cases = [
            (
                fx(125, None, 0, 0),
                Effects::NONE,
                "Nightcore preset to None",
            ),
            (
                fx(85, None, 0, 40),
                Effects::NONE,
                "Slowed + reverb preset to None",
            ),
            (fx(100, Some(3), 0, 0), Effects::NONE, "pitch +3 to None"),
            (
                fx(85, Some(-3), 0, 0),
                Effects::NONE,
                "85 % at pitch -3 to None",
            ),
            (
                fx(125, None, 9, 40),
                Effects::NONE,
                "125 %, bass 9, reverb 40 to None",
            ),
            (Effects::NONE, fx(125, None, 0, 0), "Nightcore preset on"),
            (Effects::NONE, fx(85, Some(-3), 0, 0), "85 % at pitch -3 on"),
            (Effects::NONE, fx(100, None, 9, 0), "Bass boost preset on"),
        ];
        no_clicks(&cases, 0.98, std::f64::consts::FRAC_PI_2);
    }

    /// Plays each change on a 60 Hz tone at `amp`, at `phase` when it comes, and fails on a
    /// click: a step at the change past 1.5 times the steady steps around it.
    fn no_clicks(cases: &[(Effects, Effects, &str)], amp: f32, phase: f64) {
        let mut clicks = Vec::new();
        for &(start, change, what) in cases {
            let (before, at_change, after) = steps(start, change, 60.0, amp, phase);
            println!(
                "{what}: steady step {before:.4} before, {at_change:.4} at the change, \
                 {after:.4} after"
            );
            clicks.push((what, before, at_change, after));
        }
        for (what, before, at_change, after) in clicks {
            // Some settings step further on their own once the fade is done: a fuller reverb mix,
            // or the dry tone a reverb no longer partly cancels. The change is held to the larger
            // of the two steady steps it fades between.
            let steady = before.max(after);
            assert!(
                at_change < steady * 1.5,
                "{what}: a step of {at_change:.4} at the change against {steady:.4} around it"
            );
        }
    }

    /// A change made at the peak of a 60 Hz tone at `amp`, 1 s in: the steady step before it,
    /// the largest step from the change to 100 ms after it and how many ms after the change it
    /// comes, and the steady step of the new settings once they settle, 1.6 to 2 s after it.
    fn start_step(start: Effects, change: Effects, amp: f32) -> (f32, f32, f64, f32) {
        let left = played(start, change, 60.0, amp, std::f64::consts::FRAC_PI_2, 150);
        let at = 50 * FRAME_SAMPLES;
        // Step `i` lands on sample `at + i`, `i` samples after the change.
        let (i, largest) = left[at - 1..at + 5 * FRAME_SAMPLES]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .enumerate()
            .fold((0, 0.0f32), |m, (i, s)| if s > m.1 { (i, s) } else { m });
        (
            step(&left[at - 20 * FRAME_SAMPLES..at - 1]),
            largest,
            i as f64 * 1000.0 / RATE,
            step(&left[130 * FRAME_SAMPLES..]),
        )
    }

    /// Plays each change at the peak of a 60 Hz tone at 0.3 and at 0.98, and fails on a step in
    /// the 100 ms after it past 1.5 times the steady steps around it: the tone's before the
    /// change, and the new settings' once they settle.
    fn no_start_steps(cases: &[(Effects, Effects, &str)]) {
        let mut starts = Vec::new();
        for amp in [0.3, 0.98] {
            for &(start, change, what) in cases {
                let (before, largest, ms, settled) = start_step(start, change, amp);
                println!(
                    "{what} at {amp}: steady step {before:.4} before and {settled:.4} settled, \
                     largest {largest:.4} at {ms:.1} ms after the change"
                );
                starts.push((what, amp, before.max(settled), largest, ms));
            }
        }
        for (what, amp, steady, largest, ms) in starts {
            assert!(
                largest < steady * 1.5,
                "{what} at {amp}: a step of {largest:.4} {ms:.1} ms after the change against \
                 {steady:.4} around it"
            );
        }
    }

    #[test]
    fn a_reverb_turned_on_starts_its_echoes_from_silence() {
        // Each comb's first echo is what the reverb took in first, 25 to 37 ms later, and the
        // allpasses spread it over another 35 ms. Taken in at the tone's peak, it is a step.
        no_start_steps(&[
            (Effects::NONE, fx(100, None, 0, 100), "None to reverb 100"),
            (Effects::NONE, fx(100, None, 0, 40), "None to reverb 40"),
            (
                Effects::NONE,
                fx(85, None, 0, 40),
                "None to Slowed + reverb",
            ),
        ]);
    }

    #[test]
    fn a_pitch_shift_starts_without_a_step() {
        // Started as if the track began at the change, a pitch shift steps as it settles, up to
        // 60 ms later: at +12 by about ten times the tone's own step.
        no_start_steps(&[
            (Effects::NONE, fx(100, Some(3), 0, 0), "None to pitch +3"),
            (
                fx(125, None, 0, 0),
                fx(100, Some(3), 0, 0),
                "Nightcore to pitch +3",
            ),
            (Effects::NONE, fx(100, Some(12), 0, 0), "None to pitch +12"),
            (
                Effects::NONE,
                fx(50, Some(3), 0, 0),
                "None to 50 % at pitch +3",
            ),
        ]);
    }
}
