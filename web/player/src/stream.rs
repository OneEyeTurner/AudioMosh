use std::collections::VecDeque;

use mosh_core::playout::{DriftController, JitterBuffer, Next};
use mosh_core::wire::{CHANNELS, FRAME_SAMPLES, SAMPLE_RATE};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

use crate::mix::GainRamp;

pub const FRAME_LEN: usize = FRAME_SAMPLES * CHANNELS;
pub const BLOCK_FRAMES: usize = (DriftController::BLOCK_S * SAMPLE_RATE as f64) as usize;
const TARGET_FRAMES: usize = SAMPLE_RATE as usize / 5;
pub const TARGET_MS: u32 = TARGET_FRAMES as u32 * 1000 / SAMPLE_RATE;
const TARGET_PACKETS: u32 = (TARGET_FRAMES / FRAME_SAMPLES) as u32;
const FADE_FRAMES: usize = SAMPLE_RATE as usize / 200;
const FADE_LEN: usize = FADE_FRAMES * CHANNELS;
const SINC: SincInterpolationParameters = SincInterpolationParameters {
    sinc_len: 128,
    f_cutoff: Some(0.95),
    oversampling_factor: 128,
    interpolation: SincInterpolationType::Linear,
    window: WindowFunction::BlackmanHarris2,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    pub lost: u64,
    pub late: u64,
    pub stalls: u64,
}

/// One slot for a stream. It is built once, resampler and buffers included, and reused: a new
/// stream arrives on the audio thread, which must not build a resampler there.
pub struct Stream {
    /// The stream in the slot, or `None` for a free one.
    pub key: Option<u32>,
    pub gain: GainRamp,
    jitter: JitterBuffer,
    queue: VecDeque<f32>,
    drift: DriftController,
    resampler: Async<f32>,
    playing: bool,
    stalls: u64,
    tail: [f32; FADE_LEN],
    after_loss: bool,
    resample_in: Vec<f32>,
    resample_out: [f32; BLOCK_FRAMES * CHANNELS],
}

impl Stream {
    pub fn free() -> Self {
        let resampler =
            Async::<f32>::new_sinc(1.0, 1.1, &SINC, BLOCK_FRAMES, CHANNELS, FixedAsync::Output)
                .expect("constant resampler settings are valid");
        Self {
            key: None,
            gain: GainRamp::at(0.0),
            jitter: JitterBuffer::new(TARGET_PACKETS),
            queue: VecDeque::with_capacity((TARGET_FRAMES + 2 * FRAME_SAMPLES) * CHANNELS),
            drift: DriftController::new(TARGET_FRAMES, SAMPLE_RATE),
            playing: false,
            stalls: 0,
            tail: [0.0; FADE_LEN],
            after_loss: false,
            resample_in: vec![0.0; resampler.input_frames_max() * CHANNELS],
            resample_out: [0.0; BLOCK_FRAMES * CHANNELS],
            resampler,
        }
    }

    /// Takes the slot for `key`. Allocates nothing.
    pub fn assign(&mut self, key: u32, gain: f32) {
        self.key = Some(key);
        self.gain = GainRamp::at(gain);
        self.jitter = JitterBuffer::new(TARGET_PACKETS);
        self.queue.clear();
        self.drift = DriftController::new(TARGET_FRAMES, SAMPLE_RATE);
        self.playing = false;
        self.stalls = 0;
        self.tail = [0.0; FADE_LEN];
        self.after_loss = false;
    }

