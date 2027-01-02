//! What a listener hears where the jitter buffer leaves packets out (#365), and where it joins a stream (#372).
//!
//! Each run is held against the best a skip can sound: two clean decodes of the same packets, joined
//! by a 5 ms crossfade, or faded in over 5 ms from silence. `Added` says what the receiver put on top,
//! and `Bounds` how much of it a listener can tell from the same stream with nothing skipped. A case is
//! asserted where a receiver that jumps over packets reads far past that, and is only in the report where
//! it does not.
//! `cargo test -p mosh-audio --test skips -- --ignored --nocapture` prints the figures per signal.

use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::ops::Range;
use std::sync::{Arc, LazyLock};

use mosh_audio::codec::{FRAME_LEN, JOIN_PACKETS, JOIN_PACKETS_VOICE, OpusDecoder};
use mosh_audio::receive::{Mixer, StreamStats};
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, MAX_OPUS_PAYLOAD};
use realfft::{RealFftPlanner, RealToComplex};

const RATE: usize = 48_000;
const MS: usize = RATE / 1000;
/// One `Mixer::render` call.
const BLOCK: usize = 10 * MS;
const FADE: usize = 5 * MS;
/// Packets in the default 200 ms target.
const TARGET: usize = 10;
/// A start after packets that never came rises for this long.
const GAP_RISE: usize = 40 * MS;
const KEY: StreamKey = StreamKey {
    member: MemberIdx(1),
    source: SourceId(0),
};
/// The stream that takes the stage from `KEY`.
const NEXT: StreamKey = StreamKey {
    member: MemberIdx(2),
    source: SourceId(0),
};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Signal {
    Tone(f64),
    /// Detuned chords, a kick on each beat and a pink noise bed.
    Music,
    /// Syllables of a gliding voice. The encoder takes it for speech and codes it in hybrid mode, as
    /// it codes every stream until it knows better, for its first 150 packets.
    Voice,
    /// A kick alone, loud against its own quiet tail.
    Kick,
}

const SIGNALS: [Signal; 6] = [
    Signal::Tone(440.0),
    Signal::Tone(880.0),
    Signal::Tone(3_000.0),
    Signal::Music,
    Signal::Voice,
    Signal::Kick,
];

/// Deterministic xorshift noise in -1..1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

fn kick(beat_s: f64) -> f64 {
    (-beat_s * 16.0).exp() * (TAU * (48.0 * beat_s + 2.0 * (1.0 - (-beat_s * 35.0).exp()))).sin()
}

fn music(len: usize) -> Vec<f32> {
    const CHORDS: [[f64; 3]; 4] = [
        [220.0, 261.63, 329.63],
        [174.61, 220.0, 261.63],
        [196.0, 246.94, 293.66],
        [164.81, 207.65, 246.94],
    ];
    let (mut noise, mut pink) = (Noise(0x9E37_79B9_7F4A_7C15), [0.0; 3]);
    let sample = |i: usize| {
        let t = i as f64 / RATE as f64;
        let held = t % 1.0;
        let envelope = (1.0 - (-held * 80.0).exp()) * (-held * 1.2).exp();
        let mut chord = 0.0;
        for (k, hz) in CHORDS[t as usize % 4].iter().enumerate() {
            for h in 1..=6 {
                let detuned = hz * h as f64 * (1.0 + 0.0015 * (k as f64 - 1.0));
                chord += 0.075 / (h as f64).powf(1.1) * (TAU * detuned * t + (k * h) as f64).sin();
            }
        }
        let white = noise.next();
        // Paul Kellet's economy filter: white noise to pink.
        for (p, (a, b)) in
            pink.iter_mut()
                .zip([(0.99765, 0.099046), (0.963, 0.2965164), (0.57, 1.0526913)])
        {
            *p = a * *p + b * white;
        }
        let bed = 0.006 * (pink.iter().sum::<f64>() + 0.1848 * white);
        (chord * envelope + 0.35 * kick(t % 0.5) + bed) as f32
    };
    (0..len).map(sample).collect()
}

fn voice(len: usize) -> Vec<f32> {
    const VOWELS: [[f64; 4]; 5] = [
        [730.0, 1090.0, 2440.0, 3400.0],
        [270.0, 2290.0, 3010.0, 3600.0],
        [300.0, 870.0, 2240.0, 3300.0],
        [530.0, 1840.0, 2480.0, 3500.0],
        [570.0, 840.0, 2410.0, 3300.0],
    ];
    const BANDWIDTHS: [f64; 4] = [70.0, 90.0, 130.0, 200.0];
    const SYLLABLE_S: f64 = 0.22;
    let vowel = |n: usize| VOWELS[(n * 3 + n / 4) % 5];
    let rate = RATE as f64;
    let (mut noise, mut formants, mut glottis) = (Noise(0x123_4567), [[0.0; 2]; 4], (0.0, 0.0));
    let sample = |i: usize| {
        let t = i as f64 / rate;
        let (n, s) = ((t / SYLLABLE_S) as usize, t % SYLLABLE_S / SYLLABLE_S);
        let envelope = if n % 7 == 6 || s > 0.78 {
            0.0
        } else {
            (s / 0.12).min(1.0) * ((0.78 - s) / 0.2).min(1.0)
        };
        let pitch = (125.0 + 25.0 * (TAU * t * 0.7).sin() - 18.0 * s)
            * (1.0 + 0.01 * (TAU * 5.0 * t).sin());
        let (phase, pulse) = &mut glottis;
        *phase += pitch / rate;
        let struck = *phase >= 1.0;
        *phase -= f64::from(struck);
        *pulse += 0.25 * (f64::from(struck) - *pulse);
        let mut v = (*pulse + 0.004 * noise.next()) * envelope;
        for (k, y) in formants.iter_mut().enumerate() {
            let hz = vowel(n)[k] + (vowel(n + 1)[k] - vowel(n)[k]) * s * s;
            let r = (-PI * BANDWIDTHS[k] / rate).exp();
            let c = 2.0 * r * (TAU * hz / rate).cos();
            v = v * (1.0 - c + r * r) + c * y[0] - r * r * y[1];
            *y = [v, y[0]];
        }
        (2.5 * v) as f32
    };
    (0..len).map(sample).collect()
}

impl Signal {
    fn mono(self, len: usize) -> Vec<f32> {
        let s = |i: usize| i as f64 / RATE as f64;
        match self {
            Self::Tone(hz) => (0..len)
                .map(|i| (0.5 * (TAU * hz * s(i)).sin()) as f32)
                .collect(),
            Self::Music => music(len),
            Self::Voice => voice(len),
            Self::Kick => (0..len).map(|i| (0.7 * kick(s(i) % 0.5)) as f32).collect(),
        }
    }
}

fn stereo(mono: &[f32]) -> Vec<f32> {
    mono.iter().flat_map(|&s| [s; CHANNELS]).collect()
}

/// A signal's packets, and what a decoder that got every one of them plays.
struct Stream {
    packets: Vec<(u32, Vec<u8>)>,
    clean: Vec<f32>,
}

impl Stream {
    /// As senders coded it before #372: every packet leans on the one before. Rooms still hold such senders, and a skip
    /// does the most harm in their streams.
    fn new(signal: Signal, frames: usize, first_seq: u32) -> Self {
        Self::coded_before_372(&signal.mono(frames * FRAME_SAMPLES), first_seq)
    }

