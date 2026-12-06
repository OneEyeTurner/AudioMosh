//! The glue between a [`Room`] and audio: sources in, received streams out.
//!
//! Threads own everything with a real-time clock (tone and capture senders, the WAV mixer, the
//! playback device). Two tasks do the rest: one reads audio from the room and hands it to the
//! output, one keeps the subscription set in step with the listen mode and the room state.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use mosh_audio::capture::{self, Capture, CaptureTarget};
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::playback::{Playback, PlaybackHandle};
use mosh_audio::receive::{Mixer, StreamStats};
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::room::{Intent, RoomState, SourceInfo};
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, MAX_SUBSCRIPTIONS, SAMPLE_RATE, valid_label};
use tokio::sync::watch;
use tokio::task::JoinHandle as TaskHandle;

use crate::Room;
use crate::router::DropStats;
use crate::wav::WavWriter;

const CAPTURE_POLL: Duration = Duration::from_millis(10);
const MIX_BLOCK: Duration = Duration::from_millis(10);
/// The WAV header and the stats refresh this often.
const SYNC_EVERY_BLOCKS: u64 = 10;
/// The longest a WAV writer behind its clock holds a command for its block. Older commands apply at once, so a writer
/// slower than real time holds at most this much.
const WAV_MAX_LAG: Duration = Duration::from_secs(5);
const SUBSCRIBE_RETRY: Duration = Duration::from_millis(100);
const PUBLISH_WAIT: Duration = Duration::from_secs(3);
const TONE_AMPLITUDE: f32 = 0.5;

