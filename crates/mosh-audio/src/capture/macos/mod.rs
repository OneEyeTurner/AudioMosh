//! Core Audio process taps (macOS 14.2 and later).
//!
//! A `CATapDescription` mixes chosen processes, or every process but some, down to stereo. The tap
//! is read through a private aggregate device that lists it, with an IO proc that hands each
//! cycle's buffers to the shared `Convert`, which writes them into the ring at 48 kHz.
//! `model` holds the pure rules, `hal` every call into Core Audio.
//!
//! An app share's tap is listed while it runs, so the stage hand-off can mute the app through it
//! (`control::macos`). `shared` holds that list and its rules.

mod hal;
pub(crate) mod probe;

#[cfg(test)]
use super::AppMatch;
use super::convert::Convert;
use super::macos_model as model;
use super::macos_shared::{Tap, TapMixer, Taps};
use super::{AppInfo, CaptureError, CaptureTarget};
#[cfg(test)]
use crate::silencing::TestError;
use crate::silencing::tap::{CALL, CORE_AUDIO, FIRST_START, LIST, Request, Uids, Unanswered};
use hal::{IoState, Running, State, TapControl};
use model::{Next, Process, app_info, supports_process_tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

#[cfg(test)]
pub use super::macos_shared::LiveTap;

/// How often a share's tap is asked whether it still delivers.
const WATCH: Duration = Duration::from_millis(10);

/// Dropping it waits for Core Audio up to [`CALL`], and not at all while Core Audio is stuck: the tap
/// then goes, and its mute with it, whenever Core Audio answers.
pub struct Handle {
    tap: Arc<Tap<TapControl>>,
    uids: Uids,
    /// `None` only while it drops. `Running` must drop before `State`: the IO proc writes through
    /// `State` until `Running` stops it.
    io: Option<(Running, State)>,
    panicked: Arc<AtomicBool>,
    nominal_rate: f64,
}

impl Handle {
    /// It makes no call into Core Audio, so the capture thread always gets to hear Stop.
    pub fn is_running(&self) -> bool {
        !self.panicked.load(Ordering::Relaxed) && self.tap.goes_on(&CORE_AUDIO)
    }

    /// Starts the thread that asks Core Audio for [`Handle::is_running`].
    fn watch(&self) -> Result<(), CaptureError> {
        let Some((running, _)) = &self.io else {
            return Ok(());
        };
        let (device, rate) = (running.device(), self.nominal_rate);
        self.tap
            .watch(&CORE_AUDIO, WATCH, move || hal::delivers_at(device, rate))
            .map_err(|e| CaptureError::Backend(format!("watching the tap: {e}")))
    }

    /// As [`Handle::is_running`], from what Core Audio says now, for a caller with a deadline.
    fn delivers(&self) -> bool {
        !self.panicked.load(Ordering::Relaxed)
            && self
                .io
                .as_ref()
                .is_some_and(|(running, _)| hal::delivers_at(running.device(), self.nominal_rate))
    }

    fn tap(&self) -> Option<TapControl> {
        self.io.as_ref().map(|(running, _)| running.tap())
    }

    /// Destroys the tap on this thread, for a caller with a deadline.
    fn end_here(mut self) {
        LIVE.remove(&self.tap);
        self.tap.end();
        self.io = None;
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        LIVE.remove(&self.tap);
        let Some(io) = self.io.take() else {
            return;
        };
        let tap = Arc::clone(&self.tap);
        CORE_AUDIO.let_go("ending a share's tap", CALL, move || {
            tap.end();
            drop(io);
        });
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
    if CORE_AUDIO.stuck() {
        return Err(Unanswered::Stuck.into());
    }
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

/// It asks macOS for no permission, but waits behind a question about one that is open.
pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    CORE_AUDIO.attempt(Request::ListApps, LIST, |_| list_here())?
}

/// The list without AudioMosh, for a caller with a deadline.
fn list_here() -> Result<Vec<AppInfo>, CaptureError> {
    let own = std::process::id();
    Ok(processes()?
        .into_iter()
        .filter(|(process, _)| process.running_output && process.pid != own)
        .map(|(_, app)| app)
        .collect())
}

/// There is no way to tell on macOS, so `capture::discord_share_active` counts a share as live.
pub fn discord_share_active() -> Result<bool, CaptureError> {
    Err(CaptureError::Unsupported)
}

/// The apps are those that have a process object when this runs: a tap holds a fixed list. An app
/// that starts or restarts later is not heard in `Apps`, and is heard in `EverythingExcept` even
/// when it matches an exclusion. The first call blocks while macOS asks the user for audio capture
/// permission, [`FIRST_START`] at most. Past that only this share fails: the person may have taken
/// long over the question. A tap that opens later is destroyed on its own thread.
pub fn open(
    target: CaptureTarget,
    ring: rtrb::Producer<f32>,
    dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    CORE_AUDIO.attempt(Request::StartShare, FIRST_START, move |calls| {
        let handle = open_with(target, ring, dropped, false, |_| {
            calls.check().map_err(|_| Unanswered::Stuck.into())
        })?;
        handle.watch()?;
        Ok(handle)
    })?
}

/// As [`open`] with no deadline, for a caller with one of its own, and with a tap that is created
/// `muted`. Such a tap mutes its apps as soon as it is read. `next` hears of each step before it
/// happens, the tap's names before the tap exists, and an error from it ends the open.
fn open_with(
    target: CaptureTarget,
    ring: rtrb::Producer<f32>,
    dropped: Arc<AtomicU64>,
    muted: bool,
    mut next: impl FnMut(Next) -> Result<(), CaptureError>,
) -> Result<Handle, CaptureError> {
    let own_pid = std::process::id();
    let apps: Vec<AppInfo> = processes()?.into_iter().map(|(_, app)| app).collect();
    let mut plan = model::plan(&target, &apps, own_pid)?;

    let panicked = Arc::new(AtomicBool::new(false));
    let heard = Arc::new(AtomicBool::new(false));
    let uids = hal::new_uids();
    // `running` comes last, so it drops before the `state` its IO proc writes through.
    let (nominal_rate, state, mut running) = model::start(
        &uids,
        &mut next,
        || hal::open_tap(&plan, &uids, muted),
        |device| {
            let rate = device.nominal_rate;
            let state = State::new(IoState {
                convert: Convert::new(rate.round() as u32, ring, dropped)?,
                panicked: panicked.clone(),
                heard: heard.clone(),
            });
            let running = Running::start(device, &state)?;
            Ok((rate, state, running))
        },
    )?;

    // AudioMosh has no process object until it first talks to Core Audio, and the calls above
    // did. If it had none when the plan was made, the global tap lacks it, so build it again with
    // AudioMosh excluded rather than capture AudioMosh's own playback.
    if let Some(own) = hal::translate_pid(own_pid)
        && plan.exclude_own(own)
    {
        drop(running);
        let uids = hal::new_uids();
        running = model::start(
            &uids,
            &mut next,
            || hal::open_tap(&plan, &uids, muted),
            |device| Running::start(device, &state),
        )?;
    }
    let apps = match target {
        CaptureTarget::Apps(apps) => Some(apps),
        _ => None,
    };
    let listed = apps.is_some();
    let tap = Tap::new(apps.unwrap_or_default(), running.tap(), heard, muted);
    let tap = Arc::new(tap);
    if listed {
        LIVE.add(Arc::clone(&tap));
    }
    Ok(Handle {
        tap,
        uids: running.uids(),
        io: Some((running, state)),
        panicked,
        nominal_rate,
    })
}

static LIVE: Taps<TapControl> = Taps::new();

/// Whether this Mac can make process taps at all.
pub fn can_tap() -> bool {
    check_os().is_ok()
}

/// Whether Core Audio answers at all. Listing the processes changes nothing and asks the person
/// nothing, and every share begins with it.
pub(crate) fn answers() -> bool {
    hal::process_objects().is_ok()
}

/// The running taps of app shares as the streams that the hand-off mutes, each switch with a
/// deadline.
pub fn mixer() -> TapMixer<TapControl> {
    TapMixer::new(&LIVE, &CORE_AUDIO, CALL)
}

/// The running taps of app shares that the hand-off may mute.
#[cfg(test)]
pub fn taps() -> Vec<LiveTap> {
    LIVE.list()
}

/// Sets the mute of each listed tap of `apps` that still runs, with a deadline.
#[cfg(test)]
pub fn set_taps_muted(apps: &[AppMatch], changes: &[(u32, bool)]) -> Result<(), TestError> {
    LIVE.set_muted(&CORE_AUDIO, CALL, apps, changes)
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
            Err(CaptureError::Unanswered(_)) => {}
            Err(CaptureError::Backend(why)) => assert!(why.contains("audio processes"), "{why}"),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn an_unknowable_discord_share_counts_as_a_share() {
        assert!(crate::capture::discord_share_active());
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
                hal::open_tap(&plan, &hal::new_uids(), false),
                Err(CaptureError::Unsupported)
            ));
            return;
        }
        let device = hal::open_tap(&plan, &hal::new_uids(), false).unwrap();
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
    use super::super::{AppMatch, CaptureTarget, open};
    use super::probe;
    use crate::codec::testutil::{left, peak, sine_stereo, wav};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    pub(super) struct Player(Child);

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Plays a 440 Hz tone of amplitude 0.2 out loud for 20 s, as macOS has no null sink, and
    /// returns once macOS lists afplay. `None` when the tester did not allow sound. Long enough that
    /// a slow start never ends the tone inside a measured window. It panics when Core Audio does
    /// not list the apps in time.
    pub(super) fn tone_of_afplay() -> Option<Player> {
        if std::env::var_os("MOSH_TEST_TONE").is_none() {
            println!("skipped: set MOSH_TEST_TONE to play the test tone out loud");
            return None;
        }
        let path = std::env::temp_dir().join("audiomosh-p9-440hz.wav");
        let tone = sine_stereo(440.0, 44_100.0, 0.2, 0, 44_100 * 20);
        std::fs::write(&path, wav(44_100, &tone)).unwrap();
        let player = Player(
            Command::new("afplay")
                .arg(&path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("afplay"),
        );
        let end = Instant::now() + Duration::from_secs(5);
        while !probe::list_apps()
            .unwrap()
            .iter()
            .any(|a| a.binary.as_deref() == Some("afplay"))
        {
            assert!(Instant::now() < end, "afplay never played");
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(player)
    }

    /// A tap hears an app before the output device's volume and mute, so the tone must arrive at
    /// its own level: run it once more with the output turned down or muted to check that on this
    /// Mac.
    #[test]
    #[ignore = "plays a tone out loud: stop any screen share with audio, then run with \
                MOSH_TEST_TONE=1, once at any output volume and once turned down or muted; needs \
                macOS 14.2 and audio capture permission"]
    fn captures_the_tone_of_afplay() {
        let Some(_player) = tone_of_afplay() else {
            return;
        };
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
        let db = 20.0 * (at_440 / 0.2).log10();
        println!("440 Hz at {at_440:.3}, {db:+.2} dB from the tone's own level");
        assert!(
            db.abs() < 1.0,
            "the tap heard the tone {db:+.1} dB from its own level. If the output volume changes \
             this number, macOS scales the tap by it and AudioMosh must undo that. If it is the \
             same at full volume, it comes from the tap's stereo mixdown"
        );
        let (_, at_1k) = peak(&settled, 48_000.0, 995.0, 1_005.0);
        assert!(at_1k < at_440 / 20.0, "1 kHz amplitude {at_1k}");
    }
}