    fn coded_before_372(mono: &[f32], first_seq: u32) -> Self {
        let mut encoder = opus::Encoder::new(
            RATE as u32,
            opus::Channels::Stereo,
            opus::Application::Audio,
        )
        .unwrap();
        encoder
            .set_bitrate(opus::Bitrate::Bits(128_000))
            .and_then(|()| encoder.set_inband_fec(true))
            .and_then(|()| encoder.set_packet_loss_perc(5))
            .unwrap();
        let pcm = stereo(mono);
        let frames = pcm.as_chunks::<FRAME_LEN>().0.iter();
        let code = |(seq, frame): (u32, &[f32; FRAME_LEN])| {
            let mut payload = vec![0; MAX_OPUS_PAYLOAD];
            let len = encoder.encode_float(frame, &mut payload).unwrap();
            payload.truncate(len);
            (seq, payload)
        };
        Self::of((first_seq..).zip(frames).map(code).collect())
    }

    /// As `Sender` codes it.
    fn sent(mono: &[f32]) -> Self {
        let (mut sender, mut packets) = (Sender::new(7), Vec::new());
        sender.push(&stereo(mono), |seq, p| packets.push((seq, p.to_vec())));
        Self::of(packets)
    }

    fn of(packets: Vec<(u32, Vec<u8>)>) -> Self {
        let (mut decoder, mut frame) = (OpusDecoder::new().unwrap(), [0.0; FRAME_LEN]);
        let mut clean = Vec::new();
        for (_, p) in &packets {
            decoder.decode(p, &mut frame).unwrap();
            clean.extend(frame.iter().step_by(CHANNELS));
        }
        Self { packets, clean }
    }

    /// The clean decode from packet `n` on.
    fn from(&self, n: usize) -> &[f32] {
        &self.clean[n * FRAME_SAMPLES..]
    }
}

/// What came out, block by block.
struct Heard {
    out: Vec<f32>,
    /// Whether each block held audio of the stream.
    sounded: Vec<bool>,
    lost: u64,
    dropped: u64,
    underruns: u64,
}

impl Heard {
    /// The output from where the stream last went from silent to sounding.
    fn since_last_start(&self) -> &[f32] {
        &self.out[self.last_start()..]
    }

    /// Holds the last start against one that rises to `clean` over `rise` samples: the silence just
    /// before it, and what plays up to 200 ms after.
    fn judge_last_start(&self, clean: &[f32], rise: usize) -> Added {
        const SILENCE: usize = 2 * SLACK;
        let out = &self.out[self.last_start() - SILENCE..];
        let ideal = splice(None, SILENCE, clean, rise);
        judge(out, &ideal, SILENCE - SLACK..SILENCE + 200 * MS)
    }

    /// The packets the player kept to itself before it sounded, given one at a time from `on_time(0)` on.
    fn waited(&self) -> usize {
        waited(self.last_start() / BLOCK)
    }

    /// The sample at which the stream last went from silent to sounding.
    fn last_start(&self) -> usize {
        let silent = (0..self.sounded.len())
            .rev()
            .skip_while(|&b| !self.sounded[b])
            .find(|&b| !self.sounded[b]);
        (silent.expect("the stream starts silent") + 1) * BLOCK
    }
}

/// Renders `blocks` blocks of 10 ms. `arrivals` are (block, seq, payload), in any order of blocks but for the first.
/// Silence comes ahead of them, as ahead of a track, so the player is done waiting when the first one comes.
fn play<'a>(
    arrivals: impl IntoIterator<Item = (usize, &'a (u32, Vec<u8>))>,
    blocks: usize,
    each: impl FnMut(usize, &mut Mixer),
) -> Heard {
    /// A frame of digital silence, as Opus codes it.
    const SILENT: [u8; 3] = [0xfc, 0xff, 0xfe];
    let arrivals: Vec<_> = arrivals.into_iter().collect();
    let (block, &(seq, _)) = arrivals[0];
    let silence: Vec<_> = (seq - JOIN_PACKETS as u32..seq)
        .map(|seq| (seq, SILENT.to_vec()))
        .collect();
    let silence = silence.iter().map(|p| (block, p));
    join(silence.chain(arrivals), blocks, each)
}

/// `play` for a listener who gets nothing ahead of the first packet.
fn join<'a>(
    arrivals: impl IntoIterator<Item = (usize, &'a (u32, Vec<u8>))>,
    blocks: usize,
    mut each: impl FnMut(usize, &mut Mixer),
) -> Heard {
    let mut due: Vec<_> = arrivals.into_iter().collect();
    due.sort_by_key(|(block, _)| *block);
    let mut due = due.into_iter().peekable();
    let mut mixer = Mixer::new(RATE as u32).unwrap();
    mixer.subscribe(&[KEY]);
    let mut block = [0.0; BLOCK * CHANNELS];
    let (mut out, mut sounded, mut played) = (Vec::new(), Vec::new(), 0);
    for b in 0..blocks {
        each(b, &mut mixer);
        while let Some((_, (seq, p))) = due.next_if(|(at, _)| *at <= b) {
            mixer.push_packet(KEY, *seq, p.clone());
        }
        mixer.render(&mut block);
        out.extend(block.iter().step_by(CHANNELS));
        let now = mixer.stats().first().map_or(0, |(_, s)| s.blocks);
        sounded.push(now > played);
        played = now;
    }
    let stats = mixer.stats()[0].1;
    Heard {
        out,
        sounded,
        lost: stats.jitter.lost,
        dropped: stats.jitter.dropped,
        underruns: stats.underruns,
    }
}

/// `from`, or silence, until `to` has faded in over `fade` samples at `at`.
fn splice(from: Option<&[f32]>, at: usize, to: &[f32], fade: usize) -> Vec<f32> {
    let old = |i: usize| from.map_or(0.0, |f| f[i]);
    let mut out: Vec<f32> = (0..at).map(old).collect();
    for (i, &new) in to.iter().enumerate() {
        let gain = if i < fade {
            0.5 - 0.5 * (PI * (i as f64 + 0.5) / fade as f64).cos()
        } else {
            1.0
        } as f32;
        let tail = if i < fade {
            old(at + i) * (1.0 - gain)
        } else {
            0.0
        };
        out.push(tail + new * gain);
    }
    out
}

/// What the receiver added to an ideal splice, at its worst moment.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Added {
    /// Its peak over the splice's peak there. A bump reads over 1.
    peak: f64,
    /// Decibels by which any critical band of any 5 ms stands over what the splice masks there. A
    /// click is energy in bands the sound around it leaves empty, so it reads well over 0.
    click_db: f64,
    /// Decibels by which 23 ms (10 cycles of 440 Hz) are louder, and quieter, than the splice.
    louder_db: f64,
    quieter_db: f64,
}

impl Added {
    fn worst(self, other: Self) -> Self {
        Self {
            peak: self.peak.max(other.peak),
            click_db: self.click_db.max(other.click_db),
            louder_db: self.louder_db.max(other.louder_db),
            quieter_db: self.quieter_db.min(other.quieter_db),
        }
    }

    const NOTHING: Self = Self {
        peak: 0.0,
        click_db: f64::MIN,
        louder_db: 0.0,
        quieter_db: 0.0,
    };
}

