//! Per-stream receive pipeline: jitter buffer, decode, drift-corrected resample, mix.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mosh_core::ids::{SourceId, StreamKey};
use mosh_core::latency::MAX_TARGET_MS;
use mosh_core::playout::{DriftController, JitterBuffer, JitterStats, Next, REORDER_WINDOW};
use mosh_core::wire::{
    CHANNELS, FRAME_SAMPLES, MAX_OPUS_PAYLOAD, MAX_STAGE, MAX_SUBSCRIPTIONS, SAMPLE_RATE,
};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Adjustable, Async, FixedAsync, Resampler};
use thiserror::Error;

use crate::codec::{FRAME_LEN, OpusDecoder, join_packets};
use crate::effects::Limiter;
use crate::levels::{Analyzer, Levels};
use crate::loudness::METER_MAKEUP_DB;
use crate::resample::{RATE_RANGE, SINC};

/// Steady buffer: 200 ms at 48 kHz.
pub const TARGET_FRAMES: usize = SAMPLE_RATE as usize / 5;
/// The least and the most a stream's buffer target can be: 100 ms and 1200 ms. The jitter buffer
/// needs more than its reorder window, and holds 64 packets.
pub const MIN_TARGET_FRAMES: usize = SAMPLE_RATE as usize / 10;
pub const MAX_TARGET_FRAMES: usize = MAX_TARGET_MS as usize * SAMPLE_RATE as usize / 1_000;

/// `frames` in whole 20 ms packets, rounded up.
fn whole_packets(frames: usize) -> u32 {
    frames.div_ceil(FRAME_SAMPLES) as u32
}
/// A gain change takes this long to arrive, so a slider dragged by hand does not click.
pub const GAIN_RAMP_MS: u32 = 20;
const MIX_CEILING: f32 = 1.0;
/// The sound before a skip fades into the sound after it over 5 ms, and a stream rises from silence in as long. Longer
/// starts to let in an attack that the skip cuts short, shorter clicks on a steady tone.
const SPLICE_FRAMES: usize = SAMPLE_RATE as usize / 200;
/// A silent stream whose last packets never came rises over 40 ms instead: without them the decoder can play its first
/// two frames at several times their level.
const GAP_RISE_FRAMES: usize = 2 * FRAME_SAMPLES;
// The rise is applied to the queue when a stream starts, so it must fit in the least a start holds. A start counts
// pending sequences toward the target, and at most `REORDER_WINDOW` are pending once `pop` has nothing ready.
const _: () =
    assert!(GAP_RISE_FRAMES + REORDER_WINDOW as usize * FRAME_SAMPLES <= MIN_TARGET_FRAMES);

/// The share of the new sound in frame `i` of a fade over `frames`.
fn fade_in(i: usize, frames: usize) -> f32 {
    let turn = (i as f32 + 0.5) / frames as f32;
    0.5 - 0.5 * (std::f32::consts::PI * turn).cos()
}

#[derive(Debug, Clone, Copy)]
struct GainRamp {
    now: f32,
    to: f32,
    step_per_frame: f32,
    frames_left: u32,
    ramp_frames: u32,
}

impl GainRamp {
    fn new(device_rate: u32) -> Self {
        Self {
            now: 1.0,
            to: 1.0,
            step_per_frame: 0.0,
            frames_left: 0,
            ramp_frames: device_rate * GAIN_RAMP_MS / 1000,
        }
    }

    fn set(&mut self, gain: f32) {
        self.to = gain;
        self.step_per_frame = (gain - self.now) / self.ramp_frames as f32;
        self.frames_left = self.ramp_frames;
    }

    fn jump(&mut self, gain: f32) {
        (self.now, self.to, self.step_per_frame, self.frames_left) = (gain, gain, 0.0, 0);
    }

    fn next(&mut self) -> f32 {
        let g = self.now;
        if self.frames_left > 0 {
            self.frames_left -= 1;
            self.now = if self.frames_left == 0 {
                self.to
            } else {
                self.now + self.step_per_frame
            };
        }
        g
    }
}

#[derive(Debug, Error)]
pub enum ReceiveError {
    #[error("unsupported device rate {0} Hz")]
    BadRate(u32),
    #[error("resampler: {0}")]
    Resampler(#[from] rubato::ResamplerConstructionError),
    #[error("opus: {0}")]
    Codec(#[from] crate::codec::CodecError),
}

/// What a UI can show about one stream.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StreamStats {
    pub jitter: JitterStats,
    /// Smoothed buffer fill minus the stream's target. Positive means too full.
    pub error_ms: f64,
    /// The buffer target the stream plays at.
    pub target_ms: f64,
    /// Times the PCM queue ran dry after playback started.
    pub underruns: u64,
    /// The 10 ms blocks the stream put into the mix. It stands still while the stream is silent
    /// or the output takes nothing more.
    pub blocks: u64,
}

pub struct StreamPlayer {
    jitter: JitterBuffer,
    decoder: OpusDecoder,
    /// The packets the decoder has heard of a stream it joined, until it is in step with the encoder. None of them sounds.
    joining: Option<usize>,
    /// Interleaved 48 kHz stereo, oldest first.
    queue: VecDeque<f32>,
    /// What would have played next where the packets being skipped begin. It fades into the next frame that plays.
    tail: Option<[f32; SPLICE_FRAMES * CHANNELS]>,
    /// The frames over which a silent stream next rises to its level.
    rise: usize,
    drift: DriftController,
    resampler: Async<f32>,
    /// The fill the drift controller steers to, in frames.
    target: usize,
    /// The delay, in packets, that the decoder fills to and the jitter buffer trims to. It is the
    /// target rounded up, except while the fill comes down to a lowered target: see `set_target`.
    cap: u32,
    /// `device_rate / 48000`, before the drift ratio.
    base_ratio: f64,
    block_frames: usize,
    gain: GainRamp,
    playing: bool,
    underruns: u64,
    blocks: u64,
    pcm: [f32; FRAME_LEN],
    resample_in: Vec<f32>,
    resample_out: Vec<f32>,
}

impl StreamPlayer {
    /// Renders blocks of 10 ms at `device_rate`.
    pub fn new(device_rate: u32) -> Result<Self, ReceiveError> {
        if !RATE_RANGE.contains(&device_rate) {
            return Err(ReceiveError::BadRate(device_rate));
        }
        let block_frames = device_rate as usize / 100;
        let base_ratio = f64::from(device_rate) / f64::from(SAMPLE_RATE);
        let resampler = Async::<f32>::new_sinc(
            base_ratio,
            1.1,
            &SINC,
            block_frames,
            CHANNELS,
            FixedAsync::Output,
        )?;
        Ok(Self {
            jitter: JitterBuffer::new(whole_packets(TARGET_FRAMES)),
            decoder: OpusDecoder::new()?,
            joining: Some(0),
            queue: VecDeque::with_capacity((TARGET_FRAMES + 2 * FRAME_SAMPLES) * CHANNELS),
            tail: None,
            rise: SPLICE_FRAMES,
            drift: DriftController::new(TARGET_FRAMES, SAMPLE_RATE),
            target: TARGET_FRAMES,
            cap: whole_packets(TARGET_FRAMES),
            base_ratio,
            block_frames,
            gain: GainRamp::new(device_rate),
            playing: false,
            underruns: 0,
            blocks: 0,
            pcm: [0.0; FRAME_LEN],
            resample_in: vec![0.0; resampler.input_frames_max() * CHANNELS],
            resample_out: vec![0.0; resampler.output_frames_max() * CHANNELS],
            resampler,
        })
    }

    pub fn push_packet(&mut self, seq: u32, payload: Vec<u8>) {
        self.jitter.push(seq, payload);
    }

    /// Moves to `gain` over [`GAIN_RAMP_MS`] while the stream sounds. A stream that is silent,
    /// because it has not started or it ran dry, takes `gain` at once, so it never starts above it.
    pub fn set_gain(&mut self, gain: f32) {
        if self.playing {
            self.gain.set(gain);
        } else {
            self.gain.jump(gain);
        }
    }

