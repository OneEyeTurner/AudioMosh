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
/// and the state the proc wrote through, in that order.
pub struct Handle {
    running: Running,
    _state: State,
    alive: Arc<AtomicBool>,
}

impl Handle {
    /// False once the aggregate device is gone or the IO callback has failed.
    pub fn is_running(&self) -> bool {
        self.alive.load(Ordering::Relaxed) && self.running.device_alive()
    }
}

fn check_os() -> Result<(), CaptureError> {
    let (major, minor) = hal::os_version();
    if supports_process_tap(major, minor) {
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

/// The apps are those that have a process object when this runs: a tap holds a fixed list, so an
/// app that starts later is not heard.
pub fn open(
    target: CaptureTarget,
    ring: rtrb::Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    let own_pid = std::process::id();
    let apps: Vec<AppInfo> = processes()?.into_iter().map(|(_, app)| app).collect();
    let mut plan = model::plan(&target, &apps, own_pid)?;

    let (tap, uid) = hal::create_tap(&plan)?;
    let alive = Arc::new(AtomicBool::new(true));
    let state = State::new(IoState {
        pipe: Pipe::new(hal::tap_rate(&tap)?, ring, dropped)?,
        alive: alive.clone(),
    });
    let mut running = Running::start(tap, &uid, &hal::Clock::Tap, &state)?;

    // AudioMosh has no process object until it first talks to Core Audio, and the calls above
    // did. If it had none when the plan was made, the global tap lacks it, so build it again with
    // AudioMosh excluded rather than capture AudioMosh's own playback.
    if let Some(own) = hal::translate_pid(own_pid)
        && plan.exclude_own(own)
    {
        drop(running);
        let (tap, uid) = hal::create_tap(&plan)?;
        running = Running::start(tap, &uid, &hal::Clock::Tap, &state)?;
    }
    Ok(Handle {
        running,
        _state: state,
        alive,
    })
}

#[cfg(test)]
mod tests {
    use super::super::list_apps;
    use super::*;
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

    /// TEMPORARY diagnostic: which aggregate device works on the CI runner, and where do the others stop?
    #[test]
    fn ci_probe_stages() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        use std::time::Instant;
        let mut log = vec![format!(
            "devices {}, default output {:?}",
            hal::device_count(),
            hal::default_output_uid()
        )];
        let mut variants = vec![("empty", hal::Clock::Empty), ("tap", hal::Clock::Tap)];
        if let Some(uid) = hal::default_output_uid() {
            variants.insert(0, ("device", hal::Clock::Device(uid)));
        }
        for (label, clock) in variants {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let t0 = Instant::now();
                let say = |m: String| {
                    let _ = tx.send(format!("{label}: {:>6} ms {m}", t0.elapsed().as_millis()));
                };
                let plan = model::Plan {
                    exclude: true,
                    objects: vec![],
                };
                let (tap, uid) = match hal::create_tap(&plan) {
                    Ok(t) => t,
                    Err(e) => return say(format!("tap refused: {e}")),
                };
                say("tap created".into());
                let (ring, rx_ring) = rtrb::RingBuffer::new(96_000);
                let alive = Arc::new(AtomicBool::new(true));
                let rate = hal::tap_rate(&tap).unwrap_or(48_000.0);
                let Ok(pipe) = Pipe::new(rate, ring, Arc::default()) else {
                    return say("pipe".into());
                };
                let state = State::new(IoState {
                    pipe,
                    alive: alive.clone(),
                });
                let aggregate = match hal::create_aggregate(&uid, &clock) {
                    Ok(a) => a,
                    Err(e) => return say(format!("aggregate refused: {e}")),
                };
                say("aggregate created".into());
                let io = match hal::Io::start(aggregate.id, &state) {
                    Ok(io) => io,
                    Err(e) => return say(format!("io refused: {e}")),
                };
                say("io started".into());
                std::thread::sleep(Duration::from_secs(2));
                say(format!(
                    "callback alive {}, ring holds {} samples",
                    alive.load(Ordering::Relaxed),
                    rx_ring.slots()
                ));
                drop(io);
                say("io stopped".into());
                drop(aggregate);
                say("aggregate destroyed".into());
            });
            let end = Instant::now() + Duration::from_secs(15);
            loop {
                match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(m) => log.push(m),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        log.push(format!("{label}: HUNG after the last line"));
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        panic!("probe report:\n{}", log.join("\n"));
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
    /// The tone plays out loud from the default output for about 8 s, at a modest level. Run it on
    /// macOS 14.2 or later with `cargo test -p mosh-audio --lib -- --ignored macos::live`. The
    /// first run makes macOS ask whether the terminal may record system audio: allow it, then
    /// run the test again.
    #[test]
    #[ignore = "plays a tone out loud and needs macOS 14.2 and audio capture permission"]
    fn captures_the_tone_of_afplay() {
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
        assert!(at_440 > 0.1, "440 Hz amplitude {at_440}");
        assert!(at_1k < at_440 / 20.0, "1 kHz amplitude {at_1k}");
    }
}