/// Edges of the critical bands in Hz (Zwicker), the last at 15.5 kHz.
const BARK: [usize; 25] = [
    0, 100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150,
    3700, 4400, 5300, 6400, 7700, 9500, 12000, 15500,
];
type Bands = [f64; 24];
const WINDOW: usize = 5 * MS;
const HOP: usize = WINDOW / 4;
/// The ideal is heard this much finer, so that a splice never falls between two of its windows.
const FINE: usize = HOP / 10;
const CYCLES: usize = 23 * MS;
/// The mixer's resampler and drift control move a sample by less than this.
const SLACK: usize = 10 * MS;
/// Quieter than this, a level is silence: -46 dBFS.
const QUIET: f64 = 0.005;

fn at(x: &[f32], from: usize, len: usize) -> &[f32] {
    &x[from.min(x.len())..(from + len).min(x.len())]
}

fn peak(x: &[f32]) -> f64 {
    x.iter().fold(0.0, |a, s| a.max(f64::from(s.abs())))
}

/// The RMS level of any stretch of a sound, from the running sum of its squares.
struct Levels(Vec<f64>);

impl Levels {
    fn new(x: &[f32]) -> Self {
        let squares = x.iter().scan(0.0, |sum, &s| {
            *sum += f64::from(s).powi(2);
            Some(*sum)
        });
        Self(std::iter::once(0.0).chain(squares).collect())
    }

    /// From sample `from` on for `CYCLES`, or to the end of the sound.
    fn rms(&self, from: usize) -> f64 {
        let end = self.0.len() - 1;
        let (from, to) = (from.min(end), (from + CYCLES).min(end));
        ((self.0[to] - self.0[from]).max(0.0) / (to - from).max(1) as f64).sqrt()
    }
}

static HANN: LazyLock<[f32; WINDOW]> = LazyLock::new(|| {
    std::array::from_fn(|k| {
        let hann = 0.5 - 0.5 * (TAU * (k as f64 + 0.5) / WINDOW as f64).cos();
        (hann * 4.0 / WINDOW as f64) as f32
    })
});
static FFT: LazyLock<Arc<dyn RealToComplex<f32>>> =
    LazyLock::new(|| RealFftPlanner::new().plan_fft_forward(2 * WINDOW));

/// The power in each critical band of every 5 ms Hann window, one per `hop`.
fn bands(x: &[f32], hop: usize) -> Vec<Bands> {
    let (mut input, mut bins) = (FFT.make_input_vec(), FFT.make_output_vec());
    let hz_per_bin = RATE / (2 * WINDOW);
    // Whole windows only: a cut one would read as a click.
    (0..x.len() - WINDOW)
        .step_by(hop)
        .map(|i| {
            input.fill(0.0);
            for ((to, s), hann) in input.iter_mut().zip(at(x, i, WINDOW)).zip(&*HANN) {
                *to = s * hann;
            }
            FFT.process(&mut input, &mut bins).unwrap();
            std::array::from_fn(|b| {
                bins[BARK[b] / hz_per_bin..BARK[b + 1] / hz_per_bin]
                    .iter()
                    .map(|c| f64::from(c.norm_sqr()))
                    .sum()
            })
        })
        .collect()
}

/// What a sound with the powers `m` masks: itself in its own band, and from 15 dB under it in the
/// next band, 10 dB less per band up and 25 dB less per band down. Never under -75 dBFS: with full
/// scale at a loud 90 dB SPL a steady sound is heard from about -90 dBFS, and one of 5 ms needs 15 dB more.
fn masked(m: &Bands) -> Bands {
    std::array::from_fn(|b| {
        m.iter().enumerate().fold(10f64.powf(-7.5), |most, (z, p)| {
            let db = match b.abs_diff(z) as f64 {
                0.0 => 0.0,
                up if b > z => -5.0 - 10.0 * up,
                down => 10.0 - 25.0 * down,
            };
            most.max(p * 10f64.powf(db / 10.0))
        })
    })
}

/// Holds `out` against `ideal` over the samples `range`, sample for sample but for `SLACK`.
fn judge(out: &[f32], ideal: &[f32], range: Range<usize>) -> Added {
    let near = |i: usize, len: usize| at(ideal, i.saturating_sub(SLACK), len + 2 * SLACK);
    let db = |a: f64, b: f64| 20.0 * (a.max(QUIET) / b.max(QUIET)).log10();
    let mut added = Added::NOTHING;
    for i in range.clone().step_by(BLOCK / 2) {
        let bump = peak(at(out, i, BLOCK)) / peak(near(i, BLOCK)).max(0.02);
        added.peak = added.peak.max(bump);
    }
    let (heard, wanted) = (Levels::new(out), Levels::new(ideal));
    for i in range.clone().step_by(HOP) {
        let levels = (i.saturating_sub(SLACK)..=i + SLACK)
            .step_by(HOP)
            .map(|k| wanted.rms(k));
        let (least, most) = levels.fold((f64::MAX, 0.0f64), |(l, m), v| (l.min(v), m.max(v)));
        added.louder_db = added.louder_db.max(db(heard.rms(i), most));
        added.quieter_db = added.quieter_db.min(db(heard.rms(i), least));
    }
    // Window `w` of `clean` starts at sample `first + w * FINE`.
    let first = range.start.saturating_sub(SLACK);
    let clean = bands(at(ideal, first, range.end - first + SLACK + WINDOW), FINE);
    let windows = bands(at(out, range.start, range.len() + WINDOW), HOP);
    for (i, e) in range.clone().step_by(HOP).zip(windows) {
        let mut around = [0.0; 24];
        let w = (i - first) / FINE;
        let slack = SLACK / FINE;
        for w in &clean[w.saturating_sub(slack)..(w + slack + 1).min(clean.len())] {
            for (a, p) in around.iter_mut().zip(w) {
                *a = f64::max(*a, *p);
            }
        }
        for (e, m) in e.iter().zip(masked(&around)) {
            added.click_db = added.click_db.max(10.0 * (e / m).log10());
        }
    }
    added
}

/// Packet `k` reaches the listener in the block after it was sent.
fn on_time(k: usize) -> usize {
    2 * k + 1
}

/// The packets a player kept to itself when its first sound is in this block, and packet 0 came in block 1.
fn waited(block: usize) -> usize {
    let waited = (block - on_time(TARGET - 1)) / 2;
    assert!(waited <= JOIN_PACKETS_VOICE, "{waited} packets go unheard");
    waited
}

/// At packet `age` the next `TARGET + skip` come at once: `skip` more than the delay has room for.
/// Later packets follow at their pace.
fn skip_at(stream: &Stream, age: usize, skip: usize) -> Heard {
    let arrivals = stream.packets.iter().enumerate().map(|(k, p)| {
        let late = k.saturating_sub(age + TARGET + skip - 1);
        (on_time(k.min(age)) + 2 * late, p)
    });
    let heard = play(arrivals, on_time(age) + 50, |_, _| ());
    let what = (heard.dropped, heard.lost, heard.underruns);
    assert_eq!(what, (skip as u64, 0, 0), "{age}: dropped, lost, dry");
    heard
}

fn skip_while_it_sounds(stream: &Stream, age: usize, skip: usize) -> Added {
    let join = age * FRAME_SAMPLES;
    let ideal = splice(Some(&stream.clean), join, stream.from(age + skip), FADE);
    let heard = skip_at(stream, age, skip);
    let out = heard.since_last_start();
    judge(out, &ideal, join - 40 * MS..join + 160 * MS)
}