    /// Moves the buffer target to `frames`, within [`MIN_TARGET_FRAMES`] and [`MAX_TARGET_FRAMES`].
    /// A stream that sounds gets there without a jump: the drift controller plays it up to 0.5%
    /// slow or fast, 5 ms a second. The cap follows a raised target at once, since a fill on its
    /// way up would otherwise be trimmed as a backlog, and a lowered one only as the fill comes
    /// down, since the audio still queued would otherwise be skipped. A silent stream starts at
    /// the new target.
    pub fn set_target(&mut self, frames: usize) {
        let target = frames.clamp(MIN_TARGET_FRAMES, MAX_TARGET_FRAMES);
        if target == self.target {
            return;
        }
        self.target = target;
        self.drift.retarget(target);
        let cap = whole_packets(target);
        if cap > self.cap || !self.playing {
            self.set_cap(cap);
        }
    }

    pub fn target(&self) -> usize {
        self.target
    }

    fn set_cap(&mut self, cap: u32) {
        self.cap = cap;
        self.jitter.set_max_delay(cap);
    }

    /// Lets a cap above the target down as far as the smoothed fill has come.
    fn settle_cap(&mut self) {
        let floor = whole_packets(self.target);
        if self.cap > floor {
            let fill = whole_packets(self.drift.smoothed().ceil() as usize);
            self.set_cap(self.cap.min(fill).max(floor));
        }
    }

    pub fn stats(&self) -> StreamStats {
        StreamStats {
            jitter: self.jitter.stats(),
            error_ms: self.drift.error_ms(),
            target_ms: self.target as f64 * 1_000.0 / f64::from(SAMPLE_RATE),
            underruns: self.underruns,
            blocks: self.blocks,
        }
    }

    /// Decodes until the queue holds the cap plus one frame, or the jitter buffer has nothing ready. The decoder also
    /// hears the packets a skip leaves out, at most [`SETTLE`](mosh_core::playout::SETTLE) and one of them, because
    /// each packet says only how the sound moved on from the one before. For the same reason the first
    /// [`join_packets`] of a stream stay out of the queue: most listeners join one that is already under way.
    fn decode_ahead(&mut self) {
        while self.queue.len() / CHANNELS < (self.cap as usize + 1) * FRAME_SAMPLES {
            let queued = (self.queue.len() / CHANNELS / FRAME_SAMPLES) as u32;
            let next = self.jitter.pop(queued);
            let decoded = match &next {
                Next::NotYet => break,
                Next::Packet(p) | Next::Skipped(Some(p)) => self.decoder.decode(p, &mut self.pcm),
                Next::Lost | Next::Skipped(None) => match self.jitter.next_payload() {
                    Some(next) => self.decoder.decode_fec(next, &mut self.pcm),
                    None => self.decoder.conceal(&mut self.pcm),
                },
                Next::Resync => {
                    let concealed = self.decoder.conceal(&mut self.pcm);
                    self.decoder.reset().and(concealed)
                }
            };
            let unheard = self.joining.is_some();
            // What the decoder made up for a lost packet brings it no closer.
            if let Some(heard) = &mut self.joining
                && let Next::Packet(p) | Next::Skipped(Some(p)) = &next
                && decoded.is_ok()
            {
                *heard += 1;
                if *heard >= join_packets(p) {
                    self.joining = None;
                }
            }
            if decoded.is_err() {
                // A corrupt packet still owns its 20 ms slot. Keep the timeline with concealment, else silence.
                if self.decoder.conceal(&mut self.pcm).is_err() {
                    self.pcm.fill(0.0);
                }
            }
            if matches!(next, Next::Skipped(_) | Next::Resync) {
                let begin = self.pcm.first_chunk().expect("a frame is 20 ms");
                self.tail.get_or_insert(*begin);
                if !self.playing && !matches!(next, Next::Skipped(Some(_))) {
                    self.rise = GAP_RISE_FRAMES;
                }
                // While the stream sounds, only a new encoder jumps this far, and a reset decoder is in step with it.
                if !self.playing && next == Next::Resync {
                    self.joining = Some(0);
                }
                continue;
            }
            if unheard {
                continue;
            }
            if let Some(tail) = self.tail.take()
                && (self.playing || self.start_keeps_queue())
            {
                for (i, (new, old)) in self.pcm.iter_mut().zip(tail).enumerate() {
                    *new = old + (*new - old) * fade_in(i / CHANNELS, SPLICE_FRAMES);
                }
            }
            self.queue.extend(self.pcm);
        }
    }

    /// Whether a silent stream that has just popped a packet will start with some of the queue before it. The start
    /// drops all of it once that packet and the pending ones fill the target alone.
    fn start_keeps_queue(&self) -> bool {
        let from_here = (self.jitter.pending() as usize + 1) * FRAME_SAMPLES;
        !self.queue.is_empty() && from_here < self.target
    }

    /// Adds one 10 ms block (`2 * block_frames` interleaved samples) into `out`, and returns that
    /// block before the gain, or `None` when it added nothing.
    /// Adds nothing until the queue first reaches the target, and again after an underrun. Then starts at the target.
    pub fn render(&mut self, out: &mut [f32]) -> Option<&[f32]> {
        assert_eq!(out.len(), self.block_frames * CHANNELS, "wrong block size");
        self.settle_cap();
        self.decode_ahead();
        let mut queued = self.queue.len() / CHANNELS;
        if !self.playing {
            if queued < self.target {
                return None;
            }
            // Packets that came late and together leave more than the target buffered, and drift correction removes
            // only 5 ms of it per second. Drop the oldest audio instead, which no one has heard.
            let pending = self.jitter.pending() as usize * FRAME_SAMPLES;
            let excess = (queued + pending - self.target).min(queued);
            self.queue.drain(..excess * CHANNELS);
            self.decode_ahead();
            queued = self.queue.len() / CHANNELS;
            // Count pending sequences here too: one still in flight holds no audio yet, and waiting for the queue
            // alone would trim again from each newer packet and never start.
            if queued + self.jitter.pending() as usize * FRAME_SAMPLES < self.target {
                return None;
            }
            self.set_cap(whole_packets(self.target));
            self.playing = true;
            // The oldest sample left can fall anywhere in a wave, so rise to it instead of stepping there.
            let rise = std::mem::replace(&mut self.rise, SPLICE_FRAMES);
            for (i, s) in self.queue.iter_mut().take(rise * CHANNELS).enumerate() {
                *s *= fade_in(i / CHANNELS, rise);
            }
            self.drift = DriftController::new(self.target, SAMPLE_RATE);
            self.resampler.reset();
        }
        let ratio = self.base_ratio * self.drift.update(queued);
        self.resampler
            .set_resample_ratio(ratio, true)
            .expect("drift ratio is within 0.5% of nominal, inside the 10% bound");
        let need = self.resampler.input_frames_next();
        if queued < need {
            self.playing = false;
            self.underruns += 1;
            return None;
        }
        for (dst, src) in self
            .resample_in
            .iter_mut()
            .zip(self.queue.drain(..need * CHANNELS))
        {
            *dst = src;
        }
        let input = InterleavedSlice::new(&self.resample_in, CHANNELS, need)
            .expect("input buffer holds input_frames_max frames");
        let mut output =
            InterleavedSlice::new_mut(&mut self.resample_out, CHANNELS, self.block_frames)
                .expect("output buffer holds one block");
        let (_, written) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)
            .expect("buffers sized by the resampler");
        let block = &self.resample_out[..written * CHANNELS];
        for (o, s) in out
            .as_chunks_mut::<CHANNELS>()
            .0
            .iter_mut()
            .zip(block.as_chunks::<CHANNELS>().0)
        {
            let g = self.gain.next();
            for (o, s) in o.iter_mut().zip(s) {
                *o += s * g;
            }
        }
        self.blocks += 1;
        Some(block)
    }
}

