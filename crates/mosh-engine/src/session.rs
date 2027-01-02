//! The glue between a [`Room`] and audio: sources in, received streams out.
//!
//! Threads own everything with a real-time clock (tone and capture senders, the WAV mixer, the
//! playback device). Two tasks do the rest: one reads audio from the room and hands it to the
//! output, one keeps the subscription set in step with the listen mode and the room state.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use mosh_audio::capture::{self, Capture, CaptureTarget};
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::control::Target;
use mosh_audio::levels::{Analyzer, BANDS, CarriedBeats, Levels, Meter, Reading};
use mosh_audio::log;
use mosh_audio::playback::{Playback, PlaybackHandle};
use mosh_audio::receive::{Measured, Mixer, SeatLevels, StreamStats};
use mosh_audio::send::Sender;
use mosh_audio::silencing::tap as silencing;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::latency::{self, Buffer};
use mosh_core::monitor::{Player, Status};
use mosh_core::room::{Intent, Reject, RoomState, SourceInfo};
use mosh_core::wire::{
    CHANNELS, FRAME_SAMPLES, MAX_SEAT_LEVEL, MAX_STAGE, MAX_SUBSCRIPTIONS, SAMPLE_RATE, valid_label,
};
use tokio::sync::{mpsc as tmpsc, watch};
use tokio::task::JoinHandle as TaskHandle;

use self::monitor::{Desk, Desks, LoopBack, OwnCopy, Wish};
pub use self::network::{Heard, NetworkNow};
use self::queue::{Naming, Queue, TrackFile};
pub use self::queue::{NotListed, QueuedDownload, TrackHold};
use crate::fetch::Fetched;
use crate::router::DropStats;
use crate::wav::WavWriter;
use crate::{AudioIn, Room};

mod monitor;
mod network;
mod queue;

/// A file the caller keeps, queued by [`Session::enqueue_kept`].
pub struct KeptTrack {
    pub path: PathBuf,
    /// A valid title, such as one the caller stored. None names it like a local file.
    pub title: Option<String>,
    pub duration_ms: Option<u32>,
    pub hold: Arc<dyn TrackHold>,
    /// The link a saved download came from, as [`crate::fetch::MediaUrl::origin`] gives it, so
    /// a favorite of its entry records the link as one of a fresh paste does. None for a local
    /// file.
    pub origin: Option<String>,
}

const CAPTURE_POLL: Duration = Duration::from_millis(10);
const MIX_BLOCK: Duration = Duration::from_millis(10);
/// The WAV header and the stats refresh this often.
const SYNC_EVERY_BLOCKS: u64 = 10;
const WAV_MAX_LAG: Duration = Duration::from_secs(5);
const SUBSCRIBE_RETRY: Duration = Duration::from_millis(100);
const PUBLISH_WAIT: Duration = Duration::from_secs(3);
const TONE_AMPLITUDE: f32 = 0.5;
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const CLOSE_POLL: Duration = Duration::from_millis(25);
/// A capture that hands over nothing for this many polls in a row is taken as silent, as a paused
/// app's often is, so the stage bars of my own share fall.
const DRY_POLLS: u32 = 5;

pub enum Output {
    /// An ID from `mosh_audio::playback::list_output_devices`, or the default device.
    Device(Option<String>),
    /// 16-bit stereo 48 kHz, rendered on a 10 ms clock, silence included.
    Wav(PathBuf),
    /// Plays nothing and subscribes to nothing, so the host forwards this member no audio.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listen {
    /// The room's stage, unless it is one of my live sources.
    Stage,
    Solo(StreamKey),
    /// Every published stream except my live sources.
    Mix,
}

pub enum SourceInput {
    Capture(CaptureTarget),
    Tone { hz: f32 },
}

#[derive(Debug, Clone, Default)]
pub struct SessionStats {
    pub streams: Vec<(StreamKey, StreamStats)>,
    pub device_underruns: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    /// Host router drops. All zero on a guest.
    pub drops: DropStats,
}

/// A published source that stopped for good: its capture died and it unpublished itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStopped {
    pub source: SourceId,
    pub reason: String,
}

/// The streams to subscribe to for `listen`, in `StreamKey` order. `Stage` is every seat. Of my own
/// streams, only my queue source.
pub fn subscription_set(listen: &Listen, state: &RoomState, me: MemberIdx) -> Vec<StreamKey> {
    let mut keys: Vec<StreamKey> = match listen {
        Listen::Stage => state.stage.iter().map(|seat| seat.key).collect(),
        Listen::Solo(k) => vec![*k],
        Listen::Mix => state
            .members
            .iter()
            .flat_map(|(&member, m)| {
                m.sources
                    .keys()
                    .map(move |&source| StreamKey { member, source })
            })
            .collect(),
    };
    keys.retain(|k| k.audible_to(me) && state.is_published(*k));
    keys.sort_unstable();
    keys.truncate(MAX_SUBSCRIPTIONS);
    keys
}

fn tone_ok(hz: f32) -> bool {
    (1.0..=21_845.0).contains(&hz)
}

/// The queue task sends on the queue source. A second sender would interleave its sequence
/// numbers, and its unpublish would cut the queue task's track.
fn not_queue(source: SourceId) -> Result<()> {
    ensure!(
        source != SourceId::QUEUE,
        "source {} is reserved for the queue",
        source.0
    );
    Ok(())
}

/// Stops its thread and waits for it when dropped.
struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn(name: &str, f: impl FnOnce(&AtomicBool) + Send + 'static) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            thread::Builder::new()
                .name(name.into())
                .spawn(move || f(&stop))?
        };
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }

    /// The thread has returned. Only a drop stops it, so a live `Worker` that is finished ran
    /// its work to the end.
    fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