/// With fewer packets than the target the listener is silent yet, and starts right after the skip.
fn skip_before_it_sounds(stream: &Stream, age: usize, skip: usize) -> Added {
    skip_at(stream, age, skip).judge_last_start(stream.from(age + skip), FADE)
}

/// Five packets wait for the target when 14 more come at once, without the first one the buffer would keep. Those after
/// it do not fill the target, so the start keeps 20 ms from before the skip.
fn skip_behind_old_audio(stream: &Stream) -> Added {
    const HELD: usize = 5;
    const GONE: usize = 10;
    let arrivals = (stream.packets.iter().enumerate())
        .filter(|(k, _)| *k != GONE)
        .map(|(k, p)| {
            let late = k.saturating_sub(GONE + TARGET - 1);
            (on_time(k.min(HELD)) + 2 * late, p)
        });
    let heard = play(arrivals, on_time(HELD) + 50, |_, _| ());
    let what = (heard.dropped, heard.lost, heard.underruns);
    assert_eq!(what, ((GONE - HELD) as u64, 1, 0), "dropped, lost, dry");
    let (old, new) = (stream.from(HELD - 1), stream.from(GONE + 1));
    let clean = splice(Some(old), FRAME_SAMPLES, new, FADE);
    heard.judge_last_start(&clean, GAP_RISE)
}

/// From packet `age` on the network is `early` packets faster, so the buffer trims that many a
/// second later.
fn trim(stream: &Stream, age: usize, early: usize) -> Added {
    let arrivals = stream
        .packets
        .iter()
        .enumerate()
        .map(|(k, p)| (on_time(k - early.min(k.saturating_sub(age))), p));
    let blocks = on_time(age) + 200;
    let (mut seen, mut trimmed_at) = (0, 0);
    let heard = play(arrivals, blocks, |b, mixer| {
        let dropped = mixer.stats().first().map_or(0, |(_, s)| s.jitter.dropped);
        if dropped > seen {
            (seen, trimmed_at) = (dropped, b);
        }
    });
    let skip = heard.dropped as usize;
    assert!(
        skip >= early - 2 && heard.lost == 0 && heard.underruns == 0,
        "trimmed {skip} of {early} packets, {} lost, dry {} times",
        heard.lost,
        heard.underruns
    );
    // The join plays once the audio decoded before it has: about the target later.
    let start = heard.last_start();
    let soon = (trimmed_at * BLOCK - start) / FRAME_SAMPLES;
    best((soon..soon + TARGET + 4).map(|packet| {
        let join = packet * FRAME_SAMPLES;
        let ideal = splice(Some(&stream.clean), join, stream.from(packet + skip), FADE);
        let from = soon * FRAME_SAMPLES - 40 * MS;
        judge(&heard.out[start..], &ideal, from..from + 400 * MS)
    }))
}

/// The link holds the 30 packets from `age` on back and lets them go at once, so the stream runs dry
/// and starts again from the newest ten.
fn restart_from_held(stream: &Stream, age: usize) -> Added {
    const HELD: usize = 30;
    let back = age + HELD;
    let arrivals = stream.packets.iter().enumerate().map(|(k, p)| {
        let held = (age..back).contains(&k);
        (on_time(if held { back } else { k }), p)
    });
    let heard = play(arrivals, on_time(back) + 50, |_, _| ());
    assert_eq!((heard.underruns, heard.lost), (1, 0));
    restarted(stream, back + 1 - TARGET, |clean| {
        heard.judge_last_start(clean, FADE)
    })
}

/// 20 packets never came, so the stream ran dry and started again after them.
struct Lost<'a> {
    stream: &'a Stream,
    heard: Heard,
    /// The first packet after them.
    back: usize,
}

impl<'a> Lost<'a> {
    fn from(stream: &'a Stream, age: usize) -> Self {
        const GONE: usize = 20;
        let back = age + GONE;
        let arrivals = (stream.packets.iter().enumerate())
            .filter(|(k, _)| !(age..back).contains(k))
            .map(|(k, p)| (on_time(k), p));
        let heard = play(arrivals, on_time(back) + 60, |_, _| ());
        assert_eq!((heard.underruns, heard.lost), (1, GONE as u64));
        Self {
            stream,
            heard,
            back,
        }
    }

    fn start(&self) -> Added {
        restarted(self.stream, self.back, |clean| {
            self.heard.judge_last_start(clean, GAP_RISE)
        })
    }

    /// What is left of it from the third packet on.
    fn third_packet_on(&self) -> Added {
        let (third, out) = (2 * FRAME_SAMPLES, self.heard.since_last_start());
        restarted(self.stream, self.back, |clean| {
            judge(out, clean, third..third + 150 * MS)
        })
    }

    /// The most that any 10 ms peak over the clean decode within 30 ms of them, which is further than a start can fall
    /// beside its place.
    fn burst(&self) -> f64 {
        const BESIDE: usize = 30 * MS;
        let out = self.heard.since_last_start();
        let over = |i: usize| {
            let from = self.back * FRAME_SAMPLES + i - BESIDE;
            let near = at(&self.stream.clean, from, BLOCK + 2 * BESIDE);
            peak(at(out, i, BLOCK)) / peak(near).max(0.02)
        };
        let blocks = (0..200 * MS).step_by(BLOCK / 2);
        blocks.map(over).fold(0.0, f64::max)
    }
}

/// Judges a restart against the clean decode from packet `n`. What is left from before the gap counts
/// toward the target, so the start may fall up to 20 ms beside it.
fn restarted(stream: &Stream, n: usize, judge: impl Fn(&[f32]) -> Added) -> Added {
    let from = n * FRAME_SAMPLES;
    best(
        (from - 20 * MS..=from + 20 * MS)
            .step_by(5 * MS)
            .map(|from| judge(&stream.clean[from..])),
    )
}

/// A listener who subscribes at packet `age`, as at a turn change: a new player with a new decoder.
fn join_mid_stream(stream: &Stream, age: usize) -> Added {
    let arrivals = (stream.packets[age..].iter().enumerate()).map(|(k, p)| (on_time(k), p));
    let heard = join(arrivals, 80, |_, _| ());
    heard.judge_last_start(stream.from(age + heard.waited()), FADE)
}

/// A join at packet `age` that loses the last packet of its wait.
fn join_with_a_loss(stream: &Stream, age: usize) -> Added {
    const LOST: usize = JOIN_PACKETS - 1;
    let arrivals = (stream.packets[age..].iter().enumerate())
        .filter(|(k, _)| *k != LOST)
        .map(|(k, p)| (on_time(k), p));
    let heard = join(arrivals, 80, |_, _| ());
    // The packet after the lost one sounds, or ends the wait in its place.
    best((1..=2).map(|n| heard.judge_last_start(stream.from(age + LOST + n), FADE)))
}

/// 70 packets never came, more than the buffer looks back over, so it started over and its decoder with it.
fn back_after_outage(stream: &Stream, age: usize) -> Added {
    let back = age + 70;
    let arrivals = (stream.packets.iter().enumerate())
        .filter(|(k, _)| !(age..back).contains(k))
        .map(|(k, p)| (on_time(k), p));
    let heard = play(arrivals, on_time(back) + 80, |_, _| ());
    assert_eq!((heard.underruns, heard.lost), (1, 0));
    best(
        (back..=back + JOIN_PACKETS_VOICE)
            .map(|n| restarted(stream, n, |clean| heard.judge_last_start(clean, GAP_RISE))),
    )
}