    /// Allocates the packet's bytes and nothing else.
    pub fn push(&mut self, seq: u32, pcm: &[f32; FRAME_LEN]) {
        let samples: Vec<[u8; 4]> = pcm.iter().map(|s| s.to_le_bytes()).collect();
        self.jitter.push(seq, samples.into_flattened());
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn set_gain(&mut self, gain: f32) {
        if self.playing {
            self.gain.set(gain);
        } else {
            self.gain.jump(gain);
        }
    }

    pub fn counts(&self) -> Counts {
        let jitter = self.jitter.stats();
        Counts {
            lost: jitter.lost,
            late: jitter.late,
            stalls: self.stalls,
        }
    }

    pub fn buffered_frames(&self) -> usize {
        self.queue.len() / CHANNELS + self.jitter.pending() as usize * FRAME_SAMPLES
    }

    pub fn error_ms(&self) -> f64 {
        self.drift.error_ms()
    }

    fn decode_ahead(&mut self) {
        while self.queue.len() / CHANNELS < TARGET_FRAMES + FRAME_SAMPLES {
            let queued = (self.queue.len() / CHANNELS / FRAME_SAMPLES) as u32;
            match self.jitter.pop(queued) {
                Next::NotYet => break,
                Next::Packet(p) => self.queue_frame(&p),
                Next::Lost => self.conceal(),
                // The payloads here are decoded sound, which no later one leans on: a skipped one is
                // dropped, as before the buffer handed them out.
                Next::Skipped(_) | Next::Resync => {}
            }
        }
    }

    fn queue_frame(&mut self, payload: &[u8]) {
        let fade = if self.after_loss { FADE_LEN } else { 0 };
        self.after_loss = false;
        for (i, bytes) in payload.as_chunks::<4>().0.iter().enumerate() {
            let mut s = f32::from_le_bytes(*bytes);
            if i < fade {
                s *= (i / CHANNELS) as f32 / FADE_FRAMES as f32;
            }
            if i >= FRAME_LEN - FADE_LEN {
                self.tail[i - (FRAME_LEN - FADE_LEN)] = s;
            }
            self.queue.push_back(s);
        }
    }

    fn conceal(&mut self) {
        for (i, frame) in self.tail.as_chunks::<CHANNELS>().0.iter().rev().enumerate() {
            let g = 1.0 - (i + 1) as f32 / FADE_FRAMES as f32;
            self.queue.extend(frame.map(|s| s * g));
        }
        self.queue
            .extend(std::iter::repeat_n(0.0, FRAME_LEN - FADE_LEN));
        self.tail = [0.0; FADE_LEN];
        self.after_loss = true;
    }

    pub fn render(&mut self, out: &mut [f32; BLOCK_FRAMES * CHANNELS]) {
        self.decode_ahead();
        let mut queued = self.queue.len() / CHANNELS;
        if !self.playing {
            if queued < TARGET_FRAMES {
                return;
            }
            let pending = self.jitter.pending() as usize * FRAME_SAMPLES;
            let excess = (queued + pending - TARGET_FRAMES).min(queued);
            self.queue.drain(..excess * CHANNELS);
            self.decode_ahead();
            queued = self.queue.len() / CHANNELS;
            if queued + self.jitter.pending() as usize * FRAME_SAMPLES < TARGET_FRAMES {
                return;
            }
            self.playing = true;
            self.drift = DriftController::new(TARGET_FRAMES, SAMPLE_RATE);
            self.resampler.reset();
        }
        let ratio = self.drift.update(queued);
        self.resampler
            .set_resample_ratio(ratio, true)
            .expect("drift ratio is within 0.5% of 1, inside the 10% bound");
        let need = self.resampler.input_frames_next();
        if queued < need {
            self.playing = false;
            self.stalls += 1;
            return;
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
        let mut output = InterleavedSlice::new_mut(&mut self.resample_out, CHANNELS, BLOCK_FRAMES)
            .expect("output buffer holds one block");
        let (_, written) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)
            .expect("buffers sized by the resampler");
        for (o, s) in out.as_chunks_mut::<CHANNELS>().0.iter_mut().zip(
            self.resample_out[..written * CHANNELS]
                .as_chunks::<CHANNELS>()
                .0,
        ) {
            let g = self.gain.next();
            for (o, s) in o.iter_mut().zip(s) {
                *o += s * g;
            }
        }
    }
}