struct AbortOnDrop(TaskHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

enum Cmd {
    Packet(StreamKey, u32, Vec<u8>),
    Subscribe(Vec<StreamKey>),
    Gain(StreamKey, f32),
    Target(StreamKey, usize),
    Analyze(Measured),
    /// Hangs the writer until the other end drops, as an output device can hang.
    #[cfg(test)]
    Hang(Receiver<()>),
}

/// Local volume per stream heard off stage. A seated stream plays at the stage gain instead.
/// The mixer resets a stream to gain 1 when it subscribes, so the session sends each stream's
/// gain again after every subscribe and every output switch. Lock order: a guard on the sink
/// watch first, then this.
type Gains = Arc<Mutex<HashMap<StreamKey, f32>>>;

/// The most a listener may turn the stage up: its own level for whatever holds the stage.
pub const MAX_STAGE_GAIN: f32 = 2.0;

/// How far [`Session::set_hear_with_room`] can move what this member hears, in ms.
pub const NUDGE_MS: std::ops::RangeInclusive<i16> = -100..=400;

/// A seated stream plays at its seat's level times this listener's stage gain, in every mode.
/// Outside Multi every seat is at `MAX_SEAT_LEVEL`, so that is the stage gain. A stream off stage
/// plays at its own gain, else the default.
fn gain_for(
    state: &RoomState,
    key: StreamKey,
    own: Option<f32>,
    default: f32,
    stage_gain: f32,
) -> f32 {
    match state.seat(key) {
        Some(seat) => f32::from(seat.level) / f32::from(MAX_SEAT_LEVEL) * stage_gain,
        None => own.unwrap_or(default),
    }
}

struct Arrived {
    at: Instant,
    cmd: Cmd,
}

type SharedStats = Arc<Mutex<Vec<(StreamKey, StreamStats)>>>;

/// Where received packets go.
enum Sink {
    None,
    Device {
        handle: PlaybackHandle,
        _worker: Worker,
    },
    Wav {
        tx: mpsc::Sender<Arrived>,
        stats: SharedStats,
        levels: Arc<SeatLevels>,
        rendered: Arc<AtomicU64>,
        _worker: Worker,
    },
}

impl Sink {
    /// `requested` is when the output was asked for. A WAV's clock starts there, so the time the
    /// file and its writer thread take to start is silence at the start of the file, not a shift
    /// of every block after it.
    fn open(output: Output, requested: Instant) -> Result<Sink> {
        match output {
            Output::None => Ok(Sink::None),
            Output::Device(device) => {
                // `Playback` may not be `Send`, so a thread creates it, owns it, and parks.
                let (tx, rx) = mpsc::channel();
                let worker = Worker::spawn("mosh-playback", move |stop| {
                    match Playback::start(device.as_deref()) {
                        Ok((playback, handle)) => {
                            let _ = tx.send(Ok(handle));
                            while !stop.load(Ordering::Relaxed) {
                                thread::park();
                            }
                            drop(playback);
                        }
                        Err(e) => {
                            let _ = tx.send(Err(anyhow!("{e}")));
                        }
                    }
                })?;
                let handle = rx.recv().context("playback thread died")??;
                Ok(Sink::Device {
                    handle,
                    _worker: worker,
                })
            }
            Output::Wav(path) => {
                let wav = WavWriter::create(&path)
                    .with_context(|| format!("create {}", path.display()))?;
                let mixer = Mixer::new(SAMPLE_RATE)?;
                let (levels, rendered) = (mixer.levels(), mixer.rendered());
                let (tx, rx) = mpsc::channel();
                let stats = SharedStats::default();
                let worker = {
                    let stats = stats.clone();
                    Worker::spawn("mosh-wav", move |stop| {
                        wav_loop(mixer, rx, wav, &stats, stop, requested)
                    })?
                };
                Ok(Sink::Wav {
                    tx,
                    stats,
                    levels,
                    rendered,
                    _worker: worker,
                })
            }
        }
    }

    fn plays(&self) -> bool {
        !matches!(self, Sink::None)
    }

    fn set_gain(&self, stream: StreamKey, gain: f32) {
        match self {
            Sink::None => {}
            Sink::Device { handle, .. } => handle.set_gain(stream, gain),
            Sink::Wav { tx, .. } => {
                let _ = tx.send(Arrived {
                    at: Instant::now(),
                    cmd: Cmd::Gain(stream, gain),
                });
            }
        }
    }

    fn set_target(&self, stream: StreamKey, frames: usize) {
        match self {
            Sink::None => {}
            Sink::Device { handle, .. } => handle.set_target(stream, frames),
            Sink::Wav { tx, .. } => {
                let _ = tx.send(Arrived {
                    at: Instant::now(),
                    cmd: Cmd::Target(stream, frames),
                });
            }
        }
    }

    fn packet(&self, stream: StreamKey, seq: u32, payload: Vec<u8>) {
        match self {
            Sink::None => {}
            Sink::Device { handle, .. } => handle.push_packet(stream, seq, payload),
            Sink::Wav { tx, .. } => {
                let _ = tx.send(Arrived {
                    at: Instant::now(),
                    cmd: Cmd::Packet(stream, seq, payload),
                });
            }
        }
    }

    fn subscribe(&self, keep: &[StreamKey]) {
        match self {
            Sink::None => {}
            Sink::Device { handle, .. } => handle.subscribe(keep),
            Sink::Wav { tx, .. } => {
                let _ = tx.send(Arrived {
                    at: Instant::now(),
                    cmd: Cmd::Subscribe(keep.to_vec()),
                });
            }
        }
    }

    /// Measures the band levels of `streams`, the seats on stage that this member hears, one per
    /// seat.
    fn analyze(&self, streams: Measured) {
        match self {
            Sink::None => {}
            Sink::Device { handle, .. } => handle.analyze(streams),
            Sink::Wav { tx, .. } => {
                let _ = tx.send(Arrived {
                    at: Instant::now(),
                    cmd: Cmd::Analyze(streams),
                });
            }
        }
    }

    fn levels(&self) -> [Reading; MAX_STAGE] {
        match self {
            Sink::None => [Reading::default(); MAX_STAGE],
            Sink::Device { handle, .. } => handle.levels(),
            Sink::Wav { levels, .. } => std::array::from_fn(|i| levels[i].load()),
        }
    }

    fn streams(&self) -> Vec<(StreamKey, StreamStats)> {
        match self {
            Sink::None => Vec::new(),
            Sink::Device { handle, .. } => handle.stats(),
            Sink::Wav { stats, .. } => stats.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    /// The blocks the output took so far, whatever they held.
    fn rendered(&self) -> u64 {
        match self {
            Sink::None => 0,
            Sink::Device { handle, .. } => handle.rendered(),
            Sink::Wav { rendered, .. } => rendered.load(Ordering::Relaxed),
        }
    }

    fn device_underruns(&self) -> u64 {
        match self {
            Sink::Device { handle, .. } => handle.device_underruns(),
            _ => 0,
        }
    }

    /// The delay of the output device. A WAV and no output have none.
    fn output_ms(&self) -> Option<f64> {
        match self {
            Sink::Device { handle, .. } => Some(handle.output_ms()),
            Sink::None | Sink::Wav { .. } => None,
        }
    }

    /// A buffer target of `target_ms` plus the output's own delay, and no stream's fill.
    fn natural_ms(&self, target_ms: u16) -> Option<f64> {
        self.plays()
            .then(|| f64::from(target_ms) + self.output_ms().unwrap_or(0.0))
    }

    /// How late this member hears the others, whose streams aim at `target_ms`. Its own copy of its
    /// share is not one of them.
    fn own_delay_ms(&self, target_ms: u16, hold: Duration) -> Option<u16> {
        let natural = self.natural_ms(target_ms)?;
        let over_target = self
            .streams()
            .iter()
            .filter(|(k, _)| *k != monitor::KEY)
            .map(|(_, s)| s.error_ms)
            .reduce(f64::max)
            .unwrap_or(0.0);
        let ms = natural + over_target + hold.as_secs_f64() * 1_000.0;
        Some(ms.round().clamp(0.0, f64::from(latency::MAX_MS)) as u16)
    }
}

/// Renders 10 ms blocks on a monotonic clock from `start`, so the file has real time in it,
/// silence included. Each block gets the commands that arrived by its time, so a thread that fell
/// behind renders the blocks it missed as an on-time thread would have, up to `WAV_MAX_LAG`. A
/// thread that is behind when it stops still renders the blocks already due, up to `WAV_MAX_LAG`
/// past the block it was at, so the file ends when the session stopped: a sleep can wake tens of
/// ms late (macOS CI, 2026-12-09).
fn wav_loop(
    mut mixer: Mixer,
    rx: Receiver<Arrived>,
    mut wav: WavWriter,
    stats: &SharedStats,
    stop: &AtomicBool,
    start: Instant,
) {
    let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
    let mut waiting = VecDeque::new();
    let mut n = 0u32;
    let finish = |wav: &mut WavWriter| {
        if let Err(e) = wav.sync() {
            eprintln!("mosh: writing the WAV failed: {e}");
        }
    };
    let mut stopped = None;
    loop {
        let due = start + MIX_BLOCK * n;
        if stopped.is_none() && stop.load(Ordering::Relaxed) {
            stopped = Some(Instant::now().min(due + WAV_MAX_LAG));
        }
        match stopped {
            None => thread::sleep(due.saturating_duration_since(Instant::now())),
            Some(end) if due > end => break,
            Some(_) => {}
        }
        waiting.extend(rx.try_iter());
        let cutoff = Instant::now()
            .checked_sub(WAV_MAX_LAG)
            .map_or(due, |old| due.max(old));
        let ready = waiting.iter().take_while(|a| a.at <= cutoff).count();
        for Arrived { cmd, .. } in waiting.drain(..ready) {
            match cmd {
                Cmd::Packet(k, seq, p) => mixer.push_packet(k, seq, p),
                Cmd::Subscribe(keep) => mixer.subscribe(&keep),
                Cmd::Gain(k, g) => mixer.set_gain(k, g),
                Cmd::Target(k, frames) => mixer.set_target(k, frames),
                Cmd::Analyze(streams) => mixer.analyze(streams),
                #[cfg(test)]
                Cmd::Hang(until) => drop(until.recv()),
            }
        }
        mixer.render(&mut block);
        wav.push(&block);
        n += 1;
        if u64::from(n) % SYNC_EVERY_BLOCKS == 0 {
            finish(&mut wav);
            *stats.lock().unwrap_or_else(|e| e.into_inner()) = mixer.stats();
        }
    }
    finish(&mut wav);
}

/// What a capture thread reads. A trait so tests can stop a capture without an audio device.
/// Dropping it gives a silenced player its sound back.
trait Feed: Send {
    fn read(&mut self, out: &mut Vec<f32>);
    fn is_running(&self) -> bool;
    /// Asks to silence the shared player at this machine's speakers, or to give it its sound back.
    /// Never waits: [`player`](Self::player) has the outcome.
    fn set_silenced(&mut self, on: bool);
    /// The player since the last request, and `None` until that one is answered, which takes 2 s
    /// at most. `Silenced` after a restore says that the restore failed.
    fn player(&self) -> Option<Player>;
    /// Whether a Discord screen share with audio is on, whatever was asked of the player. False
    /// where nothing can see one.
    fn discord_share(&self) -> bool {
        false
    }
}

impl Feed for Capture {
    fn read(&mut self, out: &mut Vec<f32>) {
        Capture::read(self, out);
    }
    fn is_running(&self) -> bool {
        Capture::is_running(self)
    }
    #[cfg(target_os = "linux")]
    fn set_silenced(&mut self, on: bool) {
        Capture::set_silenced(self, on);
    }
    #[cfg(target_os = "linux")]
    fn player(&self) -> Option<Player> {
        Some(match self.silence() {
            capture::Silence::Pending => return None,
            capture::Silence::On(_) | capture::Silence::Stuck => Player::Silenced,
            capture::Silence::Off(None) => Player::Audible,
            capture::Silence::Off(Some(why)) => Player::Refused(why),
        })
    }
    #[cfg(target_os = "linux")]
    fn discord_share(&self) -> bool {
        Capture::discord_share(self)
    }
    #[cfg(not(target_os = "linux"))]
    fn set_silenced(&mut self, _: bool) {}
    #[cfg(not(target_os = "linux"))]
    fn player(&self) -> Option<Player> {
        Some(Player::Refused("not on this system yet".into()))
    }
}

enum Running {
    Tone(f32),
    Feed(Box<dyn Feed>),
}

/// Who asks for the stage to be measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Measure {
    /// The page shows the stage bars.
    bars: bool,
    /// This member's alien can speak, and listens for sound cues.
    alien: bool,
}

impl Measure {
    /// Whether seat `i` is measured: every seat for the bars, and the first for the alien, which
    /// hears only that one.
    fn seat(self, i: usize) -> bool {
        self.bars || (self.alien && i == 0)
    }
}

/// The stage levels for my own live share, and whether anyone asks for them: the bars or the alien.
#[derive(Clone)]
struct OwnStage {
    levels: Arc<Levels>,
    measure: watch::Receiver<Measure>,
}

/// Measures a source of mine while it holds the stage and someone asks, for the stage bars and the
/// alien: I hear my own live audio from the app itself, not through the room, so no mixer measures
/// it. Runs on the source's thread, beside the encoder.
struct StageTap<'a> {
    room: &'a Room,
    state: watch::Receiver<RoomState>,
    source: SourceId,
    own: OwnStage,
    analyzer: Analyzer,
    /// The analyzer's count when this tap last added to my shared one.
    counted: u8,
    on: bool,
    dry: u32,
}

impl<'a> StageTap<'a> {
    fn new(room: &'a Room, source: SourceId, own: OwnStage) -> Self {
        Self {
            room,
            state: room.state(),
            source,
            own,
            analyzer: Analyzer::new(SAMPLE_RATE),
            counted: 0,
            on: false,
            dry: 0,
        }
    }

    /// Takes what one read returned, interleaved 48 kHz stereo, empty when nothing came.
    fn feed(&mut self, samples: &[f32]) {
        let mine = StreamKey {
            member: self.room.me(),
            source: self.source,
        };
        let asked = *self.own.measure.borrow();
        let measured = self
            .state
            .borrow()
            .stage
            .iter()
            .position(|s| s.key == mine)
            .is_some_and(|i| asked.seat(i));
        if !measured {
            self.leave();
            return;
        }
        self.on = true;
        if samples.is_empty() {
            self.dry = self.dry.saturating_add(1);
            if self.dry >= DRY_POLLS {
                let frames = SAMPLE_RATE as usize * CAPTURE_POLL.as_millis() as usize / 1000;
                self.analyzer.silence(frames);
            }
        } else {
            self.dry = 0;
            self.analyzer.push(samples);
        }
        self.own
            .levels
            .add(&self.analyzer.reading(), &mut self.counted);
    }

    /// The source left the stage or stopped, or no one asks: it no longer speaks for the bars.
    fn leave(&mut self) {
        if std::mem::take(&mut self.on) {
            // The count stays, so the bands fall to 0 and the count does not move.
            self.analyzer.reset();
            self.own
                .levels
                .add(&self.analyzer.reading(), &mut self.counted);
        }
    }
}

impl Drop for StageTap<'_> {
    fn drop(&mut self) {
        self.leave();
    }
}