/// `next` takes the stage from `old` when it is `age` packets old: the old stream fades over 20 ms, and the new one
/// starts once its buffer holds enough. Judged from before the switch to after the start.
fn hand_over(old: &Stream, next: &Stream, age: usize) -> Added {
    const SWITCH: usize = 70;
    const FADES: usize = 20 * MS;
    let start = Cell::new(None);
    let arrivals = old.packets.iter().enumerate();
    let arrivals = arrivals.map(|(k, p)| (on_time(k), p));
    let heard = play(arrivals, SWITCH + 80, |b, mixer| {
        if b == SWITCH {
            mixer.subscribe(&[NEXT]);
        }
        if b >= SWITCH && (b - SWITCH) % 2 == 1 {
            let (seq, p) = &next.packets[age + (b - SWITCH) / 2];
            mixer.push_packet(NEXT, *seq, p.clone());
        }
        let sounds = |(k, s): &(StreamKey, StreamStats)| *k == NEXT && s.blocks > 0;
        if start.get().is_none() && mixer.stats().iter().any(sounds) {
            start.set(Some(b - 1));
        }
    });
    let first = heard.sounded.iter().position(|s| *s).unwrap() * BLOCK;
    let (switch, start) = (SWITCH * BLOCK, start.get().expect("it starts"));
    let mut stage = splice(None, first, old.from(0), FADE);
    stage.truncate(switch + FADES);
    for (i, s) in stage[switch..].iter_mut().enumerate() {
        *s *= 1.0 - i as f32 / FADES as f32;
    }
    let (at, clean) = (start * BLOCK, next.from(age + waited(start - SWITCH)));
    stage.resize(at, 0.0);
    stage.extend(splice(None, 0, clean, FADE));
    judge(&heard.out, &stage, switch - 40 * MS..at + 200 * MS)
}

/// Frames of silence ahead of a track: what a join waits for in CELT, and the two that a listener can miss.
const LEAD: usize = JOIN_PACKETS + MAY_MISS;
const MAY_MISS: usize = 2;

/// A track begins after `before`, which its owner's encoder coded too. It sends `LEAD` frames of silence first, as the
/// queue does.
struct Opening {
    stream: Stream,
    /// The packet where the silence begins.
    first: usize,
}

impl Opening {
    fn new(before: Option<Signal>, track: Signal) -> Self {
        const OLD: usize = 100;
        let before = before.map_or(Vec::new(), |s| s.mono(OLD * FRAME_SAMPLES));
        let (mut sender, mut packets) = (Sender::new(7), Vec::new());
        let mut emit = |seq, p: &[u8]| packets.push((seq, p.to_vec()));
        sender.push(&stereo(&before), &mut emit);
        for _ in 0..LEAD {
            sender.push_silence(&mut emit);
        }
        sender.push(&stereo(&track.mono(50 * FRAME_SAMPLES)), &mut emit);
        Self {
            stream: Stream::of(packets),
            first: before.len() / FRAME_SAMPLES,
        }
    }

    /// How the track opens for a listener whose subscription comes `missed` packets late, and how many packets of the
    /// track itself it does not hear.
    fn heard_from(&self, missed: usize) -> (Added, usize) {
        let from = self.first + missed;
        let arrivals = self.stream.packets[from..].iter().enumerate();
        let heard = join(arrivals.map(|(k, p)| (on_time(k), p)), 60, |_, _| ());
        let clean = self.stream.from(from + heard.waited());
        let lost = (missed + heard.waited()).saturating_sub(LEAD);
        (heard.judge_last_start(clean, FADE), lost)
    }
}

/// Packet `k` never came while the stream sounds. Judged from the packet before it to 160 ms after it.
fn lose_one(stream: &Stream, k: usize) -> Added {
    let arrivals = (stream.packets.iter().enumerate())
        .filter(|(n, _)| *n != k)
        .map(|(n, p)| (on_time(n), p));
    let heard = play(arrivals, on_time(k) + 60, |_, _| ());
    assert_eq!((heard.lost, heard.underruns), (1, 0));
    let from = (k - 1) * FRAME_SAMPLES;
    let out = heard.since_last_start();
    judge(out, &stream.clean, from..from + 200 * MS)
}

/// The listener's buffer target moves from 200 ms to `to_ms` while the stream sounds. Each half
/// second is held against the clean decode, which it may by then lead or lag.
fn slide(stream: &Stream, to_ms: usize) -> Added {
    let blocks = 2 * stream.packets.len();
    let arrivals = stream.packets.iter().enumerate();
    let heard = play(
        arrivals.map(|(k, p)| (on_time(k), p)),
        blocks,
        |b, mixer| {
            if b == 100 {
                mixer.set_target(KEY, to_ms * MS);
            }
        },
    );
    let what = (heard.dropped, heard.lost, heard.underruns);
    assert_eq!(what, (0, 0, 0), "dropped, lost, dry");
    let out = heard.since_last_start();
    let moved = (200 - to_ms as isize).unsigned_abs() * MS;
    let pieces = (moved + SLACK..out.len() - 500 * MS - moved).step_by(500 * MS);
    worst(pieces.map(|i| {
        best((0..=moved).step_by(5 * MS).map(|by| {
            // A lower target plays ahead, a higher one behind.
            let clean = if to_ms < 200 {
                &stream.clean[by..]
            } else {
                &stream.clean[..]
            };
            let (out, i) = if to_ms < 200 {
                (out, i)
            } else {
                (&out[by..], i - by)
            };
            judge(out, clean, i..i + 480 * MS)
        }))
    }))
}

/// The sender starts over with a new encoder and far sequence numbers while the stream sounds, as
/// when it stops a share and starts another under the same key.
fn new_encoder(stream: &Stream, age: usize, next: &Stream) -> Added {
    let old = stream.packets[..age].iter().enumerate();
    let new = next.packets.iter().enumerate();
    let arrivals = old
        .map(|(k, p)| (on_time(k), p))
        .chain(new.map(|(k, p)| (on_time(age + k), p)));
    let heard = play(arrivals, on_time(age) + 50, |_, _| ());
    assert_eq!((heard.lost, heard.dropped, heard.underruns), (0, 0, 0));
    let join = age * FRAME_SAMPLES;
    let out = heard.since_last_start();
    let ideal = splice(Some(&stream.clean), join, next.from(0), FADE);
    judge(out, &ideal, join - 40 * MS..join + 200 * MS)
}

/// Over a run of cases the worst of each figure.
fn worst(cases: impl IntoIterator<Item = Added>) -> Added {
    cases.into_iter().fold(Added::NOTHING, Added::worst)
}

/// Of readings that differ in where the join is taken to be, the one that fits.
fn best(readings: impl IntoIterator<Item = Added>) -> Added {
    let misfit = |a: &Added| a.click_db.max(0.0) + a.louder_db - a.quieter_db;
    readings
        .into_iter()
        .min_by(|a, b| misfit(a).total_cmp(&misfit(b)))
        .unwrap()
}

