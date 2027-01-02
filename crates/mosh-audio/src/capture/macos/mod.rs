//! Core Audio process taps (macOS 14.2 and later).
//!
//! A `CATapDescription` mixes chosen processes, or every process but some, down to stereo. The tap
//! is read through a private aggregate device that lists it, with an IO proc that hands each
//! cycle's buffers to the shared `Convert`, which writes them into the ring at 48 kHz.
//! `model` holds the pure rules, `hal` every call into Core Audio.
//!
//! An app share's tap is listed while it runs, so the stage hand-off can mute the app through it
//! (`control::macos`).

mod hal;
pub(crate) mod probe;

use super::convert::Convert;
use super::macos_model as model;
use super::{AppInfo, AppMatch, CaptureError, CaptureTarget};
use hal::{IoState, Running, State, TapControl};
use model::{Next, Process, app_info, supports_process_tap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// `_listed` drops first, so the hand-off never changes a tap that is being destroyed. `running`
/// must drop before `_state`: the IO proc writes through `_state` until `running` stops it.
pub struct Handle {
    _listed: Option<Listed>,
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

/// There is no way to tell on macOS, so `capture::discord_share_active` counts a share as live.
pub fn discord_share_active() -> Result<bool, CaptureError> {
    Err(CaptureError::Unsupported)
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
    open_with(target, ring, dropped, false, |_| Ok(()))
}

/// As [`open`], with a tap that is created `muted`. Such a tap mutes its apps as soon as it is
/// read. `next` hears of each step before it happens, the tap's names before the tap exists, and
/// an error from it ends the open.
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
    let listed = match &target {
        CaptureTarget::Apps(apps) => Some(Listed::new(apps.clone(), running.tap(), muted)),
        _ => None,
    };
    Ok(Handle {
        _listed: listed,
        running,
        _state: state,
        panicked,
        nominal_rate,
    })
}

/// The taps of the app shares that run. A tap holds exactly the processes its share picked, so
/// muting it mutes just the shared app. Every change to a tap is made under the lock, and a tap
/// leaves the list before it is destroyed.
static LIVE: Mutex<Vec<Live>> = Mutex::new(Vec::new());

struct Live {
    apps: Vec<AppMatch>,
    tap: TapControl,
    muted: bool,
}

fn live() -> MutexGuard<'static, Vec<Live>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a share's tap on the list while its capture runs.
struct Listed(hal::Object);

impl Listed {
    fn new(apps: Vec<AppMatch>, tap: TapControl, muted: bool) -> Listed {
        let id = tap.id();
        live().push(Live { apps, tap, muted });
        Listed(id)
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        live().retain(|l| l.tap.id() != self.0);
    }
}

/// A running tap of an app share, as the stage hand-off sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTap {
    pub id: u32,
    /// The matches the share was opened with.
    pub apps: Vec<AppMatch>,
    pub muted: bool,
}

/// Whether this Mac can make process taps at all.
pub fn can_tap() -> bool {
    check_os().is_ok()
}

pub fn taps() -> Vec<LiveTap> {
    live()
        .iter()
        .map(|l| LiveTap {
            id: l.tap.id(),
            apps: l.apps.clone(),
            muted: l.muted,
        })
        .collect()
}

/// Sets the mute of each listed tap of `apps` that still runs. A tap that stopped took its mute
/// with it, and a tap the HAL gave its id since belongs to another share, so neither is touched.
pub fn set_taps_muted(apps: &[AppMatch], changes: &[(u32, bool)]) -> Result<(), CaptureError> {
    let mut live = live();
    for &(id, muted) in changes {
        if let Some(l) = live.iter_mut().find(|l| l.tap.id() == id && l.apps == apps) {
            l.tap
                .set_muted(muted)
                .map_err(|s| hal::error("muting the shared app", s))?;
            l.muted = muted;
        }
    }
    Ok(())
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
