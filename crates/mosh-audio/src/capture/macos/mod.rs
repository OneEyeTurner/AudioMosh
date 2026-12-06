//! Core Audio process taps (macOS 14.2 and later).
//!
//! A `CATapDescription` mixes chosen processes, or every process but some, down to stereo. The tap
//! is read through a private aggregate device that lists it, with an IO proc that writes the
//! samples into the ring, resampled to 48 kHz when the aggregate device runs at another rate.
//! `model` holds the pure rules, `convert` the real-time half, `hal` every call into Core Audio.

mod convert;
mod hal;

use super::macos_model as model;
use super::{AppInfo, CaptureError, CaptureTarget};
use convert::Pipe;
use hal::{IoState, Running, State};
use model::{Process, app_info, supports_process_tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// `running` must drop before `_state`: the IO proc writes through `_state` until `running` stops
/// it.
pub struct Handle {
    running: Running,
    _state: State,
    panicked: Arc<AtomicBool>,
    nominal_rate: f64,
}

impl Handle {
    pub fn is_running(&self) -> bool {
        !self.panicked.load(Ordering::Relaxed) && self.running.delivers_at(self.nominal_rate)
    }
}

fn check_os() -> Result<(), CaptureError> {
    let (major, minor) = hal::os_version();
    if supports_process_tap(major, minor) && hal::tap_supported() {
        Ok(())
    } else {
        Err(CaptureError::Unsupported)
    }
}

fn processes() -> Result<Vec<(Process, AppInfo)>, CaptureError> {
    check_os()?;
    let objects =
        hal::process_objects().map_err(|s| hal::error("listing the audio processes", s))?;
    Ok(hal::pooled(|| {
        objects
            .into_iter()
            .filter_map(|object| {
                let pid = hal::process_pid(object)?;
                let process = Process {
                    object,
                    pid,
                    bundle_id: hal::process_bundle_id(object),
                    running_output: hal::process_running_output(object),
                };
                let app = app_info(&process, &hal::identity(pid));
                Some((process, app))
            })
            .collect()
    }))
}

pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    Ok(processes()?
        .into_iter()
        .filter(|(process, _)| process.running_output)
        .map(|(_, app)| app)
        .collect())
}

pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    Err(CaptureError::Unsupported)
}

/// There is no way to tell on macOS.
pub fn discord_share_active() -> Result<bool, CaptureError> {
    Ok(false)
}

/// The apps are those that have a process object when this runs: a tap holds a fixed list. An app
/// that starts or restarts later is not heard in `Apps`, and is heard in `EverythingExcept` even
/// when it matches an exclusion. The first call blocks while macOS asks the user for audio capture
/// permission.
pub fn open(
    target: CaptureTarget,
    ring: rtrb::Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    let own_pid = std::process::id();
    let apps: Vec<AppInfo> = processes()?.into_iter().map(|(_, app)| app).collect();
    let mut plan = model::plan(&target, &apps, own_pid)?;

    let device = hal::open_tap(&plan)?;
    let nominal_rate = device.nominal_rate;
    let panicked = Arc::new(AtomicBool::new(false));
    let state = State::new(IoState {
        pipe: Pipe::new(nominal_rate, ring, dropped)?,
        panicked: panicked.clone(),
    });
    let mut running = Running::start(device, &state)?;

    // AudioMosh has no process object until it first talks to Core Audio, and the calls above
    // did. If it had none when the plan was made, the global tap lacks it, so build it again with
    // AudioMosh excluded rather than capture AudioMosh's own playback.
    if let Some(own) = hal::translate_pid(own_pid)
        && plan.exclude_own(own)
    {
        drop(running);
        running = Running::start(hal::open_tap(&plan)?, &state)?;
    }
    Ok(Handle {
        running,
        _state: state,
        panicked,
        nominal_rate,
    })
}

#[cfg(test)]
mod tests {
    use super::super::list_apps;
    use super::*;
    use model::Plan;