/// The streams to measure, one per seat on stage, first seat first. `None` is a seat with nothing to measure.
pub type Measured = [Option<StreamKey>; MAX_STAGE];

/// The levels of each seat on stage, in the order of [`Measured`].
pub type SeatLevels = [Levels; MAX_STAGE];

struct Gauge {
    stream: Option<StreamKey>,
    analyzer: Analyzer,
    counted: u8,
}

/// The gain a gauge reads `stream` at. A queued track plays levelled, and its gauge reads it
/// [`METER_MAKEUP_DB`] over what plays, so the bars and the beats stay as strong as they were
/// before tracks were levelled. Every other stream reads as it plays.
fn gauge_gain(stream: Option<StreamKey>) -> f32 {
    match stream {
        Some(k) if k.source == SourceId::QUEUE => 10f32.powf(METER_MAKEUP_DB / 20.0),
        _ => 1.0,
    }
}

/// What a subscribed stream plays at, kept while it has no player yet.
#[derive(Clone, Copy)]
struct Wanted {
    gain: f32,
    /// Buffer target, in frames at 48 kHz.
    target: usize,
}

/// Mixes every subscribed stream into one output block, and measures the band levels of up to
/// [`MAX_STAGE`] of them, one per seat, for the stage visualizer.
pub struct Mixer {
    device_rate: u32,
    players: HashMap<StreamKey, StreamPlayer>,
    /// The streams to play and their gains. Packets for any other stream are dropped.
    subscribed: HashMap<StreamKey, Wanted>,
    /// Players of streams that left the subscription, while they fade out. At most
    /// `MAX_SUBSCRIPTIONS`.
    leaving: Vec<StreamPlayer>,
    gauges: [Gauge; MAX_STAGE],
    levels: Arc<SeatLevels>,
    rendered: Arc<AtomicU64>,
    limiter: Limiter,
}

impl Mixer {
    pub fn new(device_rate: u32) -> Result<Self, ReceiveError> {
        if !RATE_RANGE.contains(&device_rate) {
            return Err(ReceiveError::BadRate(device_rate));
        }
        Ok(Self {
            device_rate,
            players: HashMap::new(),
            subscribed: HashMap::new(),
            leaving: Vec::new(),
            gauges: std::array::from_fn(|_| Gauge {
                stream: None,
                analyzer: Analyzer::new(device_rate),
                counted: 0,
            }),
            levels: Arc::default(),
            rendered: Arc::default(),
            limiter: Limiter::new(device_rate, MIX_CEILING),
        })
    }

    /// Frames per `render` call: 10 ms at the device rate.
    pub fn block_frames(&self) -> usize {
        self.device_rate as usize / 100
    }

    /// Creates a subscribed stream's player on its first packet. Drops packets for other streams and oversized payloads.
    pub fn push_packet(&mut self, stream: StreamKey, seq: u32, payload: Vec<u8>) {
        let Some(&Wanted { gain, target }) = self.subscribed.get(&stream) else {
            return;
        };
        if payload.len() > MAX_OPUS_PAYLOAD {
            return;
        }
        let player = self.players.entry(stream).or_insert_with(|| {
            let mut p = StreamPlayer::new(self.device_rate).expect("rate validated by Mixer::new");
            p.set_gain(gain);
            p.set_target(target);
            p
        });
        player.push_packet(seq, payload);
    }

    /// Sets a subscribed stream's gain: it moves there over [`GAIN_RAMP_MS`] while the stream
    /// sounds, and applies at once while it does not (its first packet has yet to come, its
    /// buffer is still filling, or it ran dry). Ignored for other streams.
    pub fn set_gain(&mut self, stream: StreamKey, gain: f32) {
        if let Some(w) = self.subscribed.get_mut(&stream) {
            w.gain = gain;
            if let Some(p) = self.players.get_mut(&stream) {
                p.set_gain(gain);
            }
        }
    }

    /// Sets a subscribed stream's buffer target, in frames at 48 kHz: see
    /// [`StreamPlayer::set_target`]. Ignored for other streams.
    pub fn set_target(&mut self, stream: StreamKey, frames: usize) {
        if let Some(w) = self.subscribed.get_mut(&stream) {
            w.target = frames;
            if let Some(p) = self.players.get_mut(&stream) {
                p.set_target(frames);
            }
        }
    }

    /// Plays only `streams`, the first `MAX_SUBSCRIPTIONS` of them. A stream left out takes no more packets and
    /// fades out over [`GAIN_RAMP_MS`], then its player is freed. One that is silent, or that leaves while
    /// `MAX_SUBSCRIPTIONS` players fade already, is freed at once. A stream that comes back starts a fresh player.
    /// A newly subscribed stream is at gain 1 until [`Mixer::set_gain`] and at the 200 ms target until
    /// [`Mixer::set_target`].
    pub fn subscribe(&mut self, streams: &[StreamKey]) {
        let keep = &streams[..streams.len().min(MAX_SUBSCRIPTIONS)];
        self.subscribed.retain(|k, _| keep.contains(k));
        for &k in keep {
            self.subscribed.entry(k).or_insert(Wanted {
                gain: 1.0,
                target: TARGET_FRAMES,
            });
        }
        for (_, mut p) in self.players.extract_if(|k, _| !keep.contains(k)) {
            if p.playing && self.leaving.len() < MAX_SUBSCRIPTIONS {
                p.set_gain(0.0);
                self.leaving.push(p);
            }
        }
    }

    /// The subscribed streams that have a player. A stream that fades out is not among them.
    pub fn stats(&self) -> Vec<(StreamKey, StreamStats)> {
        self.players.iter().map(|(k, p)| (*k, p.stats())).collect()
    }

    /// Measures the levels of `streams` from the next block on, `streams[i]` at seat `i`, and of
    /// silence for a seat with `None`. A stream that renders nothing, unsubscribed or starved,
    /// measures as silence, so its bands fall. A stream that was measured at another seat takes its
    /// gauge with it, so its bands and beats carry on from where they were; a new stream takes the
    /// gauge its seat had, whose bands fall to it at their own pace. A queued track's gauge reads
    /// it [`METER_MAKEUP_DB`] over what plays. Allocates nothing.
    pub fn analyze(&mut self, streams: Measured) {
        for (seat, stream) in streams.into_iter().enumerate() {
            if stream.is_some()
                && self.gauges[seat].stream != stream
                && let Some(from) = (seat + 1..MAX_STAGE).find(|&i| self.gauges[i].stream == stream)
            {
                self.gauges.swap(seat, from);
            }
            self.gauges[seat].stream = stream;
            self.gauges[seat].analyzer.hear_at(gauge_gain(stream));
        }
    }

    /// Each seat's band levels and beat count, updated every block: seat `i` shows the stream
    /// `analyze` named at index `i`. The same `SeatLevels` for the life of the mixer, so a reader
    /// on another thread keeps it.
    pub fn levels(&self) -> Arc<SeatLevels> {
        self.levels.clone()
    }

    /// The blocks rendered so far, silent ones too. It stands still when the output takes no more.
    /// The same count for the life of the mixer.
    pub fn rendered(&self) -> Arc<AtomicU64> {
        self.rendered.clone()
    }