fn run_source(
    room: &Room,
    source: SourceId,
    input: Running,
    sent: &AtomicU64,
    (own_stage, back): (OwnStage, LoopBack),
    stopped: &tmpsc::UnboundedSender<SourceStopped>,
    stop: &AtomicBool,
) {
    let mut tap = StageTap::new(room, source, own_stage);
    let mut sender = Sender::new(rand::random());
    let mut emit = |seq: u32, payload: &[u8]| {
        room.send_audio(source, seq, payload);
        back.packet(seq, payload);
        sent.fetch_add(1, Ordering::Relaxed);
    };
    let start = Instant::now();
    match input {
        Running::Tone(hz) => {
            let mut frame = vec![0.0; FRAME_LEN];
            for n in 0u32.. {
                thread::sleep(
                    (start + Duration::from_millis(20) * n)
                        .saturating_duration_since(Instant::now()),
                );
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let first = u64::from(n) * FRAME_SAMPLES as u64;
                for (i, pair) in frame.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
                    // The phase comes from the sample index, so it never accumulates error.
                    let cycles = ((first + i as u64) as f64 * f64::from(hz)
                        / f64::from(SAMPLE_RATE))
                    .fract();
                    pair.fill((cycles * std::f64::consts::TAU).sin() as f32 * TONE_AMPLITUDE);
                }
                tap.feed(&frame);
                sender.push(&frame, &mut emit);
                back.serve(None);
            }
        }
        Running::Feed(mut cap) => {
            let mut samples = Vec::new();
            cap.read(&mut samples); // audio from before the stream was listed is stale
            samples.clear();
            for n in 1u32.. {
                thread::sleep((start + CAPTURE_POLL * n).saturating_duration_since(Instant::now()));
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if !cap.is_running() {
                    log::note("capture", || {
                        format!("source {}: the capture stopped", source.0)
                    });
                    // It reads nothing more, and a listed source would hold the stage in silence.
                    room.intent(Intent::Unpublish(source));
                    // Its player may still be silent then, and only the person can end that.
                    let reason = if silencing::stuck() {
                        silencing::NOT_ANSWERING
                    } else {
                        "the capture stopped"
                    };
                    let _ = stopped.send(SourceStopped {
                        source,
                        reason: reason.into(),
                    });
                    return;
                }
                cap.read(&mut samples);
                tap.feed(&samples);
                sender.push(&samples, &mut emit);
                samples.clear();
                back.serve(Some(&mut *cap));
            }
        }
    }
}

pub struct Session {
    room: Arc<Room>,
    sink: watch::Sender<Arc<Sink>>,
    gains: Gains,
    /// The gain of a stream that has none in `gains`.
    default_gain: watch::Sender<f32>,
    stage_gain: watch::Sender<f32>,
    gain_set: watch::Sender<()>,
    listen: watch::Sender<Listen>,
    /// Async, so `publish` holds it while it waits for the host and source changes stay in order.
    sources: tokio::sync::Mutex<HashMap<SourceId, Worker>>,
    stopped_tx: tmpsc::UnboundedSender<SourceStopped>,
    stopped: tokio::sync::Mutex<tmpsc::UnboundedReceiver<SourceStopped>>,
    sent: Arc<AtomicU64>,
    received: Arc<AtomicU64>,
    /// The band levels of my own live source while it holds the stage, from its `StageTap`.
    own_stage: Arc<Levels>,
    /// The beat count [`Session::stage_levels`] gives, kept as one count while the stage moves
    /// between my share's tap and the mixer ([`CarriedBeats::to_bits`]).
    stage_beats: AtomicU32,
    /// Whether anyone shows the stage bars or listens for the alien. Nothing is measured while no
    /// one does.
    measure: watch::Sender<Measure>,
    hold: watch::Sender<Duration>,
    wish: watch::Sender<Wish>,
    copy: watch::Receiver<Option<OwnCopy>>,
    hear_with_room: watch::Receiver<Status>,
    network_now: watch::Receiver<NetworkNow>,
    desks: Desks,
    tasks: [AbortOnDrop; 5],
    queue: Queue,
}

/// Joins a thread-backed value without holding up a tokio worker.
async fn retire<T: Send + 'static>(v: T) {
    let _ = tokio::task::spawn_blocking(move || drop(v)).await;
}

impl Session {
    /// Must run inside a tokio runtime. Opens the output on a blocking thread. Listens to the
    /// stage until [`Session::listen`] says otherwise.
    pub async fn start(room: Room, output: Output) -> Result<Session> {
        let requested = Instant::now();
        let room = Arc::new(room);
        let sink = tokio::task::spawn_blocking(move || Sink::open(output, requested))
            .await
            .context("the audio thread died")??;
        let (sink, sink_rx) = watch::channel(Arc::new(sink));
        let gains = Gains::default();
        let (default_gain, default_rx) = watch::channel(1.0);
        let (stage_gain, stage_rx) = watch::channel(1.0);
        let (gain_set, gain_set_rx) = watch::channel(());
        let (listen, listen_rx) = watch::channel(Listen::Stage);
        let (measure, measure_rx) = watch::channel(Measure::default());
        let received = Arc::new(AtomicU64::new(0));
        let sent = Arc::<AtomicU64>::default();
        let own_ms = Arc::<AtomicU16>::default();
        let queue = Queue::start(room.clone(), sent.clone(), own_ms.clone());
        let (wish, wish_rx) = watch::channel(Wish::default());
        let (copy_tx, copy) = watch::channel(None);
        let (status_tx, hear_with_room) = watch::channel(Status::Idle);
        let desks = Desks::default();
        let monitor = tokio::spawn(monitor::run(
            room.clone(),
            sink_rx.clone(),
            desks.clone(),
            wish_rx,
            copy_tx,
            status_tx,
        ));
        let follow = tokio::spawn(follow(
            room.clone(),
            listen_rx,
            sink_rx.clone(),
            gains.clone(),
            Tuning {
                default: default_rx,
                stage: stage_rx,
                gain_set: gain_set_rx,
                wish: wish.subscribe(),
            },
            measure_rx,
            copy.clone(),
        ));
        let (hold, hold_rx) = watch::channel(Duration::ZERO);
        let report = tokio::spawn(report_own_delay(
            room.clone(),
            sink_rx.clone(),
            hold_rx.clone(),
            wish.subscribe(),
            copy.clone(),
            own_ms,
        ));
        let (network_tx, network_now) = watch::channel(NetworkNow::default());
        let network = tokio::spawn(network::run(
            room.clone(),
            sink_rx.clone(),
            copy.clone(),
            network_tx,
        ));
        let receive = tokio::spawn(receive(room.clone(), sink_rx, received.clone(), hold_rx));
        let (stopped_tx, stopped) = tmpsc::unbounded_channel();
        Ok(Session {
            room,
            sink,
            gains,
            default_gain,
            stage_gain,
            gain_set,
            listen,
            sources: Default::default(),
            stopped_tx,
            stopped: stopped.into(),
            sent,
            received,
            own_stage: Arc::default(),
            stage_beats: AtomicU32::new(CarriedBeats::START.to_bits()),
            measure,
            hold,
            wish,
            copy,
            hear_with_room,
            network_now,
            desks,
            tasks: [
                AbortOnDrop(follow),
                AbortOnDrop(receive),
                AbortOnDrop(report),
                AbortOnDrop(monitor),
                AbortOnDrop(network),
            ],
            queue,
        })
    }

