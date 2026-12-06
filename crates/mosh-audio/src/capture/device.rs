//! Input devices through `cpal`, for the OSes whose native capture module handles apps only
//! (macOS and Windows). Linux captures devices through PipeWire in its own module.
//!
//! The device callback converts what the device gives it to 48 kHz stereo `f32` and writes it to
//! the ring. It never locks, allocates or blocks: every buffer is sized in `Convert::new`.

use super::{CaptureError, write_ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use mosh_core::wire::{CHANNELS, SAMPLE_RATE};
use rtrb::Producer;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Device rates the resampler is built for. Chunks are 10 ms, so the rate also sizes the buffers.
const RATE_RANGE: std::ops::RangeInclusive<u32> = 8_000..=384_000;

fn backend(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Backend(e.to_string())
}

/// IDs of the input devices, as `open` accepts them (the same IDs as `playback::list_output_devices`).
pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    let host = cpal::default_host();
    Ok(host
        .input_devices()
        .map_err(backend)?
        .filter_map(|d| d.id().ok())
        .map(|id| id.to_string())
        .collect())
}

/// Turns the samples of device callbacks into blocks of 48 kHz interleaved stereo. A mono device
/// feeds both channels, and a device with more than two channels contributes its first two.
struct Convert {
    channels: usize,
    /// `None` when the device already runs at 48 kHz.
    resampler: Option<Async<f32>>,
    /// Stereo at the device rate. It fills to `chunk_len`, which is one resampler chunk.
    chunk: Vec<f32>,
    chunk_len: usize,
    out: Vec<f32>,
}

impl Convert {
    fn new(channels: u16, rate: u32) -> Result<Self, CaptureError> {
        if channels == 0 {
            return Err(CaptureError::Backend("device has no channels".into()));
        }
        if !RATE_RANGE.contains(&rate) {
            return Err(CaptureError::Backend(format!(
                "unsupported device rate {rate} Hz"
            )));
        }
        let chunk_frames = rate as usize / 100;
        let resampler = if rate == SAMPLE_RATE {
            None
        } else {
            let params = SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: Some(0.95),
                oversampling_factor: 128,
                interpolation: SincInterpolationType::Linear,
                window: WindowFunction::BlackmanHarris2,
            };
            Some(
                Async::<f32>::new_sinc(
                    f64::from(SAMPLE_RATE) / f64::from(rate),
                    1.0,
                    &params,
                    chunk_frames,
                    CHANNELS,
                    FixedAsync::Input,
                )
                .map_err(backend)?,
            )
        };
        let out_frames = resampler.as_ref().map_or(0, |r| r.output_frames_max());
        Ok(Self {
            channels: usize::from(channels),
            resampler,
            chunk: Vec::with_capacity(chunk_frames * CHANNELS),
            chunk_len: chunk_frames * CHANNELS,
            out: vec![0.0; out_frames * CHANNELS],
        })
    }

    /// Calls `emit` with each block of 48 kHz stereo that `data` completes. Without a resampler
    /// every call to `push` emits its own block.
    fn push<T>(&mut self, data: &[T], mut emit: impl FnMut(&[f32]))
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        for frame in data.chunks_exact(self.channels) {
            let left = f32::from_sample(frame[0]);
            let right = frame.get(1).map_or(left, |&s| f32::from_sample(s));
            self.chunk.extend([left, right]);
            if self.chunk.len() == self.chunk_len {
                self.flush(&mut emit);
            }
        }
        if self.resampler.is_none() {
            self.flush(&mut emit);
        }
    }

    fn flush(&mut self, emit: &mut impl FnMut(&[f32])) {
        match &mut self.resampler {
            None => emit(&self.chunk),
            Some(r) => {
                let frames = self.chunk.len() / CHANNELS;
                let out_frames = self.out.len() / CHANNELS;
                // Both adapters are sized by the resampler, so these cannot fail. If they ever did,
                // the chunk is lost rather than panicking in the audio callback.
                if let (Ok(input), Ok(mut output)) = (
                    InterleavedSlice::new(&self.chunk, CHANNELS, frames),
                    InterleavedSlice::new_mut(&mut self.out, CHANNELS, out_frames),
                ) && let Ok((_, written)) = r.process_into_buffer(&input, &mut output, None)
                {
                    emit(&self.out[..written * CHANNELS]);
                }
            }
        }
        self.chunk.clear();
    }
}

/// Keeps the input stream alive. Dropping it stops the capture.
pub struct Handle {
    _stream: Stream,
    running: Arc<AtomicBool>,
}

impl Handle {
    /// False once the stream has reported an error that ends it, such as an unplugged device.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
}

/// Errors the stream survives: a reroute to the new default device, a glitch, or a refused
/// real-time priority.
fn survivable(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
    )
}