    /// Overwrites `out` (`2 * block_frames()` interleaved samples) with the mix, then limited: a mix
    /// under full scale passes as it is, and a louder one is turned down together.
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let mut heard = [false; MAX_STAGE];
        for (key, p) in &mut self.players {
            let block = p.render(out);
            let seat = self.gauges.iter().position(|g| g.stream == Some(*key));
            if let (Some(block), Some(seat)) = (block, seat) {
                self.gauges[seat].analyzer.push(block);
                heard[seat] = true;
            }
        }
        self.leaving.retain_mut(|p| {
            p.render(out);
            p.playing && p.gain.frames_left > 0
        });
        let frames = self.device_rate as usize / 100;
        for ((gauge, heard), levels) in self.gauges.iter_mut().zip(heard).zip(self.levels.iter()) {
            if !heard {
                gauge.analyzer.silence(frames);
            }
            levels.add(&gauge.analyzer.reading(), &mut gauge.counted);
        }
        for [l, r] in out.as_chunks_mut::<CHANNELS>().0 {
            (*l, *r) = self.limiter.run(*l, *r);
        }
        self.rendered.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::JOIN_PACKETS_VOICE;
    use crate::codec::testutil::*;
    use crate::levels::BANDS;
    use crate::send::Sender;
    use mosh_core::ids::{MemberIdx, SourceId};
    use mosh_core::playout::TRIM_AFTER;
    use std::f32::consts::TAU;

    /// A mixer subscribed to `KEY`.
    fn keyed_mixer() -> Mixer {
        let mut m = Mixer::new(RATE).unwrap();
        m.subscribe(&[KEY]);
        m
    }

    const RATE: u32 = 44_100;
    const KEY: StreamKey = StreamKey {
        member: MemberIdx(1),
        source: SourceId(0),
    };