    /// Announces the source and waits until the host lists it, so the first frames are not dropped
    /// as unpublished, then streams `input` from its own thread. Publishing a source that already
    /// runs replaces it. Fails, and unpublishes the source again, when the host has not listed it
    /// within 3 s. Refuses the queue source.
    pub async fn publish(
        &self,
        source: SourceId,
        info: SourceInfo,
        input: SourceInput,
    ) -> Result<()> {
        not_queue(source)?;
        // A guest that sends a label the host cannot decode is dropped for breaking the protocol.
        ensure!(
            valid_label(&info.label),
            "a source label must be 1 to 64 characters, with no control or bidi override characters"
        );
        let running = match input {
            SourceInput::Tone { hz } => {
                ensure!(
                    tone_ok(hz),
                    "tone must be between 1 Hz and 21845 Hz, not {hz}"
                );
                Running::Tone(hz)
            }
            SourceInput::Capture(target) => {
                let what = match Target::of(&target) {
                    Some(apps) => apps.for_log(),
                    None => format!("{target:?}"),
                };
                let cap = tokio::task::spawn_blocking(move || capture::open(target))
                    .await
                    .context("the capture thread died")
                    .and_then(|opened| Ok(opened?));
                log::fresh();
                log::note("capture", || match &cap {
                    Ok(_) => format!("source {}: opened {what}", source.0),
                    Err(e) => format!("source {}: {what} did not open: {e:#}", source.0),
                });
                Running::Feed(Box::new(cap?))
            }
        };
        self.publish_running(source, info, running).await
    }

    async fn publish_running(
        &self,
        source: SourceId,
        info: SourceInfo,
        running: Running,
    ) -> Result<()> {
        let mut sources = self.sources.lock().await;
        retire(sources.remove(&source)).await;
        self.room.intent(Intent::Publish(source, info));
        let mut state = self.room.state();
        // Under this member's index as each snapshot finds it: a member that rejoins can come back
        // under another, and the room restates the source to the new host there. The room stores
        // a new index before the snapshot that names it.
        let room = &self.room;
        let listed = tokio::time::timeout(
            PUBLISH_WAIT,
            state.wait_for(|s| {
                s.is_published(StreamKey {
                    member: room.me(),
                    source,
                })
            }),
        );
        if let Ok(r) = listed.await {
            r.map_err(|_| anyhow!("the room closed"))?;
        } else {
            // A host that lists it late must not keep a source that never sends.
            self.room.intent(Intent::Unpublish(source));
            retire(running).await;
            bail!(
                "the host did not list source {} within {} s",
                source.0,
                PUBLISH_WAIT.as_secs()
            );
        }
        let own_stage = OwnStage {
            levels: self.own_stage.clone(),
            measure: self.measure.subscribe(),
        };
        let desk = Desk::open(&self.desks, source);
        let back = LoopBack::new(desk.clone(), self.copy.clone(), self.sink.subscribe());
        let (room, sent, stopped) = (
            self.room.clone(),
            self.sent.clone(),
            self.stopped_tx.clone(),
        );
        let worker = Worker::spawn("mosh-source", move |stop| {
            let ears = (own_stage, back);
            run_source(&room, source, running, &sent, ears, &stopped, stop);
            // The capture has dropped, so the player is audible: only now is the share gone.
            drop(desk);
        })?;
        sources.insert(source, worker);
        Ok(())
    }

    /// Refuses the queue source.
    pub async fn unpublish(&self, source: SourceId) -> Result<()> {
        not_queue(source)?;
        let mut sources = self.sources.lock().await;
        retire(sources.remove(&source)).await;
        self.room.intent(Intent::Unpublish(source));
        Ok(())
    }

    /// Queues a local file: opens it off the async threads, sends its title and length to the
    /// room, and returns once the host lists the entry. The path never leaves this machine. In
    /// Queue mode the file plays when the entry reaches the head of the queue. Fails with
    /// [`NotListed`] when the host does not list the entry in time.
    pub async fn enqueue(&self, path: impl Into<PathBuf>) -> Result<()> {
        let path = path.into();
        let naming = Naming {
            what: path.display().to_string(),
            title: None,
            fallback: None,
            duration_ms: None,
        };
        self.queue
            .enqueue(&self.room, TrackFile::local(path), naming)
            .await
            .map(drop)
    }

    /// Moves my track on the stage to `at_ms`, in the room's time as its progress shows it, so at
    /// its speed. Every listener hears it from there, and the room's progress follows. Only the
    /// owner can: the file is on this machine. Fails when none of my tracks plays now.
    pub fn seek_queue(&self, at_ms: u32) -> Result<()> {
        let me = self.room.me();
        let mine = self.room.state().borrow().playing_track(me).is_some();
        anyhow::ensure!(mine, "no track of yours is playing");
        self.queue.seek(at_ms);
        Ok(())
    }

    /// Queues a track that [`crate::fetch::fetch`] downloaded, like a local file. Its title is
    /// yt-dlp's, else the file's tag, else the URL's file name. The URL never leaves this
    /// machine, and the temporary file is deleted once the entry leaves the queue. Returns the
    /// title the entry was queued under.
    pub async fn enqueue_fetched(&self, fetched: Fetched) -> Result<String> {
        let undecodable = fetched.undecodable();
        let naming = Naming {
            what: fetched.fallback_title.clone(),
            title: fetched.title,
            fallback: Some(fetched.fallback_title),
            duration_ms: fetched.duration_ms,
        };
        let file = TrackFile::temporary(
            fetched.file,
            fetched.ext,
            Some(fetched.origin),
            fetched.artist,
        );
        match self.queue.enqueue(&self.room, file, naming).await {
            // The file did not open, and its format says why. A refusal from the room says it
            // itself.
            Err(e) if undecodable && !e.is::<Reject>() && !e.is::<NotListed>() => {
                bail!("the site gave WebM or Opus audio, which AudioMosh cannot play yet")
            }
            queued => queued,
        }
    }

    /// The link my queue entry `id` was downloaded from, while it is queued. Only this machine
    /// knows it: the room has the title alone. None for a local file or another member's entry.
    pub fn entry_origin(&self, id: u32) -> Option<String> {
        self.queue.origin(id)
    }

    /// My queue entry `id`'s download, so the caller can keep a copy of the file. Some only for
    /// my own entry whose file has a link: a temporary download, or a saved one queued by
    /// [`Session::enqueue_kept`] with its origin. None for a local file, a kept file with no
    /// origin, another member's entry, and an entry that has left the queue. A temporary file
    /// stays until the returned value drops too.
    pub fn queued_download(&self, id: u32) -> Option<QueuedDownload> {
        let file = self.queue.download(id)?;
        let state = self.room.state();
        let entry = state
            .borrow()
            .queue
            .iter()
            .find(|e| e.id == id && e.owner == self.room.me())
            .map(|e| (e.title.clone(), e.duration_ms))?;
        Some(QueuedDownload::new(file, entry.0, entry.1))
    }

    /// Queues a file the caller keeps, such as a library entry, like a local file but under
    /// `track.title` when it has one. `track.hold` lives as long as the entry and its playback,
    /// and hears when the file starts to play. Returns the title the entry was queued under.
    pub async fn enqueue_kept(&self, track: KeptTrack) -> Result<String> {
        let what = track.title.clone().unwrap_or_else(|| {
            track
                .path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        });
        let naming = Naming {
            what,
            title: track.title,
            fallback: None,
            duration_ms: track.duration_ms,
        };
        let file = TrackFile::held(track.path, track.hold, track.origin);
        self.queue.enqueue(&self.room, file, naming).await
    }

    /// Resolves when a published source stops for good: its capture died and the source
    /// unpublished itself. One caller at a time.
    pub async fn next_stopped(&self) -> SourceStopped {
        // `stopped_tx` lives as long as the session, so the channel never closes.
        self.stopped
            .lock()
            .await
            .recv()
            .await
            .expect("the session holds a sender")
    }

    pub fn listen(&self, listen: Listen) {
        self.listen.send_replace(listen);
    }

    pub fn listening(&self) -> Listen {
        self.listen.borrow().clone()
    }

    /// Sets the volume of every stream heard off stage that has none of its own from
    /// [`Session::set_gain`], now and when it is heard later. A seated stream plays at the stage
    /// gain instead. 1 until set. Set it right after [`Session::start`]: a stream is heard only
    /// after the playout delay, so it never plays at the old default.
    pub fn set_default_gain(&self, gain: f32) {
        self.default_gain.send_replace(gain);
    }