/// What the figures read for the whole stream with no packet left out. It is how far they wander by themselves in this
/// build, so every bound starts from it.
fn nothing_skipped(stream: &Stream) -> Added {
    const PIECE: usize = 200 * MS;
    let arrivals = stream.packets.iter().enumerate();
    let arrivals = arrivals.map(|(k, p)| (on_time(k), p));
    let heard = join(arrivals, 2 * stream.packets.len(), |_, _| ());
    let (out, clean) = (heard.since_last_start(), stream.from(heard.waited()));
    let pieces = (SLACK..out.len() - PIECE - CYCLES).step_by(PIECE);
    worst(pieces.map(|i| judge(out, clean, i..i + PIECE)))
}

/// The least change of level a listener can tell.
const LEVEL_DB: f64 = 1.0;
/// `masked` takes a sound as strong as what plays in its band for just masked, and the two together are 3 dB over it.
const CLICK_DB: f64 = 3.0;

/// The most a listener cannot tell from the stream with nothing skipped.
struct Bounds(Added);

impl Bounds {
    fn of(stream: &Stream) -> Self {
        let own = nothing_skipped(stream);
        Self(Added {
            peak: own.peak * 10f64.powf(LEVEL_DB / 20.0),
            click_db: own.click_db + CLICK_DB,
            louder_db: own.louder_db + LEVEL_DB,
            quieter_db: own.quieter_db - LEVEL_DB,
        })
    }

    fn keeps_level(&self, a: &Added) -> bool {
        a.peak <= self.0.peak
            && a.louder_db <= self.0.louder_db
            && a.quieter_db >= self.0.quieter_db
    }

    fn has_no_click(&self, a: &Added) -> bool {
        a.click_db <= self.0.click_db
    }

    fn assert_nothing_added(&self, signal: Signal, what: &str, a: Added) {
        let clean = self.keeps_level(&a) && self.has_no_click(&a);
        assert!(clean, "{signal:?}, {what}: {a:.2?}, at most {:.2?}", self.0);
    }
}

/// 11 is the most a trim takes from a stream at the default target.
const SKIPS: [usize; 4] = [1, 2, 5, 11];
/// More than the decoder hears of, `mosh_core::playout::SETTLE`. What it then gets wrong is too quiet to change a level,
/// but the silence after a kick does not mask it.
const LONG_SKIP: usize = 20;

#[test]
fn a_skip_while_the_stream_sounds_is_a_clean_splice() {
    for signal in SIGNALS {
        let stream = Stream::new(signal, 90, 7);
        let bounds = Bounds::of(&stream);
        for age in [10, 12, 15, 19, 27, 50] {
            for k in SKIPS {
                let added = skip_while_it_sounds(&stream, age, k);
                bounds.assert_nothing_added(signal, &format!("{k} skipped at {age}"), added);
            }
            let a = skip_while_it_sounds(&stream, age, LONG_SKIP);
            let kept = bounds.keeps_level(&a);
            assert!(kept, "{signal:?}, {LONG_SKIP} skipped at {age}: {a:.2?}");
        }
    }
}

#[test]
fn a_skip_before_the_stream_sounds_leaves_a_clean_start() {
    for signal in SIGNALS {
        let stream = Stream::new(signal, 70, 7);
        let bounds = Bounds::of(&stream);
        for age in [1, 4, 7, 9] {
            for k in SKIPS {
                let added = skip_before_it_sounds(&stream, age, k);
                bounds.assert_nothing_added(signal, &format!("{k} skipped at {age}"), added);
            }
            let a = skip_before_it_sounds(&stream, age, LONG_SKIP);
            let kept = bounds.keeps_level(&a);
            assert!(kept, "{signal:?}, {LONG_SKIP} skipped at {age}: {a:.2?}");
        }
    }
}

/// The skip takes a whole number of cycles of 3 kHz, so that tone has no step to hide. The start rises over 40 ms, which
/// a level would read, so this holds the click alone.
#[test]
fn a_start_that_keeps_audio_from_before_a_skip_joins_it() {
    for signal in SIGNALS {
        if signal == Signal::Tone(3_000.0) {
            continue;
        }
        let stream = Stream::new(signal, 70, 7);
        let (bounds, a) = (Bounds::of(&stream), skip_behind_old_audio(&stream));
        assert!(bounds.has_no_click(&a), "{signal:?}: {a:.2?}");
    }
}

/// The encoder takes speech for speech at any age, so a voice is at risk long after its start. The danger is a jump from
/// one hybrid packet to another. Which packets are hybrid is the encoder's guess and can differ between builds, so the
/// test looks for such jumps.
#[test]
fn a_skip_in_a_voice_is_a_clean_splice_at_any_age() {
    let stream = Stream::new(Signal::Voice, 200, 7);
    let bounds = Bounds::of(&stream);
    let hybrid = |k: usize| (12..16).contains(&(stream.packets[k].1[0] >> 3));
    let (mut found, mut sought) = (0, 0);
    for from in (60..130).step_by(7) {
        for k in SKIPS {
            sought += 1;
            let Some(age) = (from..from + 7).find(|age| hybrid(age - 1) && hybrid(age + k)) else {
                continue;
            };
            found += 1;
            let added = skip_while_it_sounds(&stream, age, k);
            bounds.assert_nothing_added(Signal::Voice, &format!("{k} skipped at {age}"), added);
        }
    }
    assert!(
        2 * found > sought,
        "the encoder no longer takes this signal for speech: {found} hybrid jumps of {sought}"
    );
}

/// The jump of a trim is audible in these signals. In music and at 3 kHz it falls where it cannot be told.
#[test]
fn a_trimmed_backlog_is_a_clean_splice() {
    for signal in [
        Signal::Tone(440.0),
        Signal::Tone(880.0),
        Signal::Voice,
        Signal::Kick,
    ] {
        let stream = Stream::new(signal, 130, 7);
        let bounds = Bounds::of(&stream);
        for early in [4, 7] {
            let added = trim(&stream, 12, early);
            bounds.assert_nothing_added(signal, &format!("{early} early"), added);
        }
    }
}

#[test]
fn a_stream_that_ran_dry_starts_again_without_a_click() {
    for signal in SIGNALS {
        let stream = Stream::new(signal, 130, 7);
        let bounds = Bounds::of(&stream);
        for age in [12, 16, 60] {
            let added = restart_from_held(&stream, age);
            // The 30 held back skip more than the decoder settles over, and after a kick that can leave a faint
            // sound in the silence at some ages, which a click measure hears. Its level is what must hold.
            if signal == Signal::Kick {
                let kept = bounds.keeps_level(&added);
                assert!(kept, "{signal:?}, dry at {age}: {added:.2?}");
            } else {
                bounds.assert_nothing_added(signal, &format!("dry at {age}"), added);
            }
        }
    }
}

/// Without the packets the decoder can only guess how the sound went on. It must not guess loud, and by the third packet
/// the rise is over: less than half the power is missing. A steady 440 Hz or 3 kHz it guesses right, and a kick it can
/// still play into the silence after it, so neither is held here.
#[test]
fn packets_that_never_came_are_followed_by_no_burst() {
    const HALF_POWER_DB: f64 = -3.0;
    for signal in [Signal::Tone(880.0), Signal::Music, Signal::Voice] {
        let stream = Stream::new(signal, 190, 7);
        let bounds = Bounds::of(&stream);
        for age in (12..130).step_by(6) {
            let lost = Lost::from(&stream, age);
            let what = format!("{signal:?}, 20 lost from {age}");
            let burst = lost.burst();
            assert!(burst <= bounds.0.peak, "{what}: {burst:.2} times the peak");
            if signal != Signal::Tone(880.0) {
                let later = lost.third_packet_on().quieter_db;
                assert!(later >= HALF_POWER_DB, "{what}: {later:.1} dB later on");
            }
        }
    }
}

