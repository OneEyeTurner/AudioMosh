//! The real-time half of the macOS capture: turns the buffers Core Audio hands over into 48 kHz
//! interleaved stereo in the ring. After `Pipe::new`, nothing here locks, allocates or blocks.

use crate::capture::CaptureError;
use rtrb::Producer;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const OUT_RATE: f64 = 48_000.0;
const CHANNELS: usize = 2;
/// Rates the resampler is built for.
const RATES: std::ops::RangeInclusive<f64> = 8_000.0..=384_000.0;
/// Frames staged per write when the tap already runs at 48 kHz.
const DIRECT_FRAMES: usize = 1024;

/// One IO cycle of input, in whichever layout Core Audio chose.
#[derive(Debug, Clone, Copy)]
pub enum Block<'a> {
    /// One buffer of frames, `channels` samples each. Only the first two channels are kept.
    Interleaved { data: &'a [f32], channels: usize },
    /// One buffer per channel. A missing right channel repeats the left.
    Planar {
        left: &'a [f32],
        right: Option<&'a [f32]>,
    },
}

impl Block<'_> {
    fn frames(&self) -> usize {
        match *self {
            Block::Interleaved { data, channels } => data.len() / channels.max(1),
            Block::Planar { left, right } => right.map_or(left.len(), |r| r.len().min(left.len())),
        }
    }

    /// `i` must be below `frames()`.
    fn frame(&self, i: usize) -> (f32, f32) {
        match *self {
            Block::Interleaved { data, channels } => {
                let channels = channels.max(1);
                let left = data[i * channels];
                (
                    left,
                    if channels > 1 {
                        data[i * channels + 1]
                    } else {
                        left
                    },
                )
            }
            Block::Planar { left, right } => (left[i], right.map_or(left[i], |r| r[i])),
        }
    }
}

struct Resample {
    resampler: Async<f32>,
    out: Vec<f32>,
}

/// Block in, 48 kHz stereo out. Everything is allocated up front.
pub struct Pipe {
    ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
    /// Interleaved stereo at the tap's rate. With a resampler it holds exactly one of its chunks.
    stage: Vec<f32>,
    filled: usize,
    resample: Option<Resample>,
}

impl Pipe {
    /// `rate` is the tap's sample rate.
    pub fn new(
        rate: f64,
        ring: Producer<f32>,
        dropped: Arc<AtomicU64>,
    ) -> Result<Self, CaptureError> {
        if !RATES.contains(&rate) {
            return Err(CaptureError::Backend(format!(
                "unsupported tap rate {rate} Hz"
            )));
        }
        let (stage, resample) = if rate == OUT_RATE {
            (vec![0.0; DIRECT_FRAMES * CHANNELS], None)
        } else {
            // Chunks of 10 ms, as in the receive pipeline.
            let chunk = (rate / 100.0).round() as usize;
            let params = SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: Some(0.95),
                oversampling_factor: 128,
                interpolation: SincInterpolationType::Linear,
                window: WindowFunction::BlackmanHarris2,
            };
            let resampler = Async::<f32>::new_sinc(
                OUT_RATE / rate,
                1.0,
                &params,
                chunk,
                CHANNELS,
                FixedAsync::Input,
            )
            .map_err(|e| CaptureError::Backend(format!("resampler: {e}")))?;
            let out = vec![0.0; resampler.output_frames_max() * CHANNELS];
            (
                vec![0.0; chunk * CHANNELS],
                Some(Resample { resampler, out }),
            )
        };
        Ok(Self {
            ring,
            dropped,
            stage,
            filled: 0,
            resample,
        })
    }

    /// Real-time: no locks, no allocation. When the ring is full the newest samples are dropped,
    /// always in whole stereo frames.
    pub fn push(&mut self, block: Block<'_>) {
        for i in 0..block.frames() {
            let (left, right) = block.frame(i);
            self.stage[self.filled] = left;
            self.stage[self.filled + 1] = right;
            self.filled += CHANNELS;
            if self.filled == self.stage.len() {
                self.emit();
            }
        }
        // Without a resampler the stage is no unit of work, so nothing waits for it to fill.
        if self.resample.is_none() {
            self.emit();
        }
    }

    fn emit(&mut self) {
        let samples = std::mem::take(&mut self.filled);
        if samples == 0 {
            return;
        }
        let Some(rs) = &mut self.resample else {
            write(&mut self.ring, &self.dropped, &self.stage[..samples]);
            return;
        };
        let frames = samples / CHANNELS;
        let want = rs.resampler.output_frames_next();
        let done = match (
            InterleavedSlice::new(&self.stage, CHANNELS, frames),
            InterleavedSlice::new_mut(&mut rs.out, CHANNELS, want),
        ) {
            (Ok(input), Ok(mut output)) => rs
                .resampler
                .process_into_buffer(&input, &mut output, None)
                .ok(),
            _ => None,
        };
        match done {
            Some((_, written)) => {
                write(&mut self.ring, &self.dropped, &rs.out[..written * CHANNELS])
            }
            None => {
                self.dropped.fetch_add(samples as u64, Ordering::Relaxed);
            }
        }
    }
}