    /// Sets the local volume of `stream` while it is heard off stage, as [`Listen::Solo`] and
    /// [`Listen::Mix`] hear it. It takes effect when the stream is heard, and stays across
    /// subscription changes and output switches until the stream is unpublished. A seated stream
    /// plays at the stage gain instead (see [`Session::set_stage_gain`]): the gain is kept and
    /// plays again once the stream leaves the stage.
    pub fn set_gain(&self, stream: StreamKey, gain: f32) {
        self.gains
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(stream, gain);
        self.gain_set.send_replace(());
    }

    /// Sets this listener's own level for the stage, 0 to [`MAX_STAGE_GAIN`] (a `NaN` changes
    /// nothing). A seated stream plays at its seat's level times this, in every mode, so the level
    /// holds when the stage changes owner. Outside Multi every seat is at full level. Local: it
    /// never goes on the wire. 1 until set. Set it right after [`Session::start`]: a stream is
    /// heard only after the playout delay, so it never plays at the old level.
    pub fn set_stage_gain(&self, gain: f32) {
        if !gain.is_nan() {
            self.stage_gain
                .send_replace(gain.clamp(0.0, MAX_STAGE_GAIN));
        }
    }

    /// This listener's level for the stage, from [`Session::set_stage_gain`].
    pub fn stage_gain(&self) -> f32 {
        *self.stage_gain.borrow()
    }

    /// Holds each received packet back by `hold` before it plays, as a slow network would. A test
    /// lever: the own delay this member reports to the host grows by `hold`, so the figure stays
    /// true. Zero until set; a change takes effect on the packets that arrive after it.
    pub fn set_hold(&self, hold: Duration) {
        self.hold.send_replace(hold);
    }

    /// While `on` and an app share of mine is on stage, I hear AudioMosh's own copy of it, as late
    /// as the middle friend does, and the shared player is silent at my speakers. `nudge_ms`, held
    /// to [`NUDGE_MS`], moves it later or earlier. While no copy plays, `on` or not, a `nudge_ms`
    /// over 0 moves the others' streams on stage later instead. Local: nothing goes to the room.
    /// Off until set. [`Session::hear_with_room`] says how it goes.
    pub fn set_hear_with_room(&self, on: bool, nudge_ms: i16) {
        let nudge_ms = nudge_ms.clamp(*NUDGE_MS.start(), *NUDGE_MS.end());
        self.wish.send_modify(|w| {
            w.on = on;
            w.nudge_ms = nudge_ms;
        });
    }

    /// Sets how much of every stream I hear is buffered before it plays. A stream that sounds
    /// slews to it, 5 ms a second. `Balanced` until set.
    pub fn set_buffer(&self, buffer: Buffer) {
        self.wish.send_modify(|w| w.buffer = buffer);
    }

    /// Whether I hear my share with the room, and why not.
    pub fn hear_with_room(&self) -> watch::Receiver<Status> {
        self.hear_with_room.clone()
    }

    /// The round trip to the host, and what the stream I hear and my output do, read once a second.
    pub fn network_now(&self) -> watch::Receiver<NetworkNow> {
        self.network_now.clone()
    }

    /// Whether the sink, and not my share's tap, holds what I hear of `stream`.
    fn sink_plays(&self, stream: StreamKey) -> bool {
        stream.audible_to(self.room.me())
            || (matches!(*self.hear_with_room.borrow(), Status::On { .. })
                && self
                    .copy
                    .borrow()
                    .is_some_and(|c| c.source == stream.source))
    }

    /// Switches where received audio plays while the session runs. The new output opens on a
    /// blocking thread before the old one closes, so a failure leaves the old one playing.
    pub async fn set_output(&self, output: Output) -> Result<()> {
        let requested = Instant::now();
        let sink = tokio::task::spawn_blocking(move || Sink::open(output, requested))
            .await
            .context("the audio thread died")??;
        // `follow` subscribes the new sink and sends it the gains.
        let old = self.sink.send_replace(Arc::new(sink));
        retire(old).await;
        Ok(())
    }

    pub fn room(&self) -> &Room {
        &self.room
    }

    /// Tells the room what this member's shares play, for a [`crate::playing::Watcher`]. It holds
    /// the room weakly, so a watcher that outlives the session never keeps [`Session::close`] from
    /// saying goodbye; close the watcher first, so no announce is under way then.
    pub fn announce_playing(&self) -> crate::playing::Announce {
        let room = Arc::downgrade(&self.room);
        Arc::new(move |source, news| match room.upgrade() {
            Some(room) => match news {
                crate::playing::News::Song(song) => room.set_playing(source, song),
                crate::playing::News::Progress(p) => room.set_progress(source, p),
            },
            None => Err("the room closed"),
        })
    }

    /// Measures every seat for the stage bars while `on`, and nothing while not, so no one pays for
    /// bars no one sees, unless [`Session::hear_stage`] asks. Off until asked.
    pub fn measure_stage(&self, on: bool) {
        self.measure.send_if_modified(|m| {
            let changed = m.bars != on;
            m.bars = on;
            changed
        });
    }

    /// Measures the first seat for this member's alien while `on`, which hears only that one: the
    /// first seat is measured while either this or [`Session::measure_stage`] asks, and the others
    /// only for the bars. Off until asked.
    pub fn hear_stage(&self, on: bool) {
        self.measure.send_if_modified(|m| {
            let changed = m.alien != on;
            m.alien = on;
            changed
        });
    }

    /// The first seat's seven band levels, 0 to 1 from bass to treble, and its beat count, as this
    /// member hears it, while [`Session::measure_stage`] or [`Session::hear_stage`] is on: measured
    /// after decode from the seat's stream before its local volume, or for my own live share on
    /// that seat, from what it sends, or from its copy while I hear it with the room. A queued
    /// track is read `mosh_audio::loudness::METER_MAKEUP_DB` over what plays. The bands fall to 0 within `mosh_audio::levels::DECAY_MS`
    /// when the seat goes quiet or stops, when this member listens to something else, or when
    /// measuring stops, and read 0 at once when the stage empties. The count goes up by one on each
    /// bass onset and keeps its value as the bands fall. My share's tap and the mixer each count on
    /// their own, so the count given here moves only by what the analyzer measuring now counted
    /// since this was last called, and not at all when the stage moves from one to the other
    /// ([`CarriedBeats`]): a reader takes a beat from a change. It is no count of the whole room.
    /// Lock-free.
    pub fn stage_levels(&self) -> Reading {
        let stage = self.room.state().borrow().first_seat();
        let (mut reading, meter) = match stage {
            Some(k) if !self.sink_plays(k) => (self.own_stage.load(), Meter::Tap),
            // `follow` points the sink at the stage while this member hears it, and at nothing
            // otherwise.
            Some(_) => (self.sink.borrow().levels()[0], Meter::Mixer),
            None => (Reading::default(), Meter::None),
        };
        let mut bits = self.stage_beats.load(Ordering::Relaxed);
        let carried = loop {
            let next = CarriedBeats::from_bits(bits).next(meter, reading.beats);
            match self.stage_beats.compare_exchange_weak(
                bits,
                next.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break next,
                Err(now) => bits = now,
            }
        };
        reading.beats = carried.shown();
        reading
    }

    /// Every seat on stage with its seven band levels, first seat first, as this member hears it
    /// while [`Session::measure_stage`] is on (the first seat also while [`Session::hear_stage`]
    /// is), and empty when the stage is. The levels mean what
    /// [`Session::stage_levels`]' do, seat by seat: my own live share on a seat reads from its tap,
    /// and every other seat, my queued track included, from the sink's gauge at that seat's index,
    /// so a seat this member does not hear, or one that goes quiet, falls to 0 within
    /// `mosh_audio::levels::DECAY_MS`. A seat that moves up or down the stage takes its levels with
    /// it. It gives no beat counts: [`Session::stage_levels`] counts the first seat's.
    pub fn seat_levels(&self) -> Vec<(StreamKey, [f32; BANDS])> {
        let heard = self.sink.borrow().levels();
        let own = self.own_stage.load();
        self.room
            .state()
            .borrow()
            .stage
            .iter()
            .zip(heard)
            .map(|(seat, heard)| {
                let reading = if self.sink_plays(seat.key) {
                    heard
                } else {
                    own
                };
                (seat.key, reading.bands)
            })
            .collect()
    }

    /// Tells the room which keys each share's player offers, for
    /// [`crate::handoff::Handoff::with_announce`]. It holds the room weakly, like
    /// [`Session::announce_playing`].
    pub fn announce_can(&self) -> crate::handoff::AnnounceCan {
        let room = Arc::downgrade(&self.room);
        Arc::new(move |source, can| match room.upgrade() {
            Some(room) => room.update_remote(source, |r| r.can = can),
            None => Err("the room closed"),
        })
    }

    /// This member for [`crate::handoff::Handoff::start`]. It holds the room weakly, like
    /// [`Session::announce_can`].
    pub fn handoff_me(&self) -> crate::handoff::Me {
        crate::handoff::Me::of(&self.room)
    }

    /// The presses the host passes on for this member's shares, once. See [`Room::take_presses`].
    pub fn take_presses(&self) -> Option<crate::Presses> {
        self.room.take_presses()
    }

    pub fn stats(&self) -> SessionStats {
        let sink = self.sink.borrow();
        let mut streams = sink.streams();
        streams.retain(|(k, _)| *k != monitor::KEY);
        SessionStats {
            streams,
            device_underruns: sink.device_underruns(),
            packets_sent: self.sent.load(Ordering::Relaxed),
            packets_received: self.received.load(Ordering::Relaxed),
            drops: self.room.drops(),
        }
    }

