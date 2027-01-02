//! Input devices through `cpal`, for the OSes whose native capture module handles apps only
//! (macOS and Windows). Linux captures devices through PipeWire in its own module.
//!
//! The device callback hands its samples to a `Convert`, which never locks, allocates or blocks.

use super::CaptureError;
use super::convert::Convert;
use crate::limits::{self, OpenStream};
use crate::silencing::tap::Request;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use rtrb::Producer;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

fn backend(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Backend(e.to_string())
}

pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    limits::list(Request::ListInputs, list_here)?
}

fn list_here() -> Result<Vec<String>, CaptureError> {
    let host = cpal::default_host();
    Ok(host
        .input_devices()
        .map_err(backend)?
        .filter_map(|d| d.id().ok())
        .map(|id| id.to_string())
        .collect())
}

pub struct Handle {
    _stream: OpenStream,
    running: Arc<AtomicBool>,
}

impl Handle {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
}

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
    running: Arc<AtomicBool>,
) -> Result<Stream, CaptureError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    dev.build_input_stream(
        config,
        move |data: &[T], _| convert.push(data, channels),
        // Runs on the audio thread.
        move |e| {
            if !survivable(e.kind()) {
                running.store(false, Ordering::Relaxed);
            }
        },
        None,
    )
    .map_err(backend)
}

pub fn open(
    device: Option<&str>,
    ring: Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    let device = device.map(str::to_owned);
    limits::open_input(move || open_here(device.as_deref(), ring, dropped))?
}

fn open_here(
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
            // cpal turns an input stream on an output device into a loopback of everything it
            // plays, AudioMosh's own playback included.
            .filter(|d| d.supports_input())
            .ok_or_else(|| CaptureError::DeviceNotFound(name.to_owned()))?,
        None => host
            .default_input_device()
            .ok_or_else(|| CaptureError::Backend("no default input device".into()))?,
    };
    let supported = dev.default_input_config().map_err(backend)?;
    let (format, config) = (supported.sample_format(), supported.config());
    let convert = Convert::new(config.sample_rate, ring, dropped)?;
    let running = Arc::new(AtomicBool::new(true));
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&dev, config, convert, running.clone()),
        SampleFormat::I16 => build::<i16>(&dev, config, convert, running.clone()),
        SampleFormat::I32 => build::<i32>(&dev, config, convert, running.clone()),
        SampleFormat::U16 => build::<u16>(&dev, config, convert, running.clone()),
        other => Err(CaptureError::Backend(format!(
            "unsupported sample format {other}"
        ))),
    }?;
    stream.play().map_err(backend)?;
    Ok(Handle {
        _stream: OpenStream::new(stream),
        running,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
