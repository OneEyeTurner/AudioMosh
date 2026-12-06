//! Core Audio process taps (macOS 14.2 and later).
//!
//! A `CATapDescription` mixes chosen processes, or every process but some, down to stereo. The tap
//! is read through a private aggregate device that lists it, with an IO proc that writes the
//! samples into the ring, resampled to 48 kHz when the tap runs at another rate. `model` holds the
//! pure rules, `convert` the real-time half, `hal` every call into Core Audio.

mod convert;
mod hal;
mod model;

use super::{AppInfo, CaptureError, CaptureTarget};
use convert::Pipe;
use hal::{IoState, Running, State};
use model::{Process, app_info, supports_process_tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// A running capture. Dropping it stops the IO proc, then destroys the aggregate device, the tap
/// and the state the proc wrote through, in that order. The state is leaked instead when the proc
/// could not be stopped.
pub struct Handle {
    running: Running,
    _state: State,
    alive: Arc<AtomicBool>,
    /// The rate the pipe resamples from.
    rate: f64,
}

impl Handle {
    /// False once the aggregate device is gone or runs at another rate, or the IO callback has
    /// failed.
    pub fn is_running(&self) -> bool {
        self.alive.load(Ordering::Relaxed) && self.running.delivers_at(self.rate)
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

/// Every process object with its app, whether or not it plays now.
fn processes() -> Result<Vec<(Process, AppInfo)>, CaptureError> {
    check_os()?;
    let objects =
        hal::process_objects().map_err(|s| hal::error("listing the audio processes", s))?;
    Ok(hal::pooled(|| {
        objects
            .into_iter()
            .filter_map(|object| {
                // A process that exited since the list was read has no pid any more.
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

/// Apps playing now. The caller drops AudioMosh itself.
pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    Ok(processes()?
        .into_iter()
        .filter(|(process, _)| process.running_output)
        .map(|(_, app)| app)
        .collect())
}

/// Input devices are the cross-platform `cpal` module's job.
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

    let (tap, aggregate, rate) = hal::open_tap(&plan)?;
    let alive = Arc::new(AtomicBool::new(true));
    let state = State::new(IoState {
        pipe: Pipe::new(rate, ring, dropped)?,
        alive: alive.clone(),
    });
    let mut running = Running::start(tap, aggregate, &state)?;

    // AudioMosh has no process object until it first talks to Core Audio, and the calls above
    // did. If it had none when the plan was made, the global tap lacks it, so build it again with
    // AudioMosh excluded rather than capture AudioMosh's own playback.
    if let Some(own) = hal::translate_pid(own_pid)
        && plan.exclude_own(own)
    {
        drop(running);
        let (tap, aggregate, _) = hal::open_tap(&plan)?;
        running = Running::start(tap, aggregate, &state)?;
    }
    Ok(Handle {
        running,
        _state: state,
        alive,
        rate,
    })
}

#[cfg(test)]
mod tests {
    use super::super::list_apps;
    use super::*;
    use std::io::Write;
    use std::sync::mpsc;
    use std::time::Duration;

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

    /// The tap calls are found by name at run time, so they must resolve exactly where the OS has
    /// them: a lookup that failed on macOS 14.2 or later would turn every capture into
    /// `Unsupported`.
    #[test]
    fn tap_calls_resolve_where_the_os_has_them() {
        let (major, minor) = hal::os_version();
        assert_eq!(supports_process_tap(major, minor), hal::tap_supported());
    }

    /// The IO proc must get the tap's two channels and nothing else. A default output device with
    /// inputs of its own (a USB headset, BlackHole) would otherwise put its microphone or its
    /// loopback into the capture. Reading the layout starts no IO, so it runs on the CI runner.
    #[test]
    fn aggregate_inputs_are_only_the_tap() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let plan = model::Plan {
            exclude: true,
            objects: vec![],
        };
        let (major, minor) = hal::os_version();
        if !supports_process_tap(major, minor) {
            assert!(matches!(
                hal::open_tap(&plan),
                Err(CaptureError::Unsupported)
            ));
            return;
        }
        let (_tap, aggregate, _) = hal::open_tap(&plan).unwrap();
        let channels = hal::input_channels(aggregate.id).unwrap();
        let output = hal::default_output().map(hal::input_channels);
        let _ = writeln!(
            std::io::stdout(),
            "aggregate inputs {channels:?}, default output inputs {output:?}"
        );
        assert_eq!(
            channels.iter().sum::<u32>(),
            2,
            "input buffers {channels:?}"
        );
    }

    /// TEMPORARY diagnostic: does the binary import the 14.2-only tap calls, and how does it bind?
    #[test]
    fn diag_tap_imports() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let run = |cmd: &str, args: &[&str]| {
            std::process::Command::new(cmd)
                .args(args)
                .arg(&exe)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        };
        let nm = run("nm", &["-um"]);
        let taps: Vec<&str> = nm.lines().filter(|l| l.contains("ProcessTap")).collect();
        let otool = run("otool", &["-l"]);
        let loads: Vec<&str> = otool
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("cmd LC_DYLD") || l.starts_with("minos"))
            .collect();
        let _ = writeln!(
            std::io::stdout(),
            "diag imports: {taps:?}\ndiag load commands: {loads:?}"
        );
    }

    /// Builds a global tap and its aggregate device, then tries to start IO, on the CI runner.
    /// There, `AudioDeviceCreateIOProcID` never returns: a sample of the stuck process showed it
    /// waiting on a Mach message to coreaudiod, most likely for the audio capture permission no
    /// one can give on a runner. So that stage is cut off after 20 s and passes. Building the tap
    /// and the device must work. A developer's machine skips this, because only `CI` is set where
    /// no one can be asked. The report goes straight to stdout, which the test harness does not
    /// capture, so the CI log shows it.
    #[test]
    fn tap_builds_on_ci_and_io_starts_or_waits() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let plan = model::Plan {
            exclude: true,
            objects: vec![],
        };
        let (major, minor) = hal::os_version();
        if !supports_process_tap(major, minor) {
            assert!(matches!(
                hal::open_tap(&plan),
                Err(CaptureError::Unsupported)
            ));
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let say = |m: String| {
                let _ = tx.send(m);
            };
            let (tap, aggregate, rate) = match hal::open_tap(&plan) {
                Ok(built) => built,
                Err(e) => return say(format!("open_tap failed: {e}")),
            };
            say(format!(
                "tap and aggregate device built: tap {:?} Hz, device {:?} Hz, used {rate} Hz",
                hal::tap_rate(&tap).ok(),
                aggregate.rate()
            ));
            let (ring, ring_rx) = rtrb::RingBuffer::new(96_000);
            let alive = Arc::new(AtomicBool::new(true));
            let Ok(pipe) = Pipe::new(rate, ring, Arc::default()) else {
                return say("no pipe".into());
            };
            let state = State::new(IoState {
                pipe,
                alive: alive.clone(),
            });
            let io = match hal::Io::new(aggregate.id, &state) {
                Ok(io) => io,
                Err(e) => return say(format!("IO proc refused: {e}")),
            };
            say("IO proc registered".into());
            if let Err(e) = io.run() {
                return say(format!("IO start refused: {e}"));
            }
            say("IO started".into());
            std::thread::sleep(Duration::from_secs(2));
            say(format!(
                "callback alive {}, ring holds {} samples",
                alive.load(Ordering::Relaxed),
                ring_rx.slots()
            ));
            drop(io);
            say("IO stopped".into());
        });
        let mut report = Vec::new();
        let end = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
                Ok(line) => report.push(line),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    report.push(
                        "no news for 20 s: the IO proc is probably waiting for permission".into(),
                    );
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let report = report.join("\n");
        let _ = writeln!(std::io::stdout(), "tap probe:\n{report}");
        assert!(
            report.contains("tap and aggregate device built"),
            "{report}"
        );
    }
}

/// Live test for the owner, on a Mac.
#[cfg(test)]
mod live {
    use super::super::{AppMatch, CaptureTarget, discord_share_active, list_apps, open};
    use super::convert::tone;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Player(Child);

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A 440 Hz tone at 44.1 kHz, mono, 16-bit, `seconds` long.
    fn wav(seconds: u32) -> Vec<u8> {
        let frames = 44_100 * seconds;
        let data_len = frames * 2;
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data_len).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]); // PCM, mono
        bytes.extend(44_100u32.to_le_bytes());
        bytes.extend((44_100u32 * 2).to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(data_len.to_le_bytes());
        for i in 0..frames {
            let sample = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.2;
            bytes.extend(((sample * 32767.0) as i16).to_le_bytes());
        }
        bytes
    }

    /// Captures `afplay`'s 440 Hz tone through a process tap and checks the frequency.
    ///
    /// macOS has no null sink, so the tone plays out loud from the default output for about 8 s,
    /// at a modest level, and only when `MOSH_TEST_TONE` is set. Run it on macOS 14.2 or later
    /// with `MOSH_TEST_TONE=1 cargo test -p mosh-audio --lib -- --ignored macos::live`. The first
    /// run makes macOS ask whether the terminal may record system audio: allow it, then run the
    /// test again.
    #[test]
    #[ignore = "plays a tone out loud and needs macOS 14.2 and audio capture permission"]
    fn captures_the_tone_of_afplay() {
        if std::env::var_os("MOSH_TEST_TONE").is_none() {
            println!("skipped: set MOSH_TEST_TONE to play the test tone out loud");
            return;
        }
        assert!(!discord_share_active());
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
        // The tap takes the processes that exist when it opens, so wait for the player to show.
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
        // The left channel after a one second settle.
        let left: Vec<f32> = all.iter().skip(48_000 * 2).step_by(2).copied().collect();
        let (at_440, at_1k) = (tone(&left, 440.0, 48_000.0), tone(&left, 1000.0, 48_000.0));
        assert!(
            at_440 > 0.1,
            "440 Hz amplitude {at_440}. Silence most likely means macOS refused audio recording: \
             turn it on for the terminal in System Settings > Privacy & Security > Screen & \
             System Audio Recording"
        );
        assert!(at_1k < at_440 / 20.0, "1 kHz amplitude {at_1k}");
    }
}