    /// Stops the sources, finalizes the output, then leaves the room.
    pub async fn close(self) {
        let Session {
            room,
            sink,
            sources,
            tasks,
            queue,
            ..
        } = self;
        queue.stop().await;
        for mut task in tasks {
            task.0.abort();
            let _ = (&mut task.0).await;
        }
        retire((sources, sink)).await;
        // The tasks and source threads held the other `Arc`s. If one lingers, dropping the
        // last handle still tears the room down.
        if let Ok(room) = Arc::try_unwrap(room) {
            room.leave().await;
        }
    }

    /// [`Session::close`] for a session that calls may still hold, such as a `publish` that waits
    /// for the host. Nothing takes a new handle once the owner passes this one in, so the others
    /// only let go. Waits up to 5 s for that, then drops the handle. The last holder to finish
    /// then tears the session down on a tokio worker, and the room still says goodbye unless the
    /// process exits first.
    pub async fn close_shared(mut session: Arc<Session>) {
        let deadline = tokio::time::Instant::now() + CLOSE_WAIT;
        loop {
            match Arc::try_unwrap(session) {
                Ok(s) => return s.close().await,
                Err(shared) => session = shared,
            }
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(CLOSE_POLL).await;
        }
    }
}

/// Held packets wait in this task's queue, never in an audio callback.
async fn receive(
    room: Arc<Room>,
    sink: watch::Receiver<Arc<Sink>>,
    received: Arc<AtomicU64>,
    hold: watch::Receiver<Duration>,
) {
    let mut held: VecDeque<(Instant, AudioIn)> = VecDeque::new();
    loop {
        let next = held
            .front()
            .map(|(at, _)| tokio::time::Instant::from_std(*at));
        tokio::select! {
            a = room.recv_audio() => {
                let Some(a) = a else { break };
                // A host names any member it likes, and my copy's is not one.
                if a.stream.member == monitor::KEY.member {
                    continue;
                }
                received.fetch_add(1, Ordering::Relaxed);
                let hold = *hold.borrow();
                if hold.is_zero() && held.is_empty() {
                    // The sink takes packets and subscriptions in one ordered queue, so a packet
                    // that outlives its subscription makes no player.
                    sink.borrow().packet(a.stream, a.seq, a.payload.to_vec());
                } else {
                    held.push_back((Instant::now() + hold, a));
                }
            }
            _ = tokio::time::sleep_until(next.unwrap_or_else(tokio::time::Instant::now)),
                if next.is_some() =>
            {
                let now = Instant::now();
                while held.front().is_some_and(|(at, _)| *at <= now) {
                    if let Some((_, a)) = held.pop_front() {
                        sink.borrow().packet(a.stream, a.seq, a.payload.to_vec());
                    }
                }
            }
        }
    }
}

async fn report_own_delay(
    room: Arc<Room>,
    sink: watch::Receiver<Arc<Sink>>,
    hold: watch::Receiver<Duration>,
    wish: watch::Receiver<Wish>,
    copy: watch::Receiver<Option<OwnCopy>>,
    own_ms: Arc<AtomicU16>,
) {
    let mut every = tokio::time::interval(Duration::from_millis(latency::EVERY_MS));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        every.tick().await;
        // The nudge moves the streams on stage. A member that hears only streams off stage, as in
        // Solo, hears at its buffer alone, and says so: a sharer's copy and a queue owner's tail
        // wait for the delay reported here.
        let heard: Vec<StreamKey> = sink.borrow().streams().iter().map(|(k, _)| *k).collect();
        let staged = {
            let state = room.state();
            let state = state.borrow();
            monitor::hears_stage(&heard, |k| state.seat(k).is_some())
        };
        let wish = *wish.borrow();
        let target_ms = if staged {
            wish.stage_ms(copy.borrow().is_some())
        } else {
            wish.buffer.ms()
        };
        let own = sink.borrow().own_delay_ms(target_ms, *hold.borrow());
        own_ms.store(own.unwrap_or(0), Ordering::Relaxed);
        if let Some(ms) = own {
            room.set_own_delay(ms);
        }
    }
}

/// How this member set what it hears.
struct Tuning {
    default: watch::Receiver<f32>,
    stage: watch::Receiver<f32>,
    gain_set: watch::Receiver<()>,
    wish: watch::Receiver<Wish>,
}