pub enum Output {
    /// An ID from `mosh_audio::playback::list_output_devices`, or the default device.
    Device(Option<String>),
    /// 16-bit stereo 48 kHz, rendered on a 10 ms clock, silence included.
    Wav(PathBuf),
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listen {
    /// The room's stage, unless it is my own stream.
    Stage,
    Solo(StreamKey),
    /// Every published stream except my own.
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

/// The streams to subscribe to for `listen`, in `StreamKey` order. Never my own.
pub fn subscription_set(listen: &Listen, state: &RoomState, me: MemberIdx) -> Vec<StreamKey> {
    let mut keys: Vec<StreamKey> = match listen {
        Listen::Stage => state.stage.into_iter().collect(),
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
    keys.retain(|k| k.member != me && state.is_published(*k));
    keys.truncate(MAX_SUBSCRIPTIONS);
    keys
}

fn tone_ok(hz: f32) -> bool {
    (1.0..=21_845.0).contains(&hz)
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
        _worker: Worker,
    },
}

impl Sink {
    fn open(output: Output) -> Result<Sink> {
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
                let (tx, rx) = mpsc::channel();
                let stats = SharedStats::default();
                let worker = {
                    let stats = stats.clone();
                    Worker::spawn("mosh-wav", move |stop| {
                        wav_loop(mixer, rx, wav, &stats, stop, Instant::now())
                    })?
                };
                Ok(Sink::Wav {
                    tx,
                    stats,
                    _worker: worker,
                })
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

    fn streams(&self) -> Vec<(StreamKey, StreamStats)> {
        match self {
            Sink::None => Vec::new(),
            Sink::Device { handle, .. } => handle.stats(),
            Sink::Wav { stats, .. } => stats.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    fn device_underruns(&self) -> u64 {
        match self {
            Sink::Device { handle, .. } => handle.device_underruns(),
            _ => 0,
        }
    }
}

/// Renders 10 ms blocks on a monotonic clock from `start`, so the file has real time in it,
/// silence included. Each block gets the commands that arrived by its time, so a thread that fell
/// behind renders the blocks it missed as an on-time thread would have, up to `WAV_MAX_LAG`.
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
    while !stop.load(Ordering::Relaxed) {
        let due = start + MIX_BLOCK * n;
        thread::sleep(due.saturating_duration_since(Instant::now()));
        waiting.extend(rx.try_iter());
        let cutoff = Instant::now()
            .checked_sub(WAV_MAX_LAG)
            .map_or(due, |old| due.max(old));
        let ready = waiting.iter().take_while(|a| a.at <= cutoff).count();
        for Arrived { cmd, .. } in waiting.drain(..ready) {
            match cmd {
                Cmd::Packet(k, seq, p) => mixer.push_packet(k, seq, p),
                Cmd::Subscribe(keep) => mixer.subscribe(&keep),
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

enum Running {
    Tone(f32),
    Capture(Capture),
}

fn run_source(room: &Room, source: SourceId, input: Running, sent: &AtomicU64, stop: &AtomicBool) {
    let mut sender = Sender::new(rand::random());
    let mut emit = |seq: u32, payload: &[u8]| {
        room.send_audio(source, seq, payload);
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
                sender.push(&frame, &mut emit);
            }
        }
        Running::Capture(mut cap) => {
            let mut samples = Vec::new();
            cap.read(&mut samples); // audio from before the stream was listed is stale
            samples.clear();
            for n in 1u32.. {
                thread::sleep((start + CAPTURE_POLL * n).saturating_duration_since(Instant::now()));
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if !cap.is_running() {
                    // It reads nothing more, and a listed source would hold the stage in silence.
                    room.intent(Intent::Unpublish(source));
                    return;
                }
                cap.read(&mut samples);
                sender.push(&samples, &mut emit);
                samples.clear();
            }
        }
    }
}

pub struct Session {
    room: Arc<Room>,
    sink: Arc<Sink>,
    listen: watch::Sender<Listen>,
    /// Async, so `publish` holds it while it waits for the host and source changes stay in order.
    sources: tokio::sync::Mutex<HashMap<SourceId, Worker>>,
    sent: Arc<AtomicU64>,
    received: Arc<AtomicU64>,
    tasks: [AbortOnDrop; 2],
}

impl Session {
    /// Must run inside a tokio runtime. Listens to the stage until [`Session::listen`] says otherwise.
    pub fn start(room: Room, output: Output) -> Result<Session> {
        let room = Arc::new(room);
        let sink = Arc::new(Sink::open(output)?);
        let (listen, listen_rx) = watch::channel(Listen::Stage);
        let received = Arc::new(AtomicU64::new(0));
        let follow = tokio::spawn(follow(room.clone(), listen_rx, sink.clone()));
        let receive = tokio::spawn({
            let (room, sink, received) = (room.clone(), sink.clone(), received.clone());
            async move {
                while let Some(a) = room.recv_audio().await {
                    received.fetch_add(1, Ordering::Relaxed);
                    // The sink takes packets and subscriptions in one ordered queue, so a packet
                    // that outlives its subscription makes no player.
                    sink.packet(a.stream, a.seq, a.payload.to_vec());
                }
            }
        });
        Ok(Session {
            room,
            sink,
            listen,
            sources: Default::default(),
            sent: Arc::default(),
            received,
            tasks: [AbortOnDrop(follow), AbortOnDrop(receive)],
        })
    }

    /// Announces the source and waits until the host lists it, so the first frames are not dropped
    /// as unpublished, then streams `input` from its own thread. Publishing a source that already
    /// runs replaces it. Fails, and unpublishes the source again, when the host has not listed it
    /// within 3 s.
    pub async fn publish(
        &self,
        source: SourceId,
        info: SourceInfo,
        input: SourceInput,
    ) -> Result<()> {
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
            SourceInput::Capture(target) => Running::Capture(capture::open(target)?),
        };
        let key = StreamKey {
            member: self.room.me(),
            source,
        };
        let mut sources = self.sources.lock().await;
        sources.remove(&source);
        self.room.intent(Intent::Publish(source, info));
        let mut state = self.room.state();
        let listed = tokio::time::timeout(PUBLISH_WAIT, state.wait_for(|s| s.is_published(key)));
        if let Ok(r) = listed.await {
            r.map_err(|_| anyhow!("the room closed"))?;
        } else {
            // A host that lists it late must not keep a source that never sends.
            self.room.intent(Intent::Unpublish(source));
            bail!(
                "the host did not list source {} within {} s",
                source.0,
                PUBLISH_WAIT.as_secs()
            );
        }
        let (room, sent) = (self.room.clone(), self.sent.clone());
        let worker = Worker::spawn("mosh-source", move |stop| {
            run_source(&room, source, running, &sent, stop)
        })?;
        sources.insert(source, worker);
        Ok(())
    }

    pub async fn unpublish(&self, source: SourceId) {
        let mut sources = self.sources.lock().await;
        drop(sources.remove(&source));
        self.room.intent(Intent::Unpublish(source));
    }

    pub fn listen(&self, listen: Listen) {
        self.listen.send_replace(listen);
    }

    pub fn room(&self) -> &Room {
        &self.room
    }

    pub fn stats(&self) -> SessionStats {
        SessionStats {
            streams: self.sink.streams(),
            device_underruns: self.sink.device_underruns(),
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
            ..
        } = self;
        drop(sources);
        for mut task in tasks {
            task.0.abort();
            let _ = (&mut task.0).await;
        }
        drop(sink);
        // The tasks and source threads held the other `Arc`s. If one lingers, dropping the
        // last handle still tears the room down.
        if let Ok(room) = Arc::try_unwrap(room) {
            room.leave().await;
        }
    }
}

/// Subscribes to `subscription_set` whenever the listen mode or the room state changes it.
async fn follow(room: Arc<Room>, mut listen: watch::Receiver<Listen>, sink: Arc<Sink>) {
    let mut state = room.state();
    let mut applied = Vec::new();
    loop {
        let want = subscription_set(
            &listen.borrow_and_update(),
            &state.borrow_and_update(),
            room.me(),
        );
        let mut pending = false;
        if want != applied {
            if room.subscribe(want.clone()) {
                sink.subscribe(&want);
                applied = want;
            } else {
                pending = true;
            }
        }
        tokio::select! {
            r = state.changed() => if r.is_err() { return },
            r = listen.changed() => if r.is_err() { return },
            _ = tokio::time::sleep(SUBSCRIBE_RETRY), if pending => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_audio::receive::TARGET_FRAMES;
    use mosh_core::ids::PeerId;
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
            join(&mut s, PeerId([i; 32]), format!("m{i}")).unwrap();
        }
        for (m, src) in [(0, 0), (1, 0), (1, 3), (2, 1)] {
            let info = SourceInfo {
                label: "x".into(),
                kind: SourceKind::System,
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
        s.stage = None;
        assert!(subscription_set(&Listen::Stage, &s, ME).is_empty());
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

    #[test]
    fn a_packet_that_arrives_after_its_unsubscribe_makes_no_player() {
        let path = std::env::temp_dir().join(format!("mosh-late-{}.wav", std::process::id()));
        let sink = Sink::open(Output::Wav(path.clone())).unwrap();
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

    /// Runs `wav_loop` on a clock that started `lag` ago, with one packet per 20 ms stamped over that time and a
    /// 440 Hz burst in the one at 1 s. Returns where the burst starts in the file, in ms.
    fn late_wav_onset(lag: Duration) -> Option<f64> {
        let path = std::env::temp_dir().join(format!(
            "mosh-lag-{}-{}.wav",
            std::process::id(),
            lag.as_millis()
        ));
        let start = Instant::now() - lag;
        let stream = key(1, 0);
        let (tx, rx) = mpsc::channel();
        let cmd = Cmd::Subscribe(vec![stream]);
        tx.send(Arrived { at: start, cmd }).unwrap();
        let mut sender = Sender::new(0);
        for k in 0..lag.as_millis() as u32 / 20 {
            let at = start + Duration::from_millis(20) * k;
            let pcm: Vec<f32> = (0..FRAME_SAMPLES)
                .flat_map(|i| {
                    let phase = i as f32 * 440.0 / SAMPLE_RATE as f32 * std::f32::consts::TAU;
                    [if k == 50 { phase.sin() * 0.5 } else { 0.0 }; CHANNELS]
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
        let worker = Worker::spawn("test-wav", move |stop| {
            wav_loop(mixer, rx, wav, &SharedStats::default(), stop, start)
        })
        .unwrap();
        // 1.5 s of audio, which the thread writes while it catches up.
        let want = 44 + 3 * u64::from(SAMPLE_RATE) * 2 * CHANNELS as u64 / 2;
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::fs::metadata(&path).unwrap().len() < want {
            assert!(Instant::now() < deadline, "the WAV never reached 1.5 s");
            thread::sleep(MIX_BLOCK);
        }
        drop(worker);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        bytes[44..]
            .as_chunks::<4>()
            .0
            .iter()
            .position(|f| i16::from_le_bytes([f[0], f[1]]).unsigned_abs() > 5_000)
            .map(|i| i as f64 * 1000.0 / f64::from(SAMPLE_RATE))
    }

    #[test]
    fn a_wav_thread_that_runs_late_renders_what_an_on_time_one_would() {
        // The clock started 2 s ago, so the thread renders its first 200 blocks at once.
        let onset = late_wav_onset(Duration::from_secs(2));
        let on_time = 1_000.0 + TARGET_FRAMES as f64 * 1_000.0 / f64::from(SAMPLE_RATE);
        assert!(
            onset.is_some_and(|ms| (ms - on_time).abs() <= 50.0),
            "burst sent at 1000 ms played at {onset:?} ms"
        );
    }

    #[test]
    fn a_wav_thread_far_behind_its_clock_stops_holding_packets_back() {
        // The burst is older than `WAV_MAX_LAG` when the thread starts, so it reaches the mixer with the packets
        // around it and is skipped as a backlog.
        let onset = late_wav_onset(WAV_MAX_LAG + Duration::from_secs(2));
        assert_eq!(onset, None, "the burst played at {onset:?} ms");
    }

    #[test]
    fn tone_range() {
        for hz in [0.0, -1.0, f32::NAN, f32::INFINITY, 30_000.0] {
            assert!(!tone_ok(hz), "{hz}");
        }
        assert!(tone_ok(440.0));
    }
}