/// Only these two tell a decoder that was not reset: a voice clicks, and 3 kHz plays at 1.8 times its level.
#[test]
fn a_new_encoder_under_the_same_key_starts_clean() {
    for signal in [Signal::Tone(3_000.0), Signal::Voice] {
        let stream = Stream::new(signal, 90, 7);
        let next = Stream::new(signal, 60, 1 << 30);
        let bounds = Bounds::of(&stream);
        for age in [12, 16, 60] {
            let added = new_encoder(&stream, age, &next);
            bounds.assert_nothing_added(signal, &format!("new encoder at {age}"), added);
        }
    }
}

/// Holds a run of joins to `bounds`. Only a voice may leave a trace, at one join in twelve and never over the level: one in
/// 19 did of 939, and no longer wait changes that, since two decoders of hybrid packets never agree to the last bit.
fn assert_clean_joins(signal: Signal, bounds: &Bounds, joins: &[(usize, Added)]) {
    let allowed = match signal {
        Signal::Voice => joins.len() / 12,
        _ => 0,
    };
    let traces: Vec<_> = (joins.iter())
        .filter(|(_, a)| !bounds.keeps_level(a) || !bounds.has_no_click(a))
        .collect();
    let over = joins.iter().find(|(_, a)| a.peak > bounds.0.peak);
    assert!(
        over.is_none() && traces.len() <= allowed,
        "{signal:?}: {} of {} joins are not clean, and the first over the level is {over:.2?}: {traces:.2?}, at most {:.2?}",
        traces.len(),
        joins.len(),
        bounds.0
    );
}

/// Ages from a stream's second packet to past the point where every signal but the voice is out of hybrid mode.
fn ages() -> impl Iterator<Item = usize> {
    (1..190).step_by(7)
}

#[test]
fn a_listener_who_joins_mid_stream_hears_a_clean_start() {
    for signal in SIGNALS {
        // A voice may leave a trace now and then, so it takes more joins to tell how often.
        let ages: Vec<usize> = if signal == Signal::Voice {
            (1..640).step_by(4).collect()
        } else {
            ages().collect()
        };
        let stream = Stream::sent(&signal.mono((ages[ages.len() - 1] + 45) * FRAME_SAMPLES));
        let joins = ages.iter().map(|&n| (n, join_mid_stream(&stream, n)));
        let joins: Vec<_> = joins.collect();
        assert_clean_joins(signal, &Bounds::of(&stream), &joins);
    }
}

/// Every packet more is 20 ms in which a listener who joins hears nothing.
#[test]
fn a_join_waits_as_long_as_the_mode_of_the_stream_needs() {
    for (signal, wait) in [
        (Signal::Music, JOIN_PACKETS),
        (Signal::Voice, JOIN_PACKETS_VOICE),
    ] {
        let stream = Stream::sent(&signal.mono(160 * FRAME_SAMPLES));
        let arrivals = stream.packets[100..].iter().enumerate();
        let heard = join(arrivals.map(|(k, p)| (on_time(k), p)), 60, |_, _| ());
        assert_eq!(heard.waited(), wait, "{signal:?}");
    }
}

/// The decoder makes something up for a packet that never came, and that puts it in step with nothing.
#[test]
fn a_join_that_loses_a_packet_waits_for_one_more() {
    for signal in [Signal::Music, Signal::Kick] {
        let stream = Stream::sent(&signal.mono(225 * FRAME_SAMPLES));
        let joins = (60..190).step_by(7);
        let joins: Vec<_> = joins.map(|n| (n, join_with_a_loss(&stream, n))).collect();
        assert_clean_joins(signal, &Bounds::of(&stream), &joins);
    }
}

/// The rise of 40 ms after a gap hides what a join adds to most signals. These show it.
#[test]
fn a_stream_back_after_a_long_outage_starts_clean() {
    let sent = |signal: Signal| Stream::sent(&signal.mono(300 * FRAME_SAMPLES));
    let (low, high) = (Signal::Tone(880.0), Signal::Tone(3_000.0));
    for (signal, stream) in [
        (low, Stream::new(low, 300, 7)),
        (high, Stream::new(high, 300, 7)),
        (low, sent(low)),
        (Signal::Music, sent(Signal::Music)),
    ] {
        // It can only run dry once it sounds.
        let joins = ages().step_by(3).map(|n| n + TARGET + 2);
        let joins: Vec<_> = joins.map(|n| (n, back_after_outage(&stream, n))).collect();
        assert_clean_joins(signal, &Bounds::of(&stream), &joins);
    }
}

#[test]
fn a_hand_over_to_a_running_stream_is_clean() {
    let old = Stream::sent(&Signal::Tone(440.0).mono(80 * FRAME_SAMPLES));
    for signal in [Signal::Music, Signal::Voice, Signal::Kick] {
        let next = Stream::sent(&signal.mono(225 * FRAME_SAMPLES));
        let joins: Vec<_> = ages().map(|n| (n, hand_over(&old, &next, n))).collect();
        assert_clean_joins(signal, &Bounds::of(&next), &joins);
    }
}

/// A join could be clean sooner if the encoder coded voice packets alone, or a voice in CELT, but neither carries FEC. Of
/// 285 losses 15 changed the level with it, 60 with every third packet alone, and 105 in CELT.
#[test]
fn a_lost_packet_of_a_voice_is_made_good_by_the_next() {
    let stream = Stream::sent(&Signal::Voice.mono(330 * FRAME_SAMPLES));
    let bounds = Bounds::of(&stream);
    let losses: Vec<_> = (12..297)
        .step_by(4)
        .map(|k| (k, lose_one(&stream, k)))
        .collect();
    let heard = losses.iter().filter(|(_, a)| !bounds.keeps_level(a));
    let heard: Vec<_> = heard.collect();
    assert!(
        10 * heard.len() <= losses.len(),
        "{} of {} lost packets change the level: {heard:.2?}",
        heard.len(),
        losses.len()
    );
}

/// What an owner's encoder coded before a track: nothing, or another track.
const BEFORE: [Option<Signal>; 3] = [None, Some(Signal::Music), Some(Signal::Voice)];

/// The host forwards nothing to a listener until its subscription comes, and a listener learns of the track with everyone
/// else, so it misses the first packets.
#[test]
fn a_track_opens_whole_and_clean_for_a_listener_who_misses_some_of_the_silence() {
    for before in BEFORE {
        for signal in SIGNALS {
            let opening = Opening::new(before, signal);
            let bounds = Bounds::of(&opening.stream);
            for missed in 0..LEAD {
                let what = format!("after {before:?}, {missed} missed");
                let (added, lost) = opening.heard_from(missed);
                let most = missed.saturating_sub(MAY_MISS);
                assert!(lost <= most, "{signal:?}, {what}: {lost} packets unheard");
                bounds.assert_nothing_added(signal, &what, added);
            }
        }
    }
}