    /// Deterministic xorshift in [0, 1).
    struct Rng(u64);
    impl Rng {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// `(arrival ms, seq, payload)` for `frames` packets of a 440 Hz sine, sorted by arrival.
    fn packets(frames: usize, loss: f64, jitter_ms: f64, seed: u64) -> Vec<(f64, u32, Vec<u8>)> {
        let mut rng = Rng(seed);
        let mut sender = Sender::new(u32::MAX - 100);
        let mut out = Vec::new();
        for k in 0..frames {
            let pcm = sine_stereo(440.0, 48_000.0, 0.5, k * FRAME_SAMPLES, FRAME_SAMPLES);
            sender.push(&pcm, |seq, p| {
                if rng.unit() >= loss {
                    out.push((
                        k as f64 * 20.0 + 20.0 + rng.unit() * jitter_ms,
                        seq,
                        p.to_vec(),
                    ));
                }
            });
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Feeds `pkts` by arrival time and renders `blocks` 10 ms blocks. Returns the left channel.
    fn run(mixer: &mut Mixer, pkts: &[(f64, u32, Vec<u8>)], blocks: usize) -> Vec<f32> {
        run_from(mixer, pkts, 0, 0, blocks)
    }

    /// `run` for the packets from index `from` on, over the blocks `first..last`.
    fn run_from(
        mixer: &mut Mixer,
        pkts: &[(f64, u32, Vec<u8>)],
        from: usize,
        first: usize,
        last: usize,
    ) -> Vec<f32> {
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        let (mut next, mut left) = (from, Vec::new());
        for b in first..last {
            let now = (b + 1) as f64 * 10.0;
            while next < pkts.len() && pkts[next].0 <= now {
                mixer.push_packet(KEY, pkts[next].1, pkts[next].2.clone());
                next += 1;
            }
            mixer.render(&mut block);
            left.extend(block.iter().step_by(2));
        }
        left
    }

    fn longest_zero_run(x: &[f32]) -> usize {
        let (mut best, mut cur) = (0, 0);
        for &s in x {
            cur = if s == 0.0 { cur + 1 } else { 0 };
            best = best.max(cur);
        }
        best
    }

    #[test]
    fn lossy_reordered_stream_plays_gapless_at_440() {
        let mut mixer = keyed_mixer();
        let out = run(&mut mixer, &packets(520, 0.05, 60.0, 7), 1000);
        let first = out.iter().position(|&s| s != 0.0).expect("audio played");
        // Prebuffer is about 200 ms, after 240 ms for the decoder alone, and as much again as the packets lost there.
        assert!(
            (18_500..22_500).contains(&first),
            "started at sample {first}"
        );
        let play = &out[first..];
        let gap = longest_zero_run(play);
        assert!(gap <= RATE as usize * 40 / 1000, "gap of {gap} samples");
        let tail = &play[play.len() - 4 * RATE as usize..];
        let (freq, _) = peak(tail, f64::from(RATE), 430.0, 450.0);
        assert!((freq - 440.0).abs() <= 2.0, "freq {freq}");
        let stats = mixer.stats()[0].1;
        assert!(stats.jitter.lost > 0 && stats.underruns == 0, "{stats:?}");
    }

    #[test]
    fn silent_before_prebuffer_and_recovers_after_underrun() {
        let mut mixer = keyed_mixer();
        let pkts = packets(100, 0.0, 0.0, 1);
        // Feed 1 s of audio and let the stream starve, then deliver the rest at once.
        let out = run(&mut mixer, &pkts[..50], 300);
        assert!(out[..7_000].iter().all(|&s| s == 0.0));
        assert!(out[18_000..25_000].iter().any(|&s| s != 0.0));
        assert_eq!(mixer.stats()[0].1.underruns, 1);
        assert_eq!(*out.last().unwrap(), 0.0);
        let late: Vec<_> = pkts[50..]
            .iter()
            .map(|p| (p.0 - 3_000.0, p.1, p.2.clone()))
            .collect();
        let more = run(&mut mixer, &late, 60);
        // Only the newest 200 ms plays. The 40 older packets would have added 800 ms of delay.
        assert!(more[..4_000].iter().any(|&s| s != 0.0));
        assert_eq!(*more.last().unwrap(), 0.0);
        assert_eq!(mixer.stats()[0].1.jitter.late, 40);
    }

    /// Send-to-playout delays in ms of 100 ms 440 Hz bursts sent in silence at the frames in `bursts`,
    /// with the packets in `lost` dropped. The link holds the packets in `stalled` until the last of them is sent,
    /// then delivers its backlog one per 3 ms with each pair swapped, so it arrives over several blocks and out of
    /// order. Packets sent meanwhile wait behind it. Also returns the underrun count.
    fn burst_delays(
        bursts: &[usize],
        lost: std::ops::Range<usize>,
        stalled: std::ops::Range<usize>,
    ) -> (Vec<f64>, u64) {
        let frames = bursts.iter().max().unwrap() + 80;
        let mut sender = Sender::new(1000);
        let mut pkts = Vec::new();
        for k in 0..frames {
            let on = bursts.iter().any(|&b| (b..b + 5).contains(&k));
            let amp = if on { 0.5 } else { 0.0 };
            let pcm = sine_stereo(440.0, 48_000.0, amp, k * FRAME_SAMPLES, FRAME_SAMPLES);
            let mut arrival = k as f64 * 20.0 + 20.0;
            if k >= stalled.start {
                arrival =
                    arrival.max(stalled.end as f64 * 20.0 + ((k - stalled.start) ^ 1) as f64 * 3.0);
            }
            sender.push(&pcm, |seq, p| {
                if !lost.contains(&k) {
                    pkts.push((arrival, seq, p.to_vec()));
                }
            });
        }
        pkts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut mixer = keyed_mixer();
        // Stop before the last packet plays, so the end of the stream is not an underrun.
        let out = run(&mut mixer, &pkts, 2 * frames);
        let per_ms = f64::from(RATE) / 1000.0;
        // A burst starts at the first loud sample after 50 ms of quiet.
        let (mut onsets, mut quiet) = (Vec::new(), 0.0);
        for (i, s) in out.iter().enumerate() {
            if s.abs() > 0.05 {
                if quiet >= 50.0 {
                    onsets.push(i as f64 / per_ms);
                }
                quiet = 0.0;
            } else {
                quiet += 1.0 / per_ms;
            }
        }
        let delays = onsets.iter().zip(bursts).map(|(o, &b)| o - b as f64 * 20.0);
        (delays.collect(), mixer.stats()[0].1.underruns)
    }

    #[test]
    fn playout_delay_returns_to_baseline_after_an_outage() {
        // Each outage ends at frame END. One burst rides the first packet after it, another follows 1 s later.
        const END: usize = 120;
        let bursts = [END, END + 50];
        let (base, underruns) = burst_delays(&bursts, 0..0, 0..0);
        assert_eq!((base.len(), underruns), (2, 0), "baseline {base:?}");
        // One lost packet, then 0.5 s, 1 s, and 1.28 s: the most the 64-slot jitter buffer holds as a gap.
        for lost in [1, 25, 50, 64] {
            let (got, underruns) = burst_delays(&bursts, END - lost..END, 0..0);
            let worst = got
                .iter()
                .zip(&base)
                .map(|(g, b)| (g - b).abs())
                .fold(0.0, f64::max);
            assert!(
                got.len() == base.len() && worst <= 5.0,
                "{lost} lost packets: delays {got:?} ms, baseline {base:?} ms"
            );
            // A single loss is concealed in place. A long outage drains the queue once.
            assert_eq!(underruns, u64::from(lost > 1), "{lost} lost packets");
        }
    }

    #[test]
    fn a_stream_whose_start_stalls_plays_at_the_baseline_delay() {
        let bursts: Vec<usize> = (1..10).map(|s| s * 50).collect();
        let (base, _) = burst_delays(&bursts, 0..0, 0..0);
        // The 10th packet, which fills the queue to the target, comes 40 to 60 ms late, together with the packets
        // sent while it waited.
        for from in [5, 9] {
            let (got, underruns) = burst_delays(&bursts, 0..0, from..12);
            let worst = got
                .iter()
                .zip(&base)
                .map(|(g, b)| g - b)
                .fold(f64::MIN, f64::max);
            // Packets reach the receiver once per 10 ms block, so the start may slip by one block.
            assert!(
                got.len() == base.len() && worst <= 10.0 && underruns == 0,
                "stalled {from}..12: delays {got:.1?} ms, baseline {base:.1?} ms, underruns {underruns}"
            );
        }
    }

    #[test]
    fn a_stream_whose_every_other_packet_comes_late_still_starts() {
        // Sequences still in flight hold no audio yet, so the start must not count them as buffered. Late ones are lost to
        // a stream that is silent yet, and bring the decoder no closer to being in step.
        for extra in [70.0, 90.0] {
            let mut pkts = packets(300, 0.0, 0.0, 1);
            for p in pkts.iter_mut().filter(|p| p.1 % 2 == 0) {
                p.0 += extra;
            }
            pkts.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut mixer = keyed_mixer();
            let out = run(&mut mixer, &pkts, 600);
            let start_ms = out
                .iter()
                .position(|&s| s != 0.0)
                .map(|i| i * 1000 / RATE as usize);
            let underruns = mixer.stats()[0].1.underruns;
            assert!(
                start_ms.is_some_and(|ms| ms <= 640) && underruns == 0,
                "even packets {extra} ms late: first sound at {start_ms:?} ms, underruns {underruns}"
            );
        }
    }

    #[test]
    fn playout_delay_returns_near_baseline_after_a_stall_flush() {
        const END: usize = 120;
        let settled = END + 30 + TRIM_AFTER as usize;
        let bursts = [settled, settled + TRIM_AFTER as usize];
        let (base, _) = burst_delays(&bursts, 0..0, 0..0);
        // 0.2 s drains the queue. 0.6 s and 1 s run it dry, then refill it from their own backlog.
        for held in [10, 30, 50] {
            let (got, underruns) = burst_delays(&bursts, 0..0, END - held..END);
            let worst = got
                .iter()
                .zip(&base)
                .map(|(g, b)| g - b)
                .fold(f64::MIN, f64::max);
            assert!(
                got.len() == base.len() && worst <= 60.0,
                "{held} held packets: delays {got:?} ms, baseline {base:?} ms, underruns {underruns}"
            );
        }
    }

    #[test]
    fn a_render_catch_up_after_a_pause_skips_nothing() {
        let pkts = packets(300, 0.0, 10.0, 3);
        let mut mixer = keyed_mixer();
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        let (mut next, owed) = (0, 300..310);
        for b in 0..500 {
            let now = if owed.contains(&b) {
                3_100.0
            } else {
                (b + 1) as f64 * 10.0
            };
            while next < pkts.len() && pkts[next].0 <= now {
                mixer.push_packet(KEY, pkts[next].1, pkts[next].2.clone());
                next += 1;
            }
            mixer.render(&mut block);
        }
        let stats = mixer.stats()[0].1;
        assert_eq!((stats.jitter.late, stats.underruns), (0, 0), "{stats:?}");
    }

    #[test]
    fn gain_subscribe_and_clamp() {
        let mut mixer = keyed_mixer();
        let pkts = packets(60, 0.0, 0.0, 1);
        let peak_at = |gain: f32| {
            let mut m = keyed_mixer();
            m.set_gain(KEY, gain);
            let out = run(&mut m, &pkts, 500);
            out.iter().fold(0.0f32, |a, s| a.max(s.abs()))
        };
        let full = peak_at(1.0);
        assert!((peak_at(0.5) / full - 0.5).abs() < 0.02);
        let loud = peak_at(100.0);
        assert!(
            loud <= MIX_CEILING && loud > MIX_CEILING - 0.01,
            "a mix too loud for the ceiling is limited to it, not past it: {loud}"
        );
        run(&mut mixer, &pkts, 10);
        assert_eq!(mixer.stats().len(), 1);
        mixer.subscribe(&[]);
        assert!(mixer.stats().is_empty());
    }

    /// On-time packets of a 0.5 sine at `hz`, `frames` of them.
    fn tone(hz: f64, frames: usize) -> Vec<(f64, u32, Vec<u8>)> {
        let mut sender = Sender::new(7);
        let mut out = Vec::new();
        for k in 0..frames {
            let pcm = sine_stereo(hz, 48_000.0, 0.5, k * FRAME_SAMPLES, FRAME_SAMPLES);
            sender.push(&pcm, |seq, p| {
                out.push((k as f64 * 20.0 + 20.0, seq, p.to_vec()))
            });
        }
        out
    }

    type Packet = (f64, u32, Vec<u8>);

    fn seats(streams: &[StreamKey]) -> Measured {
        std::array::from_fn(|i| streams.get(i).copied())
    }

    fn member(n: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(n),
            ..KEY
        }
    }

    fn render_tones(
        mixer: &mut Mixer,
        tones: &[(StreamKey, &[Packet])],
        rendered: &mut usize,
        blocks: usize,
    ) {
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        for _ in 0..blocks {
            let now = (*rendered + 1) as f64 * 10.0;
            for (k, pkts) in tones {
                for p in pkts.iter().filter(|p| p.0 <= now && p.0 > now - 10.0) {
                    mixer.push_packet(*k, p.1, p.2.clone());
                }
            }
            mixer.render(&mut block);
            *rendered += 1;
        }
    }

    #[test]
    fn the_mixer_measures_only_the_analyzed_stream_and_its_bands_fall_when_it_stops() {
        use crate::levels::DECAY_MS;
        let low = KEY;
        let high = member(2);
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[low, high]);
        let levels = mixer.levels();
        let seat = || levels[0].load();
        mixer.analyze(seats(&[low]));
        let (lows, highs) = (tone(60.0, 150), tone(5_000.0, 150));
        let tones = [(low, &lows[..]), (high, &highs[..])];
        let mut rendered = 0;
        // The 200 ms prebuffer, then 400 ms of both tones.
        render_tones(&mut mixer, &tones, &mut rendered, 60);
        let l = seat().bands;
        assert!(l[0] > 0.9 && l[BANDS - 1] < 0.05, "60 Hz stream: {l:?}");
        // The other stream's bars fall at their own pace, not at once.
        mixer.analyze(seats(&[high]));
        render_tones(&mut mixer, &tones, &mut rendered, DECAY_MS as usize / 10);
        let l = seat().bands;
        assert!(l[BANDS - 1] > 0.9 && l[0] < 0.05, "5 kHz stream: {l:?}");
        // Nothing analyzed: the bands fall while both streams play on.
        mixer.analyze(seats(&[]));
        render_tones(&mut mixer, &tones, &mut rendered, DECAY_MS as usize / 10);
        assert_eq!(seat().bands, [0.0; BANDS]);
        // The analyzed stream stops: its player runs dry and the bands fall again.
        mixer.analyze(seats(&[low]));
        render_tones(&mut mixer, &tones, &mut rendered, 20);
        assert!(seat().bands[0] > 0.9, "{:?}", seat());
        // The 3 s streams play out by 3.2 s, and the bands are down 500 ms later.
        render_tones(&mut mixer, &tones, &mut rendered, 250);
        assert_eq!(seat().bands, [0.0; BANDS], "after the stream stopped");
    }