    /// Needs no audio permission: listing process objects asks macOS for no capture.
    #[test]
    fn listing_apps_works_or_says_why() {
        match list_apps() {
            Ok(apps) => assert!(apps.iter().all(|a| a.pid != Some(std::process::id()))),
            Err(CaptureError::Unsupported) => {}
            Err(CaptureError::Backend(why)) => assert!(why.contains("audio processes"), "{why}"),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn tap_calls_resolve_where_the_os_has_them() {
        let (major, minor) = hal::os_version();
        assert_eq!(supports_process_tap(major, minor), hal::tap_supported());
    }

    /// Building starts no IO, so it needs no permission. A device with inputs of its own in the
    /// aggregate would put its microphone or loopback next to the tap's two channels.
    #[test]
    fn tap_device_builds_and_reads_only_the_tap() {
        let plan = Plan::AllBut(vec![]);
        let (major, minor) = hal::os_version();
        if !supports_process_tap(major, minor) {
            assert!(matches!(
                hal::open_tap(&plan),
                Err(CaptureError::Unsupported)
            ));
            return;
        }
        let device = hal::open_tap(&plan).unwrap();
        let channels = hal::input_channels(device.aggregate.id).unwrap();
        assert_eq!(
            channels.iter().sum::<u32>(),
            2,
            "input buffers {channels:?}"
        );
    }
}

#[cfg(test)]
mod live {
    use super::super::{AppMatch, CaptureTarget, list_apps, open};
    use crate::codec::testutil::{left, peak};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Player(Child);

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn wav(seconds: u32) -> Vec<u8> {
        const RATE: u32 = 44_100;
        const PCM: u16 = 1;
        const CHANNELS: u16 = 1;
        const BYTES_PER_FRAME: u16 = 2;
        const BITS: u16 = 16;
        let frames = RATE * seconds;
        let data_len = frames * u32::from(BYTES_PER_FRAME);
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(PCM.to_le_bytes());
        bytes.extend(CHANNELS.to_le_bytes());
        bytes.extend(RATE.to_le_bytes());
        bytes.extend((RATE * u32::from(BYTES_PER_FRAME)).to_le_bytes());
        bytes.extend(BYTES_PER_FRAME.to_le_bytes());
        bytes.extend(BITS.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for i in 0..frames {
            let sample = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.2;
            bytes.extend(((sample * 32767.0) as i16).to_le_bytes());
        }
        bytes
    }

    /// macOS has no null sink, so the tone plays out loud.
    #[test]
    #[ignore = "plays a tone out loud when MOSH_TEST_TONE is set, and needs macOS 14.2 and audio \
                capture permission"]
    fn captures_the_tone_of_afplay() {
        if std::env::var_os("MOSH_TEST_TONE").is_none() {
            println!("skipped: set MOSH_TEST_TONE to play the test tone out loud");
            return;
        }
        let path = std::env::temp_dir().join("audiomosh-p9-440hz.wav");
        std::fs::write(&path, wav(8)).unwrap();
        let _player = Player(
            Command::new("afplay")
                .arg(&path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("afplay"),
        );
        let end = Instant::now() + Duration::from_secs(5);
        while !list_apps()
            .unwrap()
            .iter()
            .any(|a| a.binary.as_deref() == Some("afplay"))
        {
            assert!(Instant::now() < end, "afplay never played");
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut cap = open(CaptureTarget::Apps(vec![AppMatch::Binary("afplay".into())])).unwrap();

        let mut all = Vec::new();
        let end = Instant::now() + Duration::from_secs(10);
        while all.len() < 48_000 * 2 * 3 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            cap.read(&mut all);
        }
        assert!(cap.is_running());
        assert!(all.len() >= 48_000 * 2 * 3, "only {} samples", all.len());
        let settled = left(&all[48_000 * 2..]);
        let (hz, at_440) = peak(&settled, 48_000.0, 430.0, 450.0);
        assert!(
            at_440 > 0.1,
            "440 Hz amplitude {at_440}. Silence most likely means macOS refused audio recording: \
             turn it on for the terminal in System Settings > Privacy & Security > Screen & \
             System Audio Recording"
        );
        assert!((hz - 440.0).abs() <= 1.0, "{hz} Hz");
        let (_, at_1k) = peak(&settled, 48_000.0, 995.0, 1_005.0);
        assert!(at_1k < at_440 / 20.0, "1 kHz amplitude {at_1k}");
    }
}