/// Music and a voice by turns, so the encoder changes its mode, as `Sender` codes it and as senders did before #372.
fn by_turns() -> [Stream; 2] {
    let mut mono = Vec::new();
    for turn in 0..4 {
        for (signal, frames) in [
            (Signal::Music, 90 + 7 * turn),
            (Signal::Voice, 100 + 5 * turn),
            (Signal::Kick, 80),
            (Signal::Voice, 60),
        ] {
            mono.extend(signal.mono(frames * FRAME_SAMPLES));
        }
    }
    [Stream::sent(&mono), Stream::coded_before_372(&mono, 7)]
}

/// The first packets of each run of one mode, but for those too near the ends to judge.
fn mode_changes(stream: &Stream) -> Vec<usize> {
    let celt = |k: usize| stream.packets[k].1[0] >> 3 >= 16;
    (20..stream.packets.len() - 45)
        .filter(|&k| celt(k) != celt(k - 1))
        .collect()
}

/// libopus starts the half of the decoder that a new mode uses over at the change, as the encoder did.
#[test]
fn a_join_is_over_where_the_mode_changes() {
    for (stream, sender) in by_turns().iter().zip(["this", "an older"]) {
        let (bounds, changes) = (Bounds::of(stream), mode_changes(stream));
        assert!(changes.len() > 10, "{changes:?}");
        for change in changes {
            for before in 1..JOIN_PACKETS {
                let arrivals = stream.packets[change - before..].iter().enumerate();
                let heard = join(arrivals.map(|(k, p)| (on_time(k), p)), 80, |_, _| ());
                let what = format!("{sender} sender, {before} before the change at {change}");
                assert_eq!(heard.waited(), before, "{what}");
                let added = heard.judge_last_start(stream.from(change), FADE);
                bounds.assert_nothing_added(Signal::Voice, &what, added);
            }
        }
    }
}

/// The decoder starts over only at a change it hears. With the packet that brings a voice lost, and the next, a
/// join that ended there came out 9.8 dB over the click bound.
#[test]
fn a_change_of_mode_with_lost_packets_in_it_ends_no_join() {
    const LOST: usize = 2;
    for (stream, sender) in by_turns().iter().zip(["this", "an older"]) {
        let bounds = Bounds::of(stream);
        let celt = |k: usize| stream.packets[k].1[0] >> 3 >= 16;
        let to_voice = mode_changes(stream).into_iter().filter(|&k| !celt(k));
        for change in to_voice {
            let arrivals = (stream.packets[change - 1..].iter().enumerate())
                .filter(|(k, _)| !(1..=LOST).contains(k))
                .map(|(k, p)| (on_time(k), p));
            let heard = join(arrivals, 110, |_, _| ());
            // The packet ahead of the change and the voice packets after the lost ones make up the wait.
            let first = change + LOST + JOIN_PACKETS_VOICE - 1;
            let added = best((0..=1).map(|n| heard.judge_last_start(stream.from(first + n), FADE)));
            let what = format!("{sender} sender, change at {change}");
            bounds.assert_nothing_added(Signal::Voice, &what, added);
        }
    }
}

/// `cargo test -p mosh-audio --test skips -- --ignored --nocapture`
#[test]
#[ignore]
fn report() {
    for signal in SIGNALS {
        let stream = Stream::new(signal, 240, 7);
        let next = Stream::new(signal, 80, 1 << 30);
        let bounds = Bounds::of(&stream);
        println!("{signal:?}, p95 and worst of n runs");
        println!("  nothing skipped  {:.2?}", nothing_skipped(&stream));
        println!("  bounds           {:.2?}", bounds.0);
        let show = |what: &str, cases: Vec<Added>| {
            let p95 = |figure: fn(&Added) -> f64| {
                let mut all: Vec<f64> = cases.iter().map(figure).collect();
                all.sort_by(f64::total_cmp);
                (all[(all.len() - 1) * 95 / 100], all[all.len() - 1])
            };
            let ((peak, peak_max), (click, click_max)) = (p95(|a| a.peak), p95(|a| a.click_db));
            let ((up, up_max), (down, down_max)) = (p95(|a| a.louder_db), p95(|a| -a.quieter_db));
            let clicks = cases.iter().filter(|a| !bounds.has_no_click(a)).count();
            let levels = cases.iter().filter(|a| !bounds.keeps_level(a)).count();
            println!(
                "  {what:24} n {:3}  peak {peak:5.2} {peak_max:5.2}  click {click:5.1} {click_max:5.1} dB  \
                 louder {up:4.1} {up_max:4.1} dB  quieter {down:4.1} {down_max:4.1} dB  \
                 past the bounds: click {clicks}, level {levels}",
                cases.len()
            )
        };
        let sweep = |ages: Range<usize>, case: &dyn Fn(usize, usize) -> Added| -> Vec<Added> {
            ages.flat_map(|age| SKIPS.map(|k| case(age, k))).collect()
        };
        let each = |case: &dyn Fn(usize) -> Added| (12..120).step_by(4).map(case).collect();
        let sounding = |age, k| skip_while_it_sounds(&stream, age, k);
        let silent = |age, k| skip_before_it_sounds(&stream, age, k);
        show("skip, sounding", sweep(10..61, &sounding));
        show("  20 packets", each(&|age| sounding(age, LONG_SKIP)));
        show("skip, before it sounds", sweep(1..TARGET, &silent));
        let long = (1..TARGET).map(|age| silent(age, LONG_SKIP));
        show("  20 packets", long.collect());
        show("  behind old audio", vec![skip_behind_old_audio(&stream)]);
        show("trim, 4 early", vec![trim(&stream, 12, 4)]);
        show("trim, 7 early", vec![trim(&stream, 12, 7)]);
        let held = |age| restart_from_held(&stream, age);
        show("dry, 30 held back", each(&held));
        let lost: Vec<Lost> = (12..130)
            .step_by(2)
            .map(|age| Lost::from(&stream, age))
            .collect();
        show("dry, 20 lost", lost.iter().map(Lost::start).collect());
        show(
            "  from the third packet",
            lost.iter().map(Lost::third_packet_on).collect(),
        );
        let burst = lost.iter().map(Lost::burst).fold(0.0, f64::max);
        println!("  burst {burst:.2} times the peak");
        show("new encoder", each(&|age| new_encoder(&stream, age, &next)));
        show(
            "joins an older sender",
            each(&|age| join_mid_stream(&stream, age)),
        );
        let sent = Stream::sent(&signal.mono(240 * FRAME_SAMPLES));
        println!("  bounds, this sender {:.2?}", Bounds::of(&sent).0);
        let old = Stream::sent(&Signal::Tone(440.0).mono(80 * FRAME_SAMPLES));
        show("one lost packet", each(&|n| lose_one(&sent, n)));
        show("joins mid-stream", each(&|n| join_mid_stream(&sent, n)));
        for before in BEFORE {
            let opening = Opening::new(before, signal);
            let lost: Vec<_> = (0..=LEAD).map(|n| opening.heard_from(n).1).collect();
            println!(
                "  after {before:?}, packets of a track lost to who misses 0, 1, ... {LEAD}: {lost:?}"
            );
            let opens = (0..=MAY_MISS).map(|n| opening.heard_from(n).0);
            show("opens a track", opens.collect());
        }
        show("hand-over", each(&|n| hand_over(&old, &sent, n)));
        show(
            "back after an outage",
            each(&|n| back_after_outage(&sent, n)),
        );
        let long = Stream::new(signal, 600, 7);
        show("target to 160 ms", vec![slide(&long, 160)]);
        show("target to 240 ms", vec![slide(&long, 240)]);
    }
}