fn write(ring: &mut Producer<f32>, dropped: &AtomicU64, samples: &[f32]) {
    let n = ring.slots().min(samples.len()) & !1;
    if let Ok(chunk) = ring.write_chunk_uninit(n) {
        chunk.fill_from_iter(samples[..n].iter().copied());
    }
    if samples.len() > n {
        dropped.fetch_add((samples.len() - n) as u64, Ordering::Relaxed);
    }
}

/// Amplitude of the `hz` component of a signal sampled at `rate`, by the Goertzel recurrence.
#[cfg(test)]
pub(super) fn tone(samples: &[f32], hz: f32, rate: f32) -> f32 {
    let w = std::f32::consts::TAU * hz / rate;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &x in samples {
        let s = x + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    2.0 * (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0).sqrt() / samples.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe(rate: f64, capacity: usize) -> (Pipe, rtrb::Consumer<f32>, Arc<AtomicU64>) {
        let (producer, consumer) = rtrb::RingBuffer::new(capacity);
        let dropped = Arc::new(AtomicU64::new(0));
        let pipe = Pipe::new(rate, producer, dropped.clone()).unwrap();
        (pipe, consumer, dropped)
    }

    fn drain(consumer: &mut rtrb::Consumer<f32>) -> Vec<f32> {
        let n = consumer.slots();
        let chunk = consumer.read_chunk(n).unwrap();
        let (a, b) = chunk.as_slices();
        let all = [a, b].concat();
        chunk.commit_all();
        all
    }

    #[test]
    fn interleaved_stereo_passes_through_at_48k() {
        let (mut pipe, mut rx, dropped) = pipe(48_000.0, 64);
        let data = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
        pipe.push(Block::Interleaved {
            data: &data,
            channels: 2,
        });
        assert_eq!(drain(&mut rx), data);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn planar_mono_and_wide_layouts_become_stereo() {
        let (mut pipe, mut rx, _) = pipe(48_000.0, 64);
        pipe.push(Block::Planar {
            left: &[1.0, 2.0],
            right: Some(&[3.0, 4.0]),
        });
        pipe.push(Block::Planar {
            left: &[5.0],
            right: None,
        });
        pipe.push(Block::Interleaved {
            data: &[6.0, 7.0],
            channels: 1,
        });
        pipe.push(Block::Interleaved {
            data: &[8.0, 9.0, 10.0, 11.0, 12.0, 13.0],
            channels: 3,
        });
        assert_eq!(
            drain(&mut rx),
            [
                1.0, 3.0, 2.0, 4.0, 5.0, 5.0, 6.0, 6.0, 7.0, 7.0, 8.0, 9.0, 11.0, 12.0
            ]
        );
    }

    #[test]
    fn empty_and_ragged_blocks_write_nothing_extra() {
        let (mut pipe, mut rx, dropped) = pipe(48_000.0, 64);
        pipe.push(Block::Interleaved {
            data: &[],
            channels: 2,
        });
        pipe.push(Block::Planar {
            left: &[1.0, 2.0, 3.0],
            right: Some(&[4.0]),
        });
        assert_eq!(drain(&mut rx), [1.0, 4.0]);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_full_ring_counts_dropped_samples() {
        let (mut pipe, mut rx, dropped) = pipe(48_000.0, 8);
        let data = [0.5; 20];
        pipe.push(Block::Interleaved {
            data: &data,
            channels: 2,
        });
        assert_eq!(drain(&mut rx).len(), 8);
        assert_eq!(dropped.load(Ordering::Relaxed), 12);
    }

    #[test]
    fn other_rates_come_out_at_48k() {
        let (mut pipe, mut rx, dropped) = pipe(44_100.0, 200_000);
        let input: Vec<f32> = (0..44_100)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.5)
            .collect();
        // Odd block sizes, as an audio device would deliver them.
        for block in input.chunks(333) {
            pipe.push(Block::Planar {
                left: block,
                right: None,
            });
        }
        let out = drain(&mut rx);
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
        let frames = out.len() / 2;
        assert!(
            (47_000..=48_100).contains(&frames),
            "one second in gave {frames} frames"
        );
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let steady = &left[4_800..left.len() - 4_800];
        assert!(tone(steady, 440.0, 48_000.0) > 0.45);
        assert!(tone(steady, 600.0, 48_000.0) < 0.02);
    }

    #[test]
    fn unusable_rates_are_refused() {
        for rate in [0.0, 100.0, 1.0e6, f64::NAN] {
            let (producer, _) = rtrb::RingBuffer::new(8);
            assert!(Pipe::new(rate, producer, Arc::default()).is_err(), "{rate}");
        }
    }
}