fn build<T>(
    dev: &cpal::Device,
    config: StreamConfig,
    mut convert: Convert,
    mut ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
) -> Result<Stream, CaptureError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    dev.build_input_stream(
        config,
        move |data: &[T], _| {
            convert.push(data, |block| write_ring(&mut ring, &dropped, block));
        },
        // Runs on the audio thread: set one flag, and let `Handle::is_running` report it.
        move |e| {
            if !survivable(e.kind()) {
                running.store(false, Ordering::Relaxed);
            }
        },
        None,
    )
    .map_err(backend)
}

/// Captures `device` (an ID from `list_input_devices`) or the default input device.
pub fn open(
    device: Option<&str>,
    ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    let host = cpal::default_host();
    let dev = match device {
        Some(name) => name
            .parse()
            .ok()
            .and_then(|id| host.device_by_id(&id))
            .ok_or_else(|| CaptureError::DeviceNotFound(name.to_owned()))?,
        None => host
            .default_input_device()
            .ok_or_else(|| CaptureError::Backend("no default input device".into()))?,
    };
    let supported = dev.default_input_config().map_err(backend)?;
    let (format, config) = (supported.sample_format(), supported.config());
    let convert = Convert::new(config.channels, config.sample_rate)?;
    let running = Arc::new(AtomicBool::new(true));
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&dev, config, convert, ring, dropped, running.clone()),
        SampleFormat::I16 => build::<i16>(&dev, config, convert, ring, dropped, running.clone()),
        SampleFormat::I32 => build::<i32>(&dev, config, convert, ring, dropped, running.clone()),
        SampleFormat::U16 => build::<u16>(&dev, config, convert, ring, dropped, running.clone()),
        other => Err(CaptureError::Backend(format!(
            "unsupported sample format {other}"
        ))),
    }?;
    stream.play().map_err(backend)?;
    Ok(Handle {
        _stream: stream,
        running,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::testutil::{left, peak, sine_stereo};

    /// Feeds `data` to `convert` in callbacks of `callback` samples, and returns everything emitted.
    fn run<T>(convert: &mut Convert, data: &[T], callback: usize) -> Vec<f32>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let mut all = Vec::new();
        for part in data.chunks(callback) {
            convert.push(part, |block| all.extend_from_slice(block));
        }
        all
    }

    #[test]
    fn mono_feeds_both_channels() {
        let mut c = Convert::new(1, 48_000).unwrap();
        assert_eq!(
            run(&mut c, &[0.25f32, -0.5, 1.0], 2),
            [0.25, 0.25, -0.5, -0.5, 1.0, 1.0]
        );
    }

    #[test]
    fn a_surround_device_contributes_its_front_pair() {
        let mut c = Convert::new(4, 48_000).unwrap();
        let out = run(&mut c, &[1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], 8);
        assert_eq!(out, [1.0, 2.0, 5.0, 6.0]);
    }

    #[test]
    fn integer_samples_scale_to_full_range_floats() {
        let mut c = Convert::new(2, 48_000).unwrap();
        let out = run(&mut c, &[i16::MIN, 0, i16::MAX, 16_384], 4);
        assert_eq!(out[..2], [-1.0, 0.0]);
        assert!(
            (out[2] - 1.0).abs() < 1e-4 && (out[3] - 0.5).abs() < 1e-4,
            "{out:?}"
        );
    }

    #[test]
    fn a_44100_hz_tone_comes_out_at_48000_hz_without_gaps() {
        let mut c = Convert::new(2, 44_100).unwrap();
        let tone = sine_stereo(1_000.0, 44_100.0, 0.5, 0, 44_100);
        // Odd callback sizes, so a chunk spans several callbacks.
        let out = run(&mut c, &tone, 2 * 441 + 6);
        let frames = out.len() / 2;
        // One second in is one second out, less the resampler's chunk and filter delay.
        assert!((47_000..=48_000).contains(&frames), "{frames} frames");
        let (hz, amp) = peak(&left(&out[2 * 9_600..]), 48_000.0, 995.0, 1_005.0);
        assert!((hz - 1_000.0).abs() <= 1.0, "{hz} Hz");
        assert!((amp - 0.5).abs() < 0.02, "amplitude {amp}");
    }

    #[test]
    fn rejects_a_device_the_resampler_cannot_serve() {
        assert!(matches!(
            Convert::new(0, 48_000),
            Err(CaptureError::Backend(_))
        ));
        assert!(matches!(
            Convert::new(2, 1_000),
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

    #[test]
    fn only_errors_that_end_the_stream_stop_the_capture() {
        assert!(survivable(ErrorKind::DeviceChanged));
        assert!(survivable(ErrorKind::Xrun));
        assert!(!survivable(ErrorKind::DeviceNotAvailable));
    }

    #[test]
    fn a_device_that_is_not_there_is_not_found() {
        let (tx, _rx) = rtrb::RingBuffer::new(8);
        let r = open(
            Some("no-such-host:nothing"),
            tx,
            Arc::new(AtomicU64::new(0)),
        );
        assert!(matches!(r, Err(CaptureError::DeviceNotFound(_))));
    }
}
