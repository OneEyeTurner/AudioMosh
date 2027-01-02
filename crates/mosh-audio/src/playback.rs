//! Output device: a real-time callback fed from an SPSC ring by a mix thread.
#![cfg_attr(not(test), deny(clippy::print_stderr, clippy::print_stdout))]

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use mosh_core::ids::StreamKey;
use mosh_core::wire::{CHANNELS, MAX_STAGE};
use rtrb::{Consumer, Producer, RingBuffer};
use thiserror::Error;

use crate::levels::Reading;
use crate::limits::{self, OpenStream};
use crate::receive::{Measured, Mixer, ReceiveError, SeatLevels, StreamStats};
use crate::silencing::tap::{Request, Unanswered};

/// Ring depth in 10 ms mix blocks when the device period is small.
const RING_BLOCKS: usize = 4;
/// The largest device period the ring holds twice. Native ALSA's default periods reach 2048 frames.
const MAX_PERIOD_FRAMES: usize = 8192;
const STATS_EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error("audio device: {0}")]
    Device(#[from] cpal::Error),
    #[error("no output device {0:?}")]
    NoDevice(String),
    #[error("no default output device")]
    NoDefaultDevice,
    #[error("unsupported sample format {0}")]
    SampleFormat(SampleFormat),
    #[error("device has no channels")]
    NoChannels,
    #[error(
        "shortcut: the device period of {0} frames is more than the output ring holds twice, raise MAX_PERIOD_FRAMES"
    )]
    Period(usize),
    #[error(transparent)]
    Receive(#[from] ReceiveError),
    #[error("mix thread: {0}")]
    Thread(#[from] std::io::Error),
    #[error(transparent)]
    Unanswered(#[from] Unanswered),
}

pub type Result<T> = std::result::Result<T, PlaybackError>;

/// IDs of the output devices, as `Playback::start` accepts them.
pub fn list_output_devices() -> Result<Vec<String>> {
    limits::list(Request::ListOutputs, list_here)?
}

fn list_here() -> Result<Vec<String>> {
    let host = cpal::default_host();
    Ok(host
        .output_devices()?
        .filter_map(|d| d.id().ok())
        .map(|id| id.to_string())
        .collect())
}

/// Whether this process's sound goes to a Bluetooth output now. `None` when that is not known: while
/// nothing plays, behind a virtual sink such as an equalizer's, without PipeWire, and always on
/// macOS and Windows. Blocks for up to 2 s, so never call it on an audio thread.
pub fn wireless() -> Option<bool> {
    #[cfg(target_os = "linux")]
    return crate::capture::linux::own_output_wireless(Duration::from_secs(1)).unwrap_or(None);
    #[cfg(not(target_os = "linux"))]
    None
}

enum Command {
    Packet(StreamKey, u32, Vec<u8>),
    Gain(StreamKey, f32),
    Target(StreamKey, usize),
    Subscribe(Vec<StreamKey>),
    Analyze(Measured),
}

type SharedStats = Arc<Mutex<Vec<(StreamKey, StreamStats)>>>;

/// Feeds the mix thread. Cheap to clone and safe to move to any thread.
#[derive(Clone)]
pub struct PlaybackHandle {
    commands: Sender<Command>,
    stats: SharedStats,
    levels: Arc<SeatLevels>,
    rendered: Arc<AtomicU64>,
    device_underruns: Arc<AtomicU64>,
    device_errors: Arc<AtomicU64>,
    ring_ms: f64,
    device_us: Arc<AtomicU32>,
}

impl PlaybackHandle {
    // A send fails only after `Playback` is dropped, when nothing is left to play.
    pub fn push_packet(&self, stream: StreamKey, seq: u32, payload: Vec<u8>) {
        let _ = self.commands.send(Command::Packet(stream, seq, payload));
    }

    pub fn set_gain(&self, stream: StreamKey, gain: f32) {
        let _ = self.commands.send(Command::Gain(stream, gain));
    }

    /// Moves a subscribed stream's buffer target. See [`Mixer::set_target`].
    pub fn set_target(&self, stream: StreamKey, frames: usize) {
        let _ = self.commands.send(Command::Target(stream, frames));
    }

    /// Plays only these streams. Packets for any other stream are dropped.
    pub fn subscribe(&self, streams: &[StreamKey]) {
        let _ = self.commands.send(Command::Subscribe(streams.to_vec()));
    }

    /// Measures the band levels of `streams`, one per seat, or of silence for a `None`. See [`Mixer::analyze`].
    pub fn analyze(&self, streams: Measured) {
        let _ = self.commands.send(Command::Analyze(streams));
    }

    /// Each seat's band levels and beat count as the mix thread last rendered them. Lock-free.
    pub fn levels(&self) -> [Reading; MAX_STAGE] {
        std::array::from_fn(|i| self.levels[i].load())
    }

    /// Per-stream stats, refreshed about every 100 ms.
    pub fn stats(&self) -> Vec<(StreamKey, StreamStats)> {
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The 10 ms blocks the output took so far, silent ones too. It stands still when the device
    /// takes no more. Lock-free.
    pub fn rendered(&self) -> u64 {
        self.rendered.load(Ordering::Relaxed)
    }

    /// Output callbacks that found the ring empty.
    pub fn device_underruns(&self) -> u64 {
        self.device_underruns.load(Ordering::Relaxed)
    }

    /// How long a block waits between the mix thread and the speaker, in ms: the ring's depth,
    /// plus the device's latency as the output callback last read it from its timestamps.
    /// Lock-free.
    pub fn output_ms(&self) -> f64 {
        self.ring_ms + f64::from(self.device_us.load(Ordering::Relaxed)) / 1_000.0
    }

    /// Errors the output device reported, such as ALSA xruns.
    pub fn device_errors(&self) -> u64 {
        self.device_errors.load(Ordering::Relaxed)
    }
}

/// Owns the output stream and the mix thread. Dropping it stops both.
pub struct Playback {
    /// Held only to play until this drops, after the mix thread has ended.
    _stream: OpenStream,
    stop: Arc<AtomicBool>,
    mix: Option<JoinHandle<()>>,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.mix.take() {
            let _ = t.join();
        }
    }
}

impl Playback {
    /// Opens `device` (an ID from `list_output_devices`) or the default output device, and starts playing.
    pub fn start(device: Option<&str>) -> Result<(Playback, PlaybackHandle)> {
        let device = device.map(str::to_owned);
        limits::open_output(move || Playback::start_here(device.as_deref()))?
    }

    fn start_here(device: Option<&str>) -> Result<(Playback, PlaybackHandle)> {
        let host = cpal::default_host();
        let dev = match device {
            Some(name) => name
                .parse()
                .ok()
                .and_then(|id| host.device_by_id(&id))
                .ok_or_else(|| PlaybackError::NoDevice(name.to_owned()))?,
            None => host
                .default_output_device()
                .ok_or(PlaybackError::NoDefaultDevice)?,
        };
        let supported = dev.default_output_config()?;
        let (format, config) = (supported.sample_format(), supported.config());
        if config.channels == 0 {
            return Err(PlaybackError::NoChannels);
        }
        let mixer = Mixer::new(config.sample_rate)?;
        let levels = mixer.levels();
        let rendered = mixer.rendered();
        let block_frames = mixer.block_frames();
        let (producer, consumer) = RingBuffer::<f32>::new(ring_capacity(block_frames));
        let device_underruns = Arc::new(AtomicU64::new(0));
        let device_errors = Arc::new(AtomicU64::new(0));
        let device_us = Arc::new(AtomicU32::new(0));
        let counters = (&device_underruns, &device_errors, &device_us);

        let stream = match format {
            SampleFormat::F32 => build::<f32>(&dev, config, consumer, counters)?,
            SampleFormat::I16 => build::<i16>(&dev, config, consumer, counters)?,
            SampleFormat::I32 => build::<i32>(&dev, config, consumer, counters)?,
            SampleFormat::U16 => build::<u16>(&dev, config, consumer, counters)?,
            other => return Err(PlaybackError::SampleFormat(other)),
        };
        let depth = ring_depth(stream.buffer_size().ok(), block_frames)?;

        let (commands, rx) = mpsc::channel();
        let stats = SharedStats::default();
        let stop = Arc::new(AtomicBool::new(false));
        let mix = {
            let (stats, stop) = (stats.clone(), stop.clone());
            thread::Builder::new()
                .name("mosh-mix".into())
                .spawn(move || mix_loop(mixer, rx, producer, depth, stats, stop))?
        };
        let played = stream.play();
        let playback = Playback {
            _stream: OpenStream::new(stream),
            stop,
            mix: Some(mix),
        };
        // If play failed, dropping `playback` stops and joins the mix thread.
        played?;
        let handle = PlaybackHandle {
            commands,
            stats,
            levels,
            rendered,
            device_underruns,
            device_errors,
            ring_ms: (depth / CHANNELS) as f64 * 1_000.0 / f64::from(config.sample_rate),
            device_us,
        };
        Ok((playback, handle))
    }
}

fn build<T>(
    dev: &cpal::Device,
    config: StreamConfig,
    mut ring: Consumer<f32>,
    (underruns, errors, device_us): (&Arc<AtomicU64>, &Arc<AtomicU64>, &Arc<AtomicU32>),
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let (underruns, errors, device_us) = (underruns.clone(), errors.clone(), device_us.clone());
    let stream = dev.build_output_stream(
        config,
        move |data: &mut [T], info| {
            // An atomic store: nothing here locks, allocates or blocks.
            let stamp = info.timestamp();
            let us = stamp.playback.duration_since(stamp.callback).as_micros();
            device_us.store(us.min(u128::from(u32::MAX)) as u32, Ordering::Relaxed);
            if !fill(data, channels, &mut ring) {
                underruns.fetch_add(1, Ordering::Relaxed);
            }
        },
        // Runs on the audio thread: count, and let `PlaybackHandle::device_errors` report it.
        move |_| {
            errors.fetch_add(1, Ordering::Relaxed);
        },
        None,
    )?;
    Ok(stream)
}

/// Fills `data` (`channels` samples per frame) from the stereo ring, with silence where it runs dry.
/// Returns false if it ran dry. Real-time: no locks, allocation or blocking in here.
fn fill<T: SizedSample + FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    ring: &mut Consumer<f32>,
) -> bool {
    let mut dry = false;
    for frame in data.chunks_exact_mut(channels) {
        // Pop a frame only when it is whole, else a block committed between the two pops shifts L into R for good.
        let (l, r) = if ring.slots() >= CHANNELS {
            (ring.pop().unwrap_or(0.0), ring.pop().unwrap_or(0.0))
        } else {
            dry = true;
            (0.0, 0.0)
        };
        for (c, out) in frame.iter_mut().enumerate() {
            let v = match (channels, c) {
                (1, _) => (l + r) * 0.5,
                (_, 0) => l,
                (_, 1) => r,
                _ => 0.0,
            };
            *out = T::from_sample(v);
        }
    }
    !dry
}

/// Ring size in samples for mix blocks of `block_frames`.
fn ring_capacity(block_frames: usize) -> usize {
    (2 * MAX_PERIOD_FRAMES).max(RING_BLOCKS * block_frames) * CHANNELS
}

/// Samples the mix thread keeps in the ring: two device periods, so every callback finds a full period, and at least
/// `RING_BLOCKS` blocks, the latency when the period is smaller or unknown.
fn ring_depth(period_frames: Option<u32>, block_frames: usize) -> Result<usize> {
    let period = period_frames.map_or(0, |p| p as usize);
    if period > MAX_PERIOD_FRAMES {
        return Err(PlaybackError::Period(period));
    }
    Ok((2 * period).max(RING_BLOCKS * block_frames) * CHANNELS)
}

/// Mixes one block into the ring if it then holds at most `depth` samples. Returns false when there is no room.
fn mix_block(mixer: &mut Mixer, ring: &mut Producer<f32>, block: &mut [f32], depth: usize) -> bool {
    if ring.buffer().capacity() - ring.slots() + block.len() > depth {
        return false;
    }
    mixer.render(block);
    if let Ok(mut chunk) = ring.write_chunk(block.len()) {
        let (a, b) = chunk.as_mut_slices();
        a.copy_from_slice(&block[..a.len()]);
        b.copy_from_slice(&block[a.len()..]);
        chunk.commit_all();
    }
    true
}

fn mix_loop(
    mut mixer: Mixer,
    commands: Receiver<Command>,
    mut ring: Producer<f32>,
    depth: usize,
    stats: SharedStats,
    stop: Arc<AtomicBool>,
) {
    let mut block = vec![0.0; mixer.block_frames() * CHANNELS];
    let mut last_stats = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        loop {
            match commands.try_recv() {
                Ok(Command::Packet(s, seq, p)) => mixer.push_packet(s, seq, p),
                Ok(Command::Gain(s, g)) => mixer.set_gain(s, g),
                Ok(Command::Target(s, frames)) => mixer.set_target(s, frames),
                Ok(Command::Subscribe(streams)) => mixer.subscribe(&streams),
                Ok(Command::Analyze(streams)) => mixer.analyze(streams),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if last_stats.elapsed() >= STATS_EVERY {
            *stats.lock().unwrap_or_else(|e| e.into_inner()) = mixer.stats();
            last_stats = Instant::now();
        }
        if !mix_block(&mut mixer, &mut ring, &mut block, depth) {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testutil::sine_stereo;
    use crate::send::Sender;
    use mosh_core::ids::{MemberIdx, SourceId};

    #[test]
    fn half_a_frame_stays_in_the_ring_so_left_and_right_stay_paired() {
        let (mut mix, mut ring) = RingBuffer::<f32>::new(8);
        // The callback runs while the ring holds only a left sample.
        mix.push(1.0).unwrap();
        let mut out = [9.0f32; 2];
        assert!(!fill(&mut out, 2, &mut ring), "ran dry");
        assert_eq!(out, [0.0, 0.0]);
        for s in [-1.0, 2.0, -2.0] {
            mix.push(s).unwrap();
        }
        let mut out = [0.0f32; 4];
        assert!(fill(&mut out, 2, &mut ring));
        assert_eq!(out, [1.0, -1.0, 2.0, -2.0]);
    }

    #[test]
    fn the_ring_covers_a_2048_frame_alsa_period_and_keeps_40_ms_for_small_ones() {
        let mut mixer = Mixer::new(48_000).unwrap();
        let frames = mixer.block_frames();
        let (mut mix, mut ring) = RingBuffer::<f32>::new(ring_capacity(frames));
        let depth = ring_depth(Some(2048), frames).unwrap();
        let (mut block, mut period) = (vec![0.0; frames * CHANNELS], vec![0.0f32; 2048 * CHANNELS]);
        // The mix thread tops the ring up between callbacks.
        for _ in 0..10 {
            let mut blocks = 0;
            while mix_block(&mut mixer, &mut mix, &mut block, depth) {
                blocks += 1;
                assert!(blocks <= depth / block.len(), "the ring never filled");
            }
            assert!(
                fill(&mut period, CHANNELS, &mut ring),
                "a 2048-frame callback ran dry"
            );
        }
        let small = 4 * frames * CHANNELS;
        assert_eq!(ring_depth(Some(256), frames).unwrap(), small);
        assert_eq!(ring_depth(None, frames).unwrap(), small);
        assert!(matches!(
            ring_depth(Some(1 << 20), frames),
            Err(PlaybackError::Period(_))
        ));
    }

    /// Opens the device named by `MOSH_TEST_DEVICE`, waits 6 s so a caller can check the routing, then streams 6 s of
    /// a 440 Hz tone through the mixer. The tone plays only if `MOSH_TEST_TONE` is set, otherwise it is silence.
    /// Point the device at something that cannot reach the speakers, for example `PULSE_SINK=<null sink>` with `alsa:pulse`.
    #[test]
    #[ignore]
    fn live_tone() {
        // Before anything opens a device: cpal opens each ALSA PCM to list the output devices.
        // Discord's screen share with audio links `discord_capture` nodes to every new stream,
        // null-sink streams included, so a test stream would reach the owner's Discord call.
        assert!(
            !crate::capture::discord_share_active(),
            "refusing to play test audio: a Discord screen share with audio may be capturing \
             every output stream, or this OS cannot tell. Stop any screen share and rerun."
        );
        let Ok(device) = std::env::var("MOSH_TEST_DEVICE") else {
            println!(
                "skipped: set MOSH_TEST_DEVICE to a silent output device, one of {:?}",
                list_output_devices()
            );
            return;
        };
        let (_playback, handle) = Playback::start(Some(&device)).unwrap();
        let key = StreamKey {
            member: MemberIdx(1),
            source: SourceId(0),
        };
        handle.subscribe(&[key]);
        // Silent lead-in: check where the stream is routed before any sound plays.
        thread::sleep(Duration::from_secs(6));
        let tone = std::env::var_os("MOSH_TEST_TONE").is_some();
        let mut sender = Sender::new(0);
        let start = Instant::now();
        for k in 0..300usize {
            let amp = if tone { 0.5 } else { 0.0 };
            let pcm = sine_stereo(440.0, 48_000.0, amp, k * 960, 960);
            sender.push(&pcm, |seq, p| handle.push_packet(key, seq, p.to_vec()));
            thread::sleep(
                (start + Duration::from_millis(20 * (k as u64 + 1)))
                    .saturating_duration_since(Instant::now()),
            );
        }
        println!(
            "stats: {:?}, device underruns {}, device errors {}",
            handle.stats(),
            handle.device_underruns(),
            handle.device_errors()
        );
    }
}
