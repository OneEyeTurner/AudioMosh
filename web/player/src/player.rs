use mosh_core::wire::{CHANNELS, MAX_SEAT_LEVEL, MAX_STAGE, SAMPLE_RATE};

use crate::mix::{GainRamp, Limiter};
use crate::stream::{BLOCK_FRAMES, Counts, FRAME_LEN, Stream};

pub const QUANTUM: usize = 128;
pub const STATS_LEN: usize = 6;
/// Every seat can hold a stream while the streams that just left the stage still fade out.
const SLOTS: usize = 2 * MAX_STAGE;

/// One seat on stage. `level` is in percent.
#[derive(Debug, Clone, Copy, Default)]
pub struct Seat {
    pub key: u32,
    pub level: u8,
}

impl Seat {
    fn gain(self) -> f32 {
        f32::from(self.level.min(MAX_SEAT_LEVEL)) / f32::from(MAX_SEAT_LEVEL)
    }
}

pub struct Player {
    seats: [Seat; MAX_STAGE],
    seated: usize,
    streams: Vec<Stream>,
    gone: Counts,
    limiter: Limiter,
    volume: GainRamp,
    block: [f32; BLOCK_FRAMES * CHANNELS],
    read: usize,
    out: [f32; QUANTUM * CHANNELS],
    peak: f32,
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

impl Player {
    pub fn new() -> Self {
        Self {
            seats: [Seat::default(); MAX_STAGE],
            seated: 0,
            streams: (0..SLOTS).map(|_| Stream::free()).collect(),
            gone: Counts::default(),
            limiter: Limiter::new(),
            volume: GainRamp::at(1.0),
            block: [0.0; BLOCK_FRAMES * CHANNELS],
            read: BLOCK_FRAMES,
            out: [0.0; QUANTUM * CHANNELS],
            peak: 0.0,
        }
    }

    fn seat(&self, key: u32) -> Option<Seat> {
        self.seats[..self.seated]
            .iter()
            .find(|s| s.key == key)
            .copied()
    }

    /// Takes one decoded 20 ms frame. A frame of a stream not on stage is dropped.
    pub fn push(&mut self, key: u32, seq: u32, pcm: &[f32; FRAME_LEN]) {
        let Some(seat) = self.seat(key) else {
            return;
        };
        let at = self.slot(key).unwrap_or_else(|| self.take_slot(key, seat));
        self.streams[at].push(seq, pcm);
    }

    fn slot(&self, key: u32) -> Option<usize> {
        self.streams.iter().position(|s| s.key == Some(key))
    }

    fn take_slot(&mut self, key: u32, seat: Seat) -> usize {
        self.free_faded();
        // With every slot busy, one that fades out gives way: at most `MAX_STAGE` are seated.
        let at = self
            .streams
            .iter()
            .position(|s| s.key.is_none())
            .or_else(|| {
                self.streams
                    .iter()
                    .position(|s| s.key.is_some_and(|k| self.seat(k).is_none()))
            })
            .expect("more slots than seats");
        if self.streams[at].key.is_some() {
            add(&mut self.gone, self.streams[at].counts());
        }
        self.streams[at].assign(key, seat.gain());
        at
    }

    /// Replaces the stage, at most `MAX_STAGE` seats. A stream that left it fades out.
    pub fn set_stage(&mut self, seats: &[Seat]) {
        self.free_faded();
        self.seated = seats.len().min(MAX_STAGE);
        self.seats[..self.seated].copy_from_slice(&seats[..self.seated]);
        let seats = &self.seats[..self.seated];
        for stream in &mut self.streams {
            let seat = seats.iter().find(|s| Some(s.key) == stream.key);
            stream.set_gain(seat.map_or(0.0, |s| s.gain()));
        }
        self.free_faded();
    }

    fn free_faded(&mut self) {
        let seats = &self.seats[..self.seated];
        for stream in &mut self.streams {
            let Some(key) = stream.key else { continue };
            if seats.iter().any(|s| s.key == key) || (stream.playing() && !stream.gain.silent()) {
                continue;
            }
            add(&mut self.gone, stream.counts());
            stream.key = None;
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume
            .set(if volume > 0.0 { volume.min(1.0) } else { 0.0 });
    }

    /// Forgets every stream and its counts. The stage and the volume stay.
    pub fn reset(&mut self) {
        for stream in &mut self.streams {
            stream.key = None;
        }
        self.gone = Counts::default();
        self.limiter = Limiter::new();
        self.read = BLOCK_FRAMES;
        self.peak = 0.0;
    }

    fn mix_block(&mut self) {
        self.block.fill(0.0);
        for stream in self.streams.iter_mut().filter(|s| s.key.is_some()) {
            stream.render(&mut self.block);
        }
        for [l, r] in self.block.as_chunks_mut::<CHANNELS>().0 {
            let (a, b) = self.limiter.run(*l, *r);
            let v = self.volume.next();
            (*l, *r) = (a * v, b * v);
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
        self.read = 0;
    }

    /// The next 128 frames, 128 left samples then 128 right. Allocates nothing.
    pub fn render(&mut self) -> &[f32; QUANTUM * CHANNELS] {
        for i in 0..QUANTUM {
            if self.read == BLOCK_FRAMES {
                self.mix_block();
            }
            self.out[i] = self.block[self.read * CHANNELS];
            self.out[QUANTUM + i] = self.block[self.read * CHANNELS + 1];
            self.read += 1;
        }
        &self.out
    }

    /// `[buffered ms, frames lost, frames late, stalls, drift error ms, peak]`.
    /// Buffered and drift error are of the first seat that has a stream. The three counts are
    /// totals over all streams since the last reset. Peak is the loudest output sample since the
    /// last call.
    pub fn stats(&mut self) -> [f64; STATS_LEN] {
        let first = self.seats[..self.seated]
            .iter()
            .find_map(|seat| self.slot(seat.key))
            .map(|at| &self.streams[at]);
        let mut total = self.gone;
        for stream in self.streams.iter().filter(|s| s.key.is_some()) {
            add(&mut total, stream.counts());
        }
        let stats = [
            first.map_or(0.0, |s| {
                s.buffered_frames() as f64 * 1000.0 / f64::from(SAMPLE_RATE)
            }),
            total.lost as f64,
            total.late as f64,
            total.stalls as f64,
            first.map_or(0.0, Stream::error_ms),
            f64::from(self.peak),
        ];
        self.peak = 0.0;
        stats
    }
}

fn add(total: &mut Counts, more: Counts) {
    total.lost += more.lost;
    total.late += more.late;
    total.stalls += more.stalls;
}