    #[test]
    fn each_seat_shows_its_own_stream_and_follows_it_to_another_seat() {
        let (low, high) = (KEY, member(2));
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[low, high]);
        let levels = mixer.levels();
        let (lows, highs) = (tone(60.0, 150), tone(5_000.0, 150));
        let tones = [(low, &lows[..]), (high, &highs[..])];
        let mut rendered = 0;
        mixer.analyze(seats(&[low, high]));
        render_tones(&mut mixer, &tones, &mut rendered, 60);
        let [first, second, third, fourth] = std::array::from_fn(|i| levels[i].load());
        assert!(
            first.bands[0] > 0.9 && first.bands[BANDS - 1] < 0.05,
            "seat 0 {first:?}"
        );
        assert!(
            second.bands[BANDS - 1] > 0.9 && second.bands[0] < 0.05,
            "seat 1 {second:?}"
        );
        assert_eq!([third.bands, fourth.bands], [[0.0; BANDS]; 2]);
        assert_ne!(first.beats, 0, "the 60 Hz tone's first beat: {first:?}");

        mixer.analyze(seats(&[high, low]));
        render_tones(&mut mixer, &tones, &mut rendered, 1);
        let (now0, now1) = (levels[0].load(), levels[1].load());
        assert!(
            now0.bands[BANDS - 1] > 0.9 && now0.bands[0] < 0.05,
            "seat 0 after the swap {now0:?}"
        );
        assert!(
            now1.bands[0] > 0.9 && now1.bands[BANDS - 1] < 0.05,
            "seat 1 after the swap {now1:?}"
        );
        assert_eq!(now0.beats, first.beats, "seat 0 jumped");
        assert_eq!(now1.beats, second.beats, "seat 1 jumped");
    }