async fn follow(
    room: Arc<Room>,
    mut listen: watch::Receiver<Listen>,
    mut sink: watch::Receiver<Arc<Sink>>,
    gains: Gains,
    mut tuning: Tuning,
    mut measure: watch::Receiver<Measure>,
    mut copy: watch::Receiver<Option<OwnCopy>>,
) {
    let mut state = room.state();
    let mut applied = Vec::new();
    // What the sink plays: `applied`, and the copy of my own share.
    let mut played: Option<Vec<StreamKey>> = None;
    // A new sink knows no subscriptions yet.
    let mut new_sink = true;
    // The streams the sink measures for the stage bars, one per seat, `None` until the sink is told.
    let mut analyzed: Option<Measured> = None;
    loop {
        let mut pending = false;
        {
            let default = *tuning.default.borrow_and_update();
            let stage_gain = *tuning.stage.borrow_and_update();
            tuning.gain_set.borrow_and_update();
            let sink = sink.borrow_and_update();
            let state = state.borrow_and_update();
            let want = if sink.plays() {
                subscription_set(&listen.borrow_and_update(), &state, room.me())
            } else {
                Vec::new()
            };
            gains
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|k, _| state.is_published(*k));
            if want != applied || new_sink {
                if room.subscribe(want.clone()) {
                    applied = want;
                    new_sink = false;
                } else {
                    pending = true;
                }
            }
            let copy = *copy.borrow_and_update();
            let mine = copy.map(|c| StreamKey {
                member: room.me(),
                source: c.source,
            });
            let mut play = applied.clone();
            play.extend(copy.map(|_| monitor::KEY));
            if played.as_ref() != Some(&play) {
                sink.subscribe(&play);
            }
            if let (Some(copy), Some(mine)) = (copy, mine) {
                let gain = gain_for(&state, mine, None, default, stage_gain);
                sink.set_gain(monitor::KEY, gain);
                sink.set_target(monitor::KEY, copy.frames);
            }
            {
                let wish = *tuning.wish.borrow_and_update();
                let gains = gains.lock().unwrap_or_else(|e| e.into_inner());
                for k in &applied {
                    let own = gains.get(k).copied();
                    sink.set_gain(*k, gain_for(&state, *k, own, default, stage_gain));
                    let target_ms = match state.seat(*k) {
                        Some(_) => wish.stage_ms(copy.is_some()),
                        None => wish.buffer.ms(),
                    };
                    sink.set_target(*k, monitor::frames(target_ms));
                }
            }
            // The bars measure every seat this member hears, and the alien only the first.
            let asked = *measure.borrow_and_update();
            let stage: Measured = std::array::from_fn(|i| {
                state
                    .stage
                    .get(i)
                    .map(|s| {
                        if Some(s.key) == mine {
                            monitor::KEY
                        } else {
                            s.key
                        }
                    })
                    .filter(|k| asked.seat(i) && play.contains(k))
            });
            played = Some(play);
            if analyzed != Some(stage) {
                sink.analyze(stage);
                analyzed = Some(stage);
            }
        }
        tokio::select! {
            r = state.changed() => if r.is_err() { return },
            r = listen.changed() => if r.is_err() { return },
            r = sink.changed() => if r.is_err() { return } else { new_sink = true; played = None; analyzed = None },
            r = tuning.default.changed() => if r.is_err() { return },
            r = tuning.stage.changed() => if r.is_err() { return },
            r = tuning.gain_set.changed() => if r.is_err() { return },
            r = measure.changed() => if r.is_err() { return },
            r = copy.changed() => if r.is_err() { return },
            r = tuning.wish.changed() => if r.is_err() { return },
            _ = tokio::time::sleep(SUBSCRIBE_RETRY), if pending => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_audio::receive::TARGET_FRAMES;
    use mosh_core::ids::{PeerAddr, PeerId};
    use mosh_core::room::{ModeKind, SourceKind, apply, join};

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    /// Members 0 (me), 1 and 2. Streams: 0:0, 1:0, 1:3, 2:1. Stage on 1:3.
    fn room() -> RoomState {
        let mut s = RoomState::default();
        for i in 0..3 {
            join(
                &mut s,
                PeerId([i; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        for (m, src) in [(0, 0), (1, 0), (1, 3), (2, 1)] {
            let info = SourceInfo {
                label: "x".into(),
                kind: SourceKind::System,
                remote: Default::default(),
            };
            apply(
                &mut s,
                MemberIdx(m),
                Intent::Publish(SourceId(src), info),
                0,
            )
            .unwrap();
        }
        apply(&mut s, MemberIdx(2), Intent::TakeStage(key(1, 3)), 0).unwrap();
        s
    }

    const ME: MemberIdx = MemberIdx(0);

    #[test]
    fn stage_is_the_stage_unless_it_is_mine() {
        let mut s = room();
        assert_eq!(subscription_set(&Listen::Stage, &s, ME), [key(1, 3)]);
        apply(&mut s, MemberIdx(0), Intent::TakeStage(key(0, 0)), 0).unwrap();
        assert!(subscription_set(&Listen::Stage, &s, ME).is_empty());
        apply(&mut s, MemberIdx(0), Intent::SetMode(ModeKind::Queue), 0).unwrap();
        s.stage = Vec::new();
        assert!(subscription_set(&Listen::Stage, &s, ME).is_empty());
    }

    #[test]
    fn in_multi_the_stage_is_every_seat_i_can_hear() {
        let mut s = room();
        apply(&mut s, ME, Intent::SetMode(ModeKind::Multi), 0).unwrap();
        assert_eq!(subscription_set(&Listen::Stage, &s, ME), [key(1, 3)]);
        apply(&mut s, MemberIdx(2), Intent::TakeStage(key(2, 1)), 0).unwrap();
        apply(&mut s, ME, Intent::TakeStage(key(0, 0)), 0).unwrap();
        assert_eq!(
            s.stage.iter().map(|t| t.key).collect::<Vec<_>>(),
            [key(1, 3), key(2, 1), key(0, 0)]
        );
        assert_eq!(
            subscription_set(&Listen::Stage, &s, ME),
            [key(1, 3), key(2, 1)],
            "not my own share"
        );
        assert_eq!(
            subscription_set(&Listen::Stage, &s, MemberIdx(1)),
            [key(0, 0), key(2, 1)]
        );
        assert_eq!(
            subscription_set(&Listen::Solo(key(1, 0)), &s, ME),
            [key(1, 0)],
            "Solo stays a test lever"
        );
        let mut one = s.clone();
        apply(&mut one, ME, Intent::SetMode(ModeKind::Open), 0).unwrap();
        assert_eq!(subscription_set(&Listen::Stage, &one, ME), [key(1, 3)]);
    }

    #[test]
    fn a_seated_stream_plays_at_its_seat_level_times_my_stage_gain_in_every_mode() {
        let mut s = room();
        let seated = key(1, 3);
        let off_stage = key(2, 1);
        let gain = |s: &RoomState, k, own, stage| gain_for(s, k, own, 0.7, stage);
        // Outside Multi a seat is at full level, so the stage plays at my stage gain alone.
        assert_eq!(s.seat(seated).map(|t| t.level), Some(MAX_SEAT_LEVEL));
        assert_eq!(gain(&s, seated, Some(0.1), 0.3), 0.3);
        assert_eq!(gain(&s, seated, None, 1.5), 1.5);
        assert_eq!(gain(&s, off_stage, Some(0.1), 0.3), 0.1);
        assert_eq!(gain(&s, off_stage, None, 0.3), 0.7);
        // A new owner of the stage plays at the same level as the one before.
        let mut moved = s.clone();
        apply(&mut moved, MemberIdx(2), Intent::TakeStage(off_stage), 0).unwrap();
        assert_eq!(gain(&moved, off_stage, None, 0.3), 0.3);
        assert_eq!(gain(&moved, seated, Some(0.1), 0.3), 0.1);
        // In Multi the seat's level scales my stage gain.
        apply(&mut s, ME, Intent::SetMode(ModeKind::Multi), 0).unwrap();
        apply(
            &mut s,
            MemberIdx(1),
            Intent::SetSeatLevel {
                key: seated,
                level: 40,
            },
            0,
        )
        .unwrap();
        assert!((gain(&s, seated, Some(0.1), 1.0) - 0.4).abs() < 1e-6);
        assert!((gain(&s, seated, None, 1.5) - 0.6).abs() < 1e-6);
        assert_eq!(gain(&s, seated, None, 0.0), 0.0);
        assert_eq!(gain(&s, off_stage, Some(0.1), 2.0), 0.1);
        assert_eq!(gain(&s, off_stage, None, 2.0), 0.7);
        // Back out of Multi the seat is at full level again.
        apply(&mut s, ME, Intent::SetMode(ModeKind::Open), 0).unwrap();
        assert_eq!(gain(&s, seated, Some(0.1), 0.3), 0.3);
        assert_eq!(gain(&s, off_stage, None, 0.3), 0.7);
    }

    #[test]
    fn my_queue_source_is_the_one_stream_of_mine_i_hear() {
        let mut s = room();
        let info = SourceInfo {
            label: "song".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(&mut s, ME, Intent::Publish(SourceId::QUEUE, info), 0).unwrap();
        apply(&mut s, ME, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let entry = Intent::Enqueue {
            title: "song".into(),
            duration_ms: None,
        };
        apply(&mut s, ME, entry, 0).unwrap();
        let mine = key(0, SourceId::QUEUE.0);
        assert_eq!(s.first_seat(), Some(mine));
        assert_eq!(subscription_set(&Listen::Stage, &s, ME), [mine]);
        assert_eq!(
            subscription_set(&Listen::Mix, &s, ME),
            [mine, key(1, 0), key(1, 3), key(2, 1)]
        );
    }

    #[test]
    fn solo_needs_a_published_stream_that_is_not_mine() {
        let s = room();
        assert_eq!(
            subscription_set(&Listen::Solo(key(2, 1)), &s, ME),
            [key(2, 1)]
        );
        assert!(subscription_set(&Listen::Solo(key(2, 9)), &s, ME).is_empty());
        assert!(subscription_set(&Listen::Solo(key(0, 0)), &s, ME).is_empty());
    }

    #[test]
    fn mix_is_every_published_stream_but_mine() {
        let s = room();
        assert_eq!(
            subscription_set(&Listen::Mix, &s, ME),
            [key(1, 0), key(1, 3), key(2, 1)]
        );
        assert_eq!(
            subscription_set(&Listen::Mix, &s, MemberIdx(1)),
            [key(0, 0), key(2, 1)]
        );
    }

    fn wait_streams(sink: &Sink, done: impl Fn(&[(StreamKey, StreamStats)]) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if done(&sink.streams()) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// Time spent creating the file and starting the writer must be silence at the start of the
    /// WAV, not a shift of every block after it, or a test that times audio by the file misreads.
    #[test]
    fn a_wav_clock_starts_when_the_output_was_asked_for() {
        let path = std::env::temp_dir().join(format!("mosh-clock-{}.wav", std::process::id()));
        // As if creating the file had taken 2 s.
        let requested = Instant::now() - Duration::from_secs(2);
        let sink = Sink::open(Output::Wav(path.clone()), requested).unwrap();
        let held_secs = || {
            let len = std::fs::metadata(&path).map_or(0, |m| m.len());
            len.saturating_sub(44) as f64 / (4.0 * f64::from(SAMPLE_RATE))
        };
        // The writer renders the 2 s it missed at once. Started late, it would hold 1.5 s at most.
        let deadline = Instant::now() + Duration::from_millis(1500);
        while held_secs() < 2.0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let held = held_secs();
        drop(sink);
        std::fs::remove_file(&path).unwrap();
        assert!(held >= 2.0, "the WAV held {held:.2} s after 1.5 s");
    }

    #[test]
    fn a_packet_that_arrives_after_its_unsubscribe_makes_no_player() {
        let path = std::env::temp_dir().join(format!("mosh-late-{}.wav", std::process::id()));
        let sink = Sink::open(Output::Wav(path.clone()), Instant::now()).unwrap();
        let mut packets = Vec::new();
        Sender::new(0).push(&[0.1; 2 * FRAME_LEN], |seq, p| {
            packets.push((seq, p.to_vec()))
        });
        let [(seq0, first), (seq1, late)] = <[_; 2]>::try_from(packets).unwrap();
        let stream = key(1, 0);
        sink.subscribe(&[stream]);
        sink.packet(stream, seq0, first);
        assert!(wait_streams(&sink, |s| s.len() == 1), "no player");
        sink.subscribe(&[]);
        sink.packet(stream, seq1, late);
        let gone = wait_streams(&sink, |s| s.is_empty());
        thread::sleep(3 * MIX_BLOCK * SYNC_EVERY_BLOCKS as u32);
        let streams = sink.streams();
        drop(sink);
        std::fs::remove_file(&path).unwrap();
        assert!(gone && streams.is_empty(), "the late packet made a player");
    }

    struct DyingFeed {
        reads: u32,
    }

    impl Feed for DyingFeed {
        fn read(&mut self, out: &mut Vec<f32>) {
            self.reads = self.reads.saturating_sub(1);
            out.extend_from_slice(&[0.0; 2 * 480]);
        }
        fn is_running(&self) -> bool {
            self.reads > 0
        }
        fn set_silenced(&mut self, _: bool) {}
        fn player(&self) -> Option<Player> {
            Some(Player::Refused("nothing to silence".into()))
        }
    }

    #[tokio::test]
    async fn a_source_whose_capture_dies_unpublishes_and_says_so() {
        let endpoint = crate::bind(iroh::SecretKey::generate(), crate::Relays::Disabled)
            .await
            .unwrap();
        let room = Room::host(endpoint, "host".into()).await.unwrap();
        let s = Session::start(room, Output::None).await.unwrap();
        let info = SourceInfo {
            label: "app".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        let running = Running::Feed(Box::new(DyingFeed { reads: 5 }));
        s.publish_running(SourceId(2), info, running).await.unwrap();
        let stopped = tokio::time::timeout(Duration::from_secs(2), s.next_stopped())
            .await
            .expect("no stop signal");
        assert_eq!(stopped.source, SourceId(2));
        assert!(!stopped.reason.is_empty());
        let key = StreamKey {
            member: s.room().me(),
            source: SourceId(2),
        };
        let mut state = s.room().state();
        tokio::time::timeout(
            Duration::from_secs(2),
            state.wait_for(|st| !st.is_published(key)),
        )
        .await
        .expect("the dead source stayed listed")
        .unwrap();
        s.close().await;
    }

    const BURST_AT_MS: u32 = 1_000;

    /// When a burst sent `BURST_AT_MS` into the writer's clock plays, for a writer whose clock
    /// started `lag` ago and that is stopped once the file holds `written` of audio. With
    /// `written` zero it sees the stop before its first block, so every block is catch-up.
    fn late_wav_onset(lag: Duration, written: Duration) -> Option<f64> {
        let path = std::env::temp_dir().join(format!(
            "mosh-lag-{}-{}-{}.wav",
            std::process::id(),
            lag.as_millis(),
            written.as_millis()
        ));
        let start = Instant::now() - lag;
        let stream = key(1, 0);
        let (tx, rx) = mpsc::channel();
        let cmd = Cmd::Subscribe(vec![stream]);
        tx.send(Arrived { at: start, cmd }).unwrap();
        let mut sender = Sender::new(0);
        for k in 0..lag.as_millis() as u32 / 20 {
            let at = start + Duration::from_millis(20) * k;
            let gain = if k * 20 == BURST_AT_MS { 0.5 } else { 0.0 };
            let pcm: Vec<f32> = (0..FRAME_SAMPLES)
                .flat_map(|i| {
                    let phase = i as f32 * 440.0 / SAMPLE_RATE as f32 * std::f32::consts::TAU;
                    [phase.sin() * gain; CHANNELS]
                })
                .collect();
            sender.push(&pcm, |seq, p| {
                let cmd = Cmd::Packet(stream, seq, p.to_vec());
                tx.send(Arrived { at, cmd }).unwrap()
            });
        }
        let (wav, mixer) = (
            WavWriter::create(&path).unwrap(),
            Mixer::new(SAMPLE_RATE).unwrap(),
        );
        if written.is_zero() {
            let stop = AtomicBool::new(true);
            wav_loop(mixer, rx, wav, &SharedStats::default(), &stop, start);
        } else {
            let worker = Worker::spawn("test-wav", move |stop| {
                wav_loop(mixer, rx, wav, &SharedStats::default(), stop, start)
            })
            .unwrap();
            let frames = written.as_millis() as u64 * u64::from(SAMPLE_RATE) / 1_000;
            let want = 44 + frames * 2 * CHANNELS as u64;
            let deadline = Instant::now() + Duration::from_secs(10);
            while std::fs::metadata(&path).unwrap().len() < want {
                assert!(
                    Instant::now() < deadline,
                    "the WAV never reached {written:?}"
                );
                thread::sleep(MIX_BLOCK);
            }
            drop(worker);
        }
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        bytes[44..]
            .as_chunks::<4>()
            .0
            .iter()
            .position(|f| i16::from_le_bytes([f[0], f[1]]).unsigned_abs() > 5_000)
            .map(|i| i as f64 * 1000.0 / f64::from(SAMPLE_RATE))
    }

    fn plays_on_time(onset: Option<f64>) -> bool {
        let on_time =
            f64::from(BURST_AT_MS) + TARGET_FRAMES as f64 * 1_000.0 / f64::from(SAMPLE_RATE);
        onset.is_some_and(|ms| (ms - on_time).abs() <= 50.0)
    }

    #[test]
    fn a_wav_thread_that_runs_late_renders_what_an_on_time_one_would() {
        // The clock started 2 s ago, so the thread renders its first 200 blocks at once, and it
        // runs on while it writes 1.5 s of them.
        let onset = late_wav_onset(Duration::from_secs(2), Duration::from_millis(1_500));
        assert!(
            plays_on_time(onset),
            "burst sent at {BURST_AT_MS} ms played at {onset:?} ms"
        );
    }

    #[test]
    fn a_wav_thread_stopped_behind_its_clock_applies_each_packet_at_its_block() {
        // The clock started 2 s ago and the thread is stopped at once: every block is catch-up.
        let onset = late_wav_onset(Duration::from_secs(2), Duration::ZERO);
        assert!(
            plays_on_time(onset),
            "burst sent at {BURST_AT_MS} ms played at {onset:?} ms in the catch-up after a stop"
        );
    }

    #[test]
    fn a_wav_thread_far_behind_its_clock_stops_holding_packets_back() {
        let lag = WAV_MAX_LAG + Duration::from_secs(2);
        let onset = late_wav_onset(lag, Duration::from_millis(1_500));
        assert_eq!(
            onset, None,
            "the writer held back a burst older than WAV_MAX_LAG until {onset:?} ms"
        );
    }

    /// How many seconds a writer whose clock started `lag` ago writes when it sees the stop before
    /// its first block.
    fn stopped_wav_secs(lag: Duration) -> f64 {
        let path = std::env::temp_dir().join(format!(
            "mosh-tail-{}-{}.wav",
            std::process::id(),
            lag.as_millis()
        ));
        let start = Instant::now() - lag;
        let (_tx, rx) = mpsc::channel();
        let (wav, mixer) = (
            WavWriter::create(&path).unwrap(),
            Mixer::new(SAMPLE_RATE).unwrap(),
        );
        wav_loop(
            mixer,
            rx,
            wav,
            &SharedStats::default(),
            &AtomicBool::new(true),
            start,
        );
        let secs = (std::fs::metadata(&path).unwrap().len() - 44) as f64
            / f64::from(SAMPLE_RATE)
            / (2 * CHANNELS) as f64;
        std::fs::remove_file(&path).unwrap();
        secs
    }

    #[test]
    fn a_wav_thread_that_stops_behind_its_clock_renders_the_blocks_already_due() {
        // A thread that woke late: its clock started 1 s ago.
        let secs = stopped_wav_secs(Duration::from_secs(1));
        assert!(
            secs >= 1.0,
            "the WAV ends at {secs:.3} s of the 1 s already due"
        );
    }

    #[test]
    fn a_wav_thread_far_behind_when_it_stops_renders_at_most_wav_max_lag() {
        let secs = stopped_wav_secs(WAV_MAX_LAG + Duration::from_secs(10));
        let most = (WAV_MAX_LAG + MIX_BLOCK).as_secs_f64();
        assert!(
            secs <= most,
            "the stopped writer rendered {secs:.3} s, more than {most} s"
        );
    }

    #[test]
    fn tone_range() {
        for hz in [0.0, -1.0, f32::NAN, f32::INFINITY, 30_000.0] {
            assert!(!tone_ok(hz), "{hz}");
        }
        assert!(tone_ok(440.0));
    }

    /// 10 ms blocks of 48 kHz stereo: a 55 Hz burst of 80 ms every 400 ms, silence between.
    fn kicks(ms: usize) -> Vec<Vec<f32>> {
        let block = SAMPLE_RATE as usize / 100;
        (0..ms / 10)
            .map(|b| {
                (0..block)
                    .flat_map(|i| {
                        let n = b * block + i;
                        let s =
                            if n % (SAMPLE_RATE as usize * 2 / 5) < SAMPLE_RATE as usize * 2 / 25 {
                                0.8 * (std::f32::consts::TAU * 55.0 * n as f32 / SAMPLE_RATE as f32)
                                    .sin()
                            } else {
                                0.0
                            };
                        [s, s]
                    })
                    .collect()
            })
            .collect()
    }

    #[tokio::test]
    async fn my_shares_on_stage_in_turn_add_to_one_beat_count() {
        let endpoint = crate::bind(iroh::SecretKey::generate(), crate::Relays::Disabled)
            .await
            .unwrap();
        let room = Room::host(endpoint, "host".into()).await.unwrap();
        let me = room.me();
        let mut state = room.state();
        for s in [1, 2] {
            let info = SourceInfo {
                label: "app".into(),
                kind: SourceKind::Apps,
                remote: Default::default(),
            };
            room.intent(Intent::Publish(SourceId(s), info));
        }
        let (_asking, measure) = watch::channel(Measure {
            bars: true,
            alien: false,
        });
        let levels = Arc::new(Levels::default());
        let own = || OwnStage {
            levels: levels.clone(),
            measure: measure.clone(),
        };
        let mut a = StageTap::new(&room, SourceId(1), own());
        let mut b = StageTap::new(&room, SourceId(2), own());
        for (tap, s) in [(&mut a, 1), (&mut b, 2)] {
            room.intent(Intent::TakeStage(key(me.0, s)));
            tokio::time::timeout(
                Duration::from_secs(2),
                state.wait_for(|st| st.first_seat() == Some(key(me.0, s))),
            )
            .await
            .expect("the stage did not move")
            .unwrap();
            for block in kicks(4_000) {
                tap.feed(&block);
            }
            assert!(tap.analyzer.beats() > 3, "source {s} heard no kicks");
        }
        // The share that left stores once more, after the one now on stage.
        a.feed(&[]);
        assert_eq!(
            levels.load().beats,
            a.analyzer.beats().wrapping_add(b.analyzer.beats())
        );
        drop((a, b));
        room.end().await;
    }
}
