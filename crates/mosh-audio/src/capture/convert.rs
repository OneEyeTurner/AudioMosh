//! Turns captured blocks at any rate in `RATE_RANGE` into 48 kHz interleaved stereo in the ring.
//! After `Convert::new`, nothing here locks, allocates or blocks.

use super::CaptureError;
use crate::resample::{RATE_RANGE, SINC};
use cpal::{FromSample, Sample, SizedSample};
use mosh_core::wire::{CHANNELS, SAMPLE_RATE};
use rtrb::Producer;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, FixedAsync, Resampler};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Convert {
    ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
    resampler: Option<Async<f32>>,
    chunk: Vec<f32>,
    chunk_len: usize,
    out: Vec<f32>,
}

impl Convert {
    pub fn new(
        rate: u32,
        ring: Producer<f32>,
        dropped: Arc<AtomicU64>,
    ) -> Result<Self, CaptureError> {
        if !RATE_RANGE.contains(&rate) {
            return Err(CaptureError::Backend(format!(
                "unsupported capture rate {rate} Hz"
            )));
        }
        let chunk_frames = rate as usize / 100;
        let resampler = if rate == SAMPLE_RATE {
            None
        } else {
            Some(
                Async::<f32>::new_sinc(
                    f64::from(SAMPLE_RATE) / f64::from(rate),
                    1.0,
                    &SINC,
                    chunk_frames,
                    CHANNELS,
                    FixedAsync::Input,
                )
                .map_err(|e| CaptureError::Backend(format!("resampler: {e}")))?,
            )
        };
        let out_frames = resampler.as_ref().map_or(0, |r| r.output_frames_max());
        Ok(Self {
            ring,
            dropped,
            resampler,
            chunk: Vec::with_capacity(chunk_frames * CHANNELS),
            chunk_len: chunk_frames * CHANNELS,
            out: vec![0.0; out_frames * CHANNELS],
        })
    }

    /// Frames of `channels` interleaved samples. Mono feeds both sides, and past two channels
    /// only the first two count.
    pub fn push<T>(&mut self, data: &[T], channels: usize)
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        self.push_frames(data.chunks_exact(channels.max(1)).map(|frame| {
            let left = f32::from_sample(frame[0]);
            (left, frame.get(1).map_or(left, |&s| f32::from_sample(s)))
        }));
    }

    /// Left and right samples, from a block of any layout, planar included.
    pub fn push_frames(&mut self, frames: impl IntoIterator<Item = (f32, f32)>) {
        for (left, right) in frames {
            self.chunk.extend([left, right]);
            if self.chunk.len() == self.chunk_len {
                self.flush();
            }
        }
        if self.resampler.is_none() {
            self.flush();
        }
    }

    fn flush(&mut self) {
        match &mut self.resampler {
            None => write_ring(&mut self.ring, &self.dropped, &self.chunk),
            Some(r) => {
                let frames = self.chunk.len() / CHANNELS;
                let out_frames = self.out.len() / CHANNELS;
                let done = match (
                    InterleavedSlice::new(&self.chunk, CHANNELS, frames),
                    InterleavedSlice::new_mut(&mut self.out, CHANNELS, out_frames),
                ) {
                    (Ok(input), Ok(mut output)) => {
                        r.process_into_buffer(&input, &mut output, None).ok()
                    }
                    _ => None,
                };
                match done {
                    Some((_, written)) => write_ring(
                        &mut self.ring,
                        &self.dropped,
                        &self.out[..written * CHANNELS],
                    ),
                    None => {
                        self.dropped
                            .fetch_add(self.chunk.len() as u64, Ordering::Relaxed);
                    }
                }
            }
        }
        self.chunk.clear();
    }
}

pub fn write_ring(ring: &mut Producer<f32>, dropped: &AtomicU64, samples: &[f32]) {
    debug_assert!(samples.len().is_multiple_of(2), "whole stereo frames");
    let n = ring.slots().min(samples.len()) & !1;
    if let Ok(chunk) = ring.write_chunk_uninit(n) {
        chunk.fill_from_iter(samples[..n].iter().copied());
    }
    if samples.len() > n {
        dropped.fetch_add((samples.len() - n) as u64, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testutil::{left, peak, sine_stereo};

    fn run<T>(rate: u32, channels: usize, data: &[T], callback: usize) -> Vec<f32>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let (tx, mut rx) = rtrb::RingBuffer::new(1 << 18);
        let dropped = Arc::new(AtomicU64::new(0));
        let mut c = Convert::new(rate, tx, dropped.clone()).unwrap();
        for part in data.chunks(callback) {
            c.push(part, channels);
        }
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
        std::iter::from_fn(|| rx.pop().ok()).collect()
    }

    #[test]
    fn mono_feeds_both_channels() {
        assert_eq!(
            run(48_000, 1, &[0.25f32, -0.5, 1.0], 2),
            [0.25, 0.25, -0.5, -0.5, 1.0, 1.0]
        );
    }

    #[test]
    fn a_surround_device_contributes_its_front_pair() {
        let out = run(48_000, 4, &[1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], 8);
        assert_eq!(out, [1.0, 2.0, 5.0, 6.0]);
    }

    #[test]
    fn integer_samples_scale_to_full_range_floats() {
        let out = run(48_000, 2, &[i16::MIN, 0, i16::MAX, 16_384], 4);
        assert_eq!(out[..2], [-1.0, 0.0]);
        assert!(
            (out[2] - 1.0).abs() < 1e-4 && (out[3] - 0.5).abs() < 1e-4,
            "{out:?}"
        );
    }

    #[test]
    fn a_44100_hz_tone_comes_out_at_48000_hz_without_gaps() {
        let tone = sine_stereo(1_000.0, 44_100.0, 0.5, 0, 44_100);
        // Odd callback sizes, so a chunk spans several callbacks.
        let out = run(44_100, 2, &tone, 2 * 441 + 6);
        let frames = out.len() / 2;
        // One second in is one second out, less the resampler's chunk and filter delay.
        assert!((47_000..=48_000).contains(&frames), "{frames} frames");
        let (hz, amp) = peak(&left(&out[2 * 9_600..]), 48_000.0, 995.0, 1_005.0);
        assert!((hz - 1_000.0).abs() <= 1.0, "{hz} Hz");
        assert!((amp - 0.5).abs() < 0.02, "amplitude {amp}");
    }

    #[test]
    fn rejects_a_rate_the_resampler_is_not_built_for() {
        let (tx, _rx) = rtrb::RingBuffer::new(8);
        assert!(matches!(
            Convert::new(1_000, tx, Arc::new(AtomicU64::new(0))),
            Err(CaptureError::Backend(_))
        ));
    }

    #[test]
    fn a_full_ring_counts_the_dropped_samples_in_whole_frames() {
        let (mut tx, mut rx) = rtrb::RingBuffer::new(6);
        let dropped = AtomicU64::new(0);
        write_ring(&mut tx, &dropped, &[1.0, 2.0, 3.0, 4.0]);
        write_ring(&mut tx, &dropped, &[5.0, 6.0, 7.0, 8.0]);
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
        let got: Vec<f32> = std::iter::from_fn(|| rx.pop().ok()).collect();
        assert_eq!(got, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    }
}