    #[test]
    fn a_seat_whose_stream_renders_nothing_falls_to_rest_while_the_others_hold() {
        use crate::levels::DECAY_MS;
        let (low, high, silent) = (KEY, member(2), member(3));
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[low, high, silent]);
        let levels = mixer.levels();
        let (lows, highs) = (tone(60.0, 150), tone(5_000.0, 150));
        let tones = [(low, &lows[..]), (high, &highs[..])];
        let mut rendered = 0;
        mixer.analyze(seats(&[low, high]));
        render_tones(&mut mixer, &tones, &mut rendered, 60);
        assert!(levels[1].load().bands[BANDS - 1] > 0.9);
        mixer.analyze(seats(&[low, silent]));
        render_tones(&mut mixer, &tones, &mut rendered, DECAY_MS as usize / 10);
        assert_eq!(levels[1].load().bands, [0.0; BANDS]);
        assert!(levels[0].load().bands[0] > 0.9, "{:?}", levels[0].load());
    }

    /// On-time packets of `pcm`, interleaved 48 kHz stereo, cut to whole 20 ms frames.
    fn stream(pcm: &[f32]) -> Vec<Packet> {
        let mut sender = Sender::new(7);
        let mut out = Vec::new();
        for (k, frame) in pcm.as_chunks::<FRAME_LEN>().0.iter().enumerate() {
            sender.push(frame, |seq, p| {
                out.push((k as f64 * 20.0 + 20.0, seq, p.to_vec()))
            });
        }
        out
    }

    /// A beat as loud as a loud master: a kick every half second over a steady tone, 4 s at full
    /// strength and then 8 s that play 25 dB down, where the kicks stand 3 dB over the least the
    /// beat detector sees. Interleaved 48 kHz stereo, both channels alike.
    fn beat_with_a_hushed_passage() -> Vec<f32> {
        let rate = SAMPLE_RATE as f32;
        (0..12 * SAMPLE_RATE as usize)
            .flat_map(|i| {
                let t = i as f32 / rate;
                let kick = 0.8 * (-(t % 0.5) * 30.0).exp() * (TAU * 55.0 * t).sin();
                let bed = 0.27 * (TAU * 500.0 * t).sin();
                let strength = if t < 4.0 { 1.0 } else { 0.056 };
                let s = strength * (kick + bed);
                [s, s]
            })
            .collect()
    }

    #[test]
    fn a_levelled_queued_track_drives_the_bars_and_the_beats_as_it_did_unlevelled() {
        use crate::loudness::Meter;
        let track = beat_with_a_hushed_passage();
        let mut meter = Meter::new();
        meter.push(&track);
        let gain = meter.finish(true).gain();
        assert!(
            (0.45..0.52).contains(&gain),
            "turned down by about 6 dB: {gain}"
        );
        let levelled: Vec<f32> = track.iter().map(|s| s * gain).collect();

        // A stream that is no queued track reads as it plays, which is how every track read
        // before tracks were levelled.
        let (before, queued) = (
            KEY,
            StreamKey {
                source: SourceId::QUEUE,
                ..member(2)
            },
        );
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[before, queued]);
        mixer.analyze(seats(&[before, queued]));
        let levels = mixer.levels();
        let (unlevelled, levelled) = (stream(&track), stream(&levelled));
        let streams = [(before, &unlevelled[..]), (queued, &levelled[..])];
        let mut rendered = 0;
        let mut apart = 0.0f32;
        let mut at_hush = [0u8; 2];
        // The 200 ms prebuffer, then the 12 s track.
        for block in 0..1_220 {
            render_tones(&mut mixer, &streams, &mut rendered, 1);
            let (was, is) = (levels[0].load(), levels[1].load());
            if block == 440 {
                at_hush = [was.beats, is.beats];
            }
            for (a, b) in was.bands.iter().zip(is.bands) {
                apart = apart.max((a - b).abs());
            }
        }
        let hushed = |seat: usize| levels[seat].load().beats.wrapping_sub(at_hush[seat]);
        assert_eq!(
            hushed(0),
            15,
            "the kicks of the hushed passage after its first"
        );
        assert_eq!(hushed(1), hushed(0), "beats seen in the hushed passage");
        // The track lost 6.3 dB and the make-up gives 6 back. 0.1 of a bar is 4 dB.
        assert!(apart < 0.1, "the bands stand {apart} apart");
    }

    /// What measuring the stage adds to the mix thread: one stream decoded, resampled and mixed
    /// at 48 kHz, with and without its levels. Run in release:
    /// `cargo test -p mosh-audio --release --lib receive::tests::levels_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn levels_cost() {
        use std::time::Instant;
        let pkts = tone(440.0, 3_000);
        let cost = |analyze: bool| {
            let mut mixer = Mixer::new(48_000).unwrap();
            mixer.subscribe(&[KEY]);
            mixer.analyze(seats(&[KEY][..usize::from(analyze)]));
            let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
            let mut next = 0;
            let mut spent = std::time::Duration::ZERO;
            for b in 0..6_000 {
                let now = (b + 1) as f64 * 10.0;
                while next < pkts.len() && pkts[next].0 <= now {
                    mixer.push_packet(KEY, pkts[next].1, pkts[next].2.clone());
                    next += 1;
                }
                let start = Instant::now();
                mixer.render(&mut block);
                // The first 2 s warm up: the prebuffer, then a steady stream.
                if b >= 200 {
                    spent += start.elapsed();
                }
            }
            spent.as_secs_f64() / 5_800.0
        };
        let (plain, measured) = (cost(false), cost(true));
        println!(
            "mix block: {:.1} us without levels, {:.1} us with ({:+.1} us, {:+.0}%)",
            plain * 1e6,
            measured * 1e6,
            (measured - plain) * 1e6,
            (measured / plain - 1.0) * 100.0
        );
    }

    #[test]
    fn oversized_payload_is_ignored() {
        let mut mixer = keyed_mixer();
        mixer.push_packet(KEY, 0, vec![0; MAX_OPUS_PAYLOAD + 1]);
        assert!(mixer.stats().is_empty());
    }

    #[test]
    fn only_subscribed_streams_play_and_the_set_is_bounded() {
        let other = StreamKey {
            member: MemberIdx(2),
            ..KEY
        };
        let payload = packets(1, 0.0, 0.0, 1).remove(0).2;
        let heard = |m: &Mixer| m.stats().iter().map(|s| s.0).collect::<Vec<_>>();
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[KEY]);
        mixer.push_packet(KEY, 0, payload.clone());
        mixer.push_packet(other, 0, payload.clone());
        assert_eq!(heard(&mixer), [KEY]);
        // A packet still in flight after the unsubscribe does not bring the player back.
        mixer.subscribe(&[]);
        mixer.push_packet(KEY, 1, payload.clone());
        assert_eq!(heard(&mixer), []);
        // More keys than a subscription may hold, as a hostile host could send.
        let many: Vec<StreamKey> = (0..=MAX_SUBSCRIPTIONS)
            .map(|i| StreamKey {
                member: MemberIdx((i / 8) as u8),
                source: SourceId((i % 8) as u8),
            })
            .collect();
        mixer.subscribe(&many);
        for &k in &many {
            mixer.push_packet(k, 0, payload.clone());
        }
        assert_eq!(mixer.stats().len(), MAX_SUBSCRIPTIONS);
    }

    /// `KEY`'s tone, 400 ms in, and the same tone in a mixer that stays subscribed.
    fn two_mixers_mid_tone(pkts: &[Packet]) -> [(Mixer, usize); 2] {
        std::array::from_fn(|_| {
            let (mut mixer, mut rendered) = (keyed_mixer(), 0);
            render_tones(&mut mixer, &[(KEY, pkts)], &mut rendered, 60);
            (mixer, rendered)
        })
    }

    /// The next `blocks` blocks, left channel.
    fn hear((mixer, rendered): &mut (Mixer, usize), pkts: &[Packet], blocks: usize) -> Vec<f32> {
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        let mut left = Vec::new();
        for _ in 0..blocks {
            *rendered += 1;
            let now = *rendered as f64 * 10.0;
            for p in pkts.iter().filter(|p| p.0 <= now && p.0 > now - 10.0) {
                mixer.push_packet(KEY, p.1, p.2.clone());
            }
            mixer.render(&mut block);
            left.extend(block.iter().step_by(CHANNELS));
        }
        left
    }

    #[test]
    fn a_stream_that_leaves_falls_steadily_to_silence_over_the_ramp_and_is_gone() {
        let pkts = tone(440.0, 100);
        let [mut stays, mut leaves] = two_mixers_mid_tone(&pkts);
        let before = *hear(&mut leaves, &pkts, 1).last().unwrap();
        assert_eq!(before, *hear(&mut stays, &pkts, 1).last().unwrap());
        leaves.0.subscribe(&[]);
        let (full, faded) = (hear(&mut stays, &pkts, 5), hear(&mut leaves, &pkts, 5));

        let ramp = (RATE * GAIN_RAMP_MS / 1000) as usize;
        for (i, (f, s)) in full.iter().zip(&faded).enumerate() {
            let gain = (1.0 - i as f32 / ramp as f32).max(0.0);
            assert!(
                (s - f * gain).abs() < 0.01,
                "sample {i}: {s}, and {f} at gain {gain}"
            );
        }
        let jump = |x: &[f32]| {
            x.windows(2)
                .fold((x[0] - before).abs(), |a, w| a.max((w[1] - w[0]).abs()))
        };
        let peak = full.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        let most = jump(&full) + peak / ramp as f32;
        assert!(peak > 0.4, "the tone plays: {peak}");
        assert!(
            jump(&faded) <= most + 1e-3,
            "a jump of {}, more than {most}",
            jump(&faded)
        );
        assert!(faded[ramp..].iter().all(|&s| s == 0.0), "silent after it");
        assert!(leaves.0.leaving.is_empty(), "its player is freed");
    }

    #[test]
    fn a_stream_back_during_its_fade_starts_a_fresh_player_and_the_old_one_still_fades() {
        let pkts = tone(440.0, 100);
        let [_, mut m] = two_mixers_mid_tone(&pkts);
        m.0.subscribe(&[]);
        hear(&mut m, &pkts, 1);
        m.0.subscribe(&[KEY]);
        assert!(m.0.stats().is_empty(), "no player before its first packet");
        let out = hear(&mut m, &pkts, 40);
        let fade_end = m.0.block_frames();
        let starts = fade_end + out[fade_end..].iter().position(|&s| s != 0.0).unwrap();
        assert!(out[..fade_end].iter().any(|s| s.abs() > 0.1), "still fades");
        let starts_ms = starts * 1000 / RATE as usize;
        assert!(
            (180..=250).contains(&starts_ms),
            "the fresh player fills its buffer first: {starts_ms} ms"
        );
        assert_eq!(m.0.stats()[0].1.jitter.late, 0);
    }

    #[test]
    fn a_flood_of_subscriptions_keeps_the_fading_players_bounded() {
        let pkts = tone(440.0, 12 + JOIN_PACKETS_VOICE);
        let many: Vec<StreamKey> = (0..MAX_SUBSCRIPTIONS)
            .map(|i| StreamKey {
                member: MemberIdx((i / 8) as u8),
                source: SourceId((i % 8) as u8),
            })
            .collect();
        let mut mixer = Mixer::new(RATE).unwrap();
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        // Each round takes one block, half a fade, so the second round finds the first still there.
        for _ in 0..2 {
            mixer.subscribe(&many);
            for &k in &many {
                for p in &pkts {
                    mixer.push_packet(k, p.1, p.2.clone());
                }
            }
            mixer.render(&mut block);
            mixer.subscribe(&[]);
            assert_eq!(mixer.leaving.len(), MAX_SUBSCRIPTIONS);
        }
        for _ in 0..2 {
            mixer.render(&mut block);
        }
        assert!(mixer.leaving.is_empty());
    }

    fn key(member: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(member),
            source: SourceId(0),
        }
    }

    type Packets = Vec<(f64, u32, Vec<u8>)>;

    fn loud_tone(hz: f64, amp: f32, frames: usize) -> Packets {
        let mut sender = Sender::new(7);
        let mut out = Vec::new();
        for k in 0..frames {
            let pcm = sine_stereo(hz, 48_000.0, amp, k * FRAME_SAMPLES, FRAME_SAMPLES);
            sender.push(&pcm, |seq, p| {
                out.push((k as f64 * 20.0 + 20.0, seq, p.to_vec()))
            });
        }
        out
    }

    fn play(mixer: &mut Mixer, streams: &[(StreamKey, Packets)], blocks: usize) -> Vec<f32> {
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        let mut out = Vec::new();
        for b in 0..blocks {
            let now = (b + 1) as f64 * 10.0;
            for (k, pkts) in streams {
                for (at, seq, p) in pkts {
                    if *at <= now && *at > now - 10.0 {
                        mixer.push_packet(*k, *seq, p.clone());
                    }
                }
            }
            mixer.render(&mut block);
            out.extend_from_slice(&block);
        }
        out
    }

    #[test]
    fn four_full_scale_streams_stay_under_the_ceiling() {
        let keys: Vec<_> = (0..4).map(key).collect();
        let streams: Vec<_> = keys
            .iter()
            .zip([220.0, 330.0, 440.0, 550.0])
            .map(|(k, hz)| (*k, loud_tone(hz, 1.0, 100)))
            .collect();
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&keys);
        let out = play(&mut mixer, &streams, 300);
        let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!(peak <= MIX_CEILING, "peak {peak}");
        assert!(
            peak > MIX_CEILING - 0.02,
            "four loud streams played: {peak}"
        );
    }

    #[test]
    fn a_mix_under_the_ceiling_passes_unchanged() {
        let pkts = loud_tone(440.0, 0.5, 100);
        let mut mixer = Mixer::new(RATE).unwrap();
        mixer.subscribe(&[KEY]);
        let mixed = play(&mut mixer, &[(KEY, pkts.clone())], 300);
        let mut alone = StreamPlayer::new(RATE).unwrap();
        let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
        let mut raw = Vec::new();
        for b in 0..300 {
            let now = (b + 1) as f64 * 10.0;
            for (at, seq, p) in &pkts {
                if *at <= now && *at > now - 10.0 {
                    alone.push_packet(*seq, p.clone());
                }
            }
            block.fill(0.0);
            alone.render(&mut block);
            raw.extend_from_slice(&block);
        }
        assert!(raw.iter().any(|s| s.abs() > 0.4), "the tone played");
        assert_eq!(mixed, raw);
    }

    #[test]
    fn a_gain_change_ramps_over_20_ms_and_never_overshoots() {
        let pkts = loud_tone(440.0, 0.5, 100);
        let mut p = StreamPlayer::new(RATE).unwrap();
        let mut out = vec![0.0; p.block_frames * CHANNELS];
        let mut block_at = |p: &mut StreamPlayer, b: usize| {
            let now = (b + 1) as f64 * 10.0;
            for (at, seq, payload) in &pkts {
                if *at <= now && *at > now - 10.0 {
                    p.push_packet(*seq, payload.clone());
                }
            }
            out.fill(0.0);
            let block = p.render(&mut out)?.to_vec();
            Some((block, out.clone()))
        };
        for b in 0..60 {
            block_at(&mut p, b);
        }
        p.set_gain(0.25);
        let mut gains = Vec::new();
        for b in 0..5 {
            let (block, mixed) = block_at(&mut p, 60 + b).expect("playing");
            for f in 0..block.len() / CHANNELS {
                if block[f * CHANNELS].abs() > 0.2 {
                    let at = b * p.block_frames + f;
                    gains.push((at, mixed[f * CHANNELS] / block[f * CHANNELS]));
                }
            }
        }
        let ramp = (RATE * GAIN_RAMP_MS / 1000) as usize;
        assert!(
            gains.windows(2).all(|w| w[1].1 <= w[0].1 + 1e-4),
            "falls steadily"
        );
        assert!(
            gains.iter().all(|g| (0.2499..=1.0001).contains(&g.1)),
            "no overshoot"
        );
        let mid = gains.iter().find(|g| g.0 >= ramp / 2).unwrap();
        assert!((mid.1 - 0.625).abs() < 0.03, "halfway at {mid:?}");
        for g in gains.iter().filter(|g| g.0 >= ramp) {
            assert!((g.1 - 0.25).abs() < 1e-4, "arrived by 20 ms: {g:?}");
        }
        assert!(
            gains.iter().any(|g| g.0 < ramp / 4 && g.1 > 0.8),
            "it did not jump"
        );
    }

    #[test]
    fn the_first_gain_of_a_new_stream_applies_at_once() {
        let pkts = loud_tone(440.0, 0.5, 100);
        let mut quiet = Mixer::new(RATE).unwrap();
        quiet.subscribe(&[KEY]);
        quiet.set_gain(KEY, 0.0);
        let out = play(&mut quiet, &[(KEY, pkts)], 300);
        assert!(
            out.iter().all(|s| s.abs() < 1e-6),
            "muted from the first sample"
        );
    }

    #[test]
    fn a_gain_that_comes_after_the_first_packets_applies_from_the_first_sample() {
        let pkts = loud_tone(440.0, 0.5, 100);
        let (early, rest): (Packets, Packets) = pkts.into_iter().partition(|p| p.0 <= 50.0);
        let mut quiet = Mixer::new(RATE).unwrap();
        quiet.subscribe(&[KEY]);
        for (_, seq, p) in &early {
            quiet.push_packet(KEY, *seq, p.clone());
        }
        // The stream has its player but has not filled its buffer, so nothing has sounded yet.
        quiet.set_gain(KEY, 0.0);
        let out = play(&mut quiet, &[(KEY, rest)], 300);
        let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!(peak < 1e-6, "a stream at gain 0 sounded at {peak}");
    }

    /// 100 ms over the default target, in frames.
    const RAISED: usize = TARGET_FRAMES * 3 / 2;

    fn stream_stats(mixer: &Mixer) -> StreamStats {
        mixer.stats()[0].1
    }

    /// The largest step between neighbours, which a skipped or repeated stretch of a sine shows.
    fn largest_step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    /// Plays 10 s at `from`, moves the target to `to` and plays 40 s more.
    fn move_target(from: usize, to: usize, seed: u64) {
        let mut mixer = keyed_mixer();
        mixer.set_target(KEY, from);
        let pkts = packets(2500, 0.0, 0.0, seed);
        let before = run_from(&mut mixer, &pkts, 0, 0, 1000);
        assert!(stream_stats(&mixer).error_ms.abs() < 5.0);
        mixer.set_target(KEY, to);
        let sent = pkts.partition_point(|p| p.0 <= 10_000.0);
        let after = run_from(&mut mixer, &pkts, sent, 1000, 5000);
        let stats = stream_stats(&mixer);
        assert_eq!(
            (stats.jitter.lost, stats.jitter.late, stats.underruns),
            (0, 0, 0)
        );
        assert!(stats.error_ms.abs() < 5.0, "{} ms off", stats.error_ms);
        assert_eq!(longest_zero_run(&after), 0);
        let steady = largest_step(&before[before.len() / 2..]);
        assert!(largest_step(&after) < steady * 1.2, "a jump in the sine");
    }

    #[test]
    fn a_raised_target_is_reached_without_a_skip_or_a_gap() {
        move_target(TARGET_FRAMES, RAISED, 1);
    }

    #[test]
    fn a_lowered_target_is_reached_without_a_skip_or_a_gap() {
        move_target(RAISED, TARGET_FRAMES, 2);
    }

    #[test]
    fn a_raised_target_under_jitter_drops_no_packet() {
        let mut mixer = keyed_mixer();
        mixer.set_target(KEY, RAISED);
        run(&mut mixer, &packets(6000, 0.0, 40.0, 3), 12_000);
        let stats = stream_stats(&mixer);
        assert_eq!(
            (stats.jitter.lost, stats.jitter.late, stats.underruns),
            (0, 0, 0)
        );
    }

    #[test]
    fn a_silent_stream_starts_at_the_target_it_was_given() {
        let mut mixer = keyed_mixer();
        mixer.set_target(KEY, RAISED);
        let out = run(&mut mixer, &packets(100, 0.0, 0.0, 4), 100);
        let first = out.iter().position(|&s| s != 0.0).expect("audio played");
        // The 15th packet the decoder does not keep to itself fills 300 ms and arrives in the block that
        // ends at 540 ms: sample 23 373 at 44.1 kHz. The default target starts near 19 000.
        assert!(
            (22_900..24_300).contains(&first),
            "started at sample {first}"
        );
    }

    #[test]
    fn a_target_is_kept_within_its_bounds() {
        let mut player = StreamPlayer::new(RATE).unwrap();
        player.set_target(0);
        assert_eq!(player.target(), MIN_TARGET_FRAMES);
        player.set_target(usize::MAX);
        assert_eq!(player.target(), MAX_TARGET_FRAMES);
    }
}
