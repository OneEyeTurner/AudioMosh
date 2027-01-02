//! The Windows half of [`crate::silencing`]: it turns one playing app down and up through its
//! audio session's volume and reads its level at each step.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AudioSessionStateActive, AudioSessionStateExpired,
    DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{IUnknown, Interface};

use super::super::{AppMatch, Capture, CaptureError, CaptureTarget, open};
use super::{
    Client, Com, FORMAT, check_version, drain, image_path, jobs, loopback, parents, take_string,
    version,
};
use crate::log;
use crate::silencing::{
    self, Lowered, MIN_OWN, NEAR_SILENT, Reading, Restored, STEPS, Step, TestError, Verdict,
    change, judge,
};

/// From a volume change until the capture has undone it and both clients deliver the new level.
const SETTLE: Duration = Duration::from_millis(300);
const READ: Duration = Duration::from_millis(1000);
/// The samples of [`READ`].
const FULL: usize = 48_000 * 2;
/// The endpoint loopback's buffer, in units of 100 ns. It is read every 20 ms.
const SPEAKERS_BUFFER: i64 = 10_000_000;

impl From<CaptureError> for TestError {
    fn from(e: CaptureError) -> Self {
        TestError::Backend(e.to_string())
    }
}

fn failed(what: &'static str) -> impl Fn(windows::core::Error) -> TestError {
    move |e| TestError::Backend(format!("{what}: {e}"))
}

/// Runs `f` on a thread of its own, because the caller's may be an STA, and COM refuses to switch
/// it. A panic in `f` unwinds there first, so what it holds is dropped.
fn on_thread<T: Send>(f: impl FnOnce(&Com) -> Result<T, TestError> + Send) -> Result<T, TestError> {
    std::thread::scope(|s| {
        s.spawn(|| {
            let com = Com::init()?;
            f(&com)
        })
        .join()
    })
    .unwrap_or_else(|_| Err(TestError::Backend("it panicked".into())))
}

/// One app audio session of an active output device.
struct Session {
    /// The session identifier. It holds the app's path, so it never goes in the log.
    id: String,
    pid: u32,
    /// On the default output device.
    default: bool,
    playing: bool,
    simple: ISimpleAudioVolume,
}

/// The app audio sessions of every active output device, and whether every device was read.
/// Expired sessions and system sounds are left out.
fn sessions(_com: &Com) -> Result<(Vec<Session>, bool), TestError> {
    // SAFETY: `_com` has COM initialized on this thread, each method is called on an interface it
    // returned, and GetId's strings are ours to free.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)
                .map_err(failed("create the device enumerator"))?;
        let default = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .and_then(|d| d.GetId())
            .map(|id| take_string(id))
            .ok();
        let devices = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(failed("list the output devices"))?;
        let count = devices
            .GetCount()
            .map_err(failed("count the output devices"))?;
        let (mut all, mut whole) = (Vec::new(), true);
        for i in 0..count {
            let read = devices.Item(i).and_then(|device| {
                let is_default = Some(take_string(device.GetId()?)) == default;
                sessions_of(&device, is_default)
            });
            match read {
                Ok(sessions) => all.extend(sessions),
                Err(_) => whole = false,
            }
        }
        Ok((all, whole))
    }
}

fn sessions_of(device: &IMMDevice, default: bool) -> windows::core::Result<Vec<Session>> {
    // SAFETY: COM is initialized on this thread, each method is called on an interface it
    // returned, and GetSessionIdentifier's string is ours to free.
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let session = |i| {
            let control = list.GetSession(i).ok()?;
            let state = control.GetState().ok()?;
            let control2: IAudioSessionControl2 = control.cast().ok()?;
            if state == AudioSessionStateExpired || control2.IsSystemSoundsSession() == S_OK {
                return None;
            }
            Some(Session {
                id: take_string(control2.GetSessionIdentifier().ok()?),
                pid: control2.GetProcessId().ok()?,
                default,
                playing: state == AudioSessionStateActive,
                simple: control.cast().ok()?,
            })
        };
        Ok((0..list.GetCount()?).filter_map(session).collect())
    }
}

/// The one session of the process tree of `root` that plays. A second one, or one on another
/// output, would reach the loopback client too and keep its level up.
fn playing_session(com: &Com, root: u32) -> Result<Session, TestError> {
    let parents: HashMap<u32, u32> = parents()?;
    let (all, whole) = sessions(com)?;
    let ours = all
        .into_iter()
        .filter(|s| loopback::root_of(s.pid, &[root], &parents).is_some());
    let (mut playing, idle): (Vec<_>, Vec<_>) = ours.partition(|s| s.playing);
    log::note("silencing", || {
        format!(
            "sessions of the app: {} playing, {} of them on the default output, {} idle{}",
            playing.len(),
            playing.iter().filter(|s| s.default).count(),
            idle.len(),
            if whole {
                ""
            } else {
                "; an output device did not read"
            }
        )
    });
    match (playing.pop(), playing.is_empty()) {
        (None, _) => Err(TestError::Refused(
            "That app is not playing now. Start its music and test again.",
        )),
        (Some(_), false) => Err(TestError::Refused(
            "That app plays more than one sound at once. Stop the others, or pick another player.",
        )),
        (Some(s), true) if !s.default => Err(TestError::Refused(
            "That app plays on another output than the Windows default one. Switch it to the default output and test again.",
        )),
        (Some(s), true) => Ok(s),
    }
}

/// The volume of the session under test, put back to what it was on drop, a panic included.
struct Turned<'a> {
    simple: &'a ISimpleAudioVolume,
    was: f32,
}

impl Turned<'_> {
    fn set(&self, volume: f32) -> windows::core::Result<()> {
        // SAFETY: COM is initialized on this thread, which got the interface. A null context is
        // allowed.
        unsafe { self.simple.SetMasterVolume(volume, std::ptr::null()) }
    }

    /// The volume the session has now. A player may have set its own back.
    fn now(&self) -> windows::core::Result<f32> {
        // SAFETY: as in `set`.
        unsafe { self.simple.GetMasterVolume() }
    }
}

impl Drop for Turned<'_> {
    fn drop(&mut self) {
        let set = self.set(self.was);
        let now = self.now();
        log::note("silencing", || match (set, now) {
            (Ok(()), Ok(now)) => format!("the volume is back at {now:.4}, it was {:.4}", self.was),
            (Err(e), _) | (_, Err(e)) => format!("the volume may not be back: {e}"),
        });
    }
}

/// What the default output device plays, every app in it.
struct Speakers {
    audio: IAudioClient,
    capture: IAudioCaptureClient,
}

impl Speakers {
    /// Starts reading, and logs the device's own format: a surround device changes the level a
    /// stereo loopback reads.
    fn open(_com: &Com) -> windows::core::Result<Speakers> {
        // SAFETY: `_com` has COM initialized on this thread, each method is called on an interface
        // it returned, `FORMAT` is valid for the call, and GetMixFormat's memory is ours to free
        // after it is read. WAVEFORMATEX is packed, so its fields are copied out.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let audio: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix = audio.GetMixFormat()?;
            let (channels, rate) = ((*mix).nChannels, (*mix).nSamplesPerSec);
            CoTaskMemFree(Some(mix.cast_const().cast()));
            log::note("silencing", || {
                format!("the default output mixes {channels} channels at {rate} Hz")
            });
            audio.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                SPEAKERS_BUFFER,
                0,
                &FORMAT,
                None,
            )?;
            let capture = audio.GetService()?;
            audio.Start()?;
            Ok(Speakers { audio, capture })
        }
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        // SAFETY: COM is initialized on this thread, the one that made the client.
        let _ = unsafe { self.audio.Stop() };
    }
}

/// The three places a level is read.
struct Ears {
    /// The capture a share uses.
    capture: Capture,
    /// The app's process loopback, before any undo.
    raw: Client,
    speakers: Option<Speakers>,
}

impl Ears {
    /// The levels over [`READ`], from [`SETTLE`] on.
    fn read(&mut self, stop: &AtomicBool) -> Result<Reading, TestError> {
        let (mut undone, mut raw, mut out) = (Vec::new(), Vec::new(), Vec::new());
        let (start, mut settled) = (Instant::now(), false);
        while start.elapsed() < SETTLE + READ {
            if stop.load(Ordering::Relaxed) {
                return Err(TestError::Stopped);
            }
            // SAFETY: `raw` keeps its event open.
            unsafe { WaitForSingleObject(*self.raw.event, 20) };
            self.capture.read(&mut undone);
            self.raw
                .drain(&mut raw)
                .map_err(failed("read the app's sound"))?;
            if let Some(s) = &self.speakers
                && let Err(e) = drain(&s.capture, &mut out)
            {
                log::note("silencing", || format!("the speakers stopped reading: {e}"));
                self.speakers = None;
            }
            if !settled && start.elapsed() >= SETTLE {
                settled = true;
                undone.clear();
                raw.clear();
                out.clear();
            }
        }
        log::note("silencing", || {
            format!(
                "samples read: {} before the undo, {} after it, {} at the speakers",
                raw.len(),
                undone.len(),
                out.len()
            )
        });
        Ok(Reading {
            raw_db: level_db(&mut raw),
            undone_db: level_db(&mut undone),
            speakers_db: self.speakers.is_some().then(|| level_db(&mut out)),
        })
    }
}

/// The level of one reading. A client may deliver nothing while its app is silent, such as after a
/// pause, so what is missing from a reading that came short counts as silence.
fn level_db(samples: &mut Vec<f32>) -> f64 {
    if samples.len() < FULL * 4 / 5 {
        samples.resize(FULL, 0.0);
    }
    silencing::level_db(samples)
}

fn speakers_text(db: Option<f64>) -> String {
    db.map_or_else(|| "not read".into(), |db| format!("{db:.2} dB"))
}

fn volume_text(volume: windows::core::Result<f32>) -> String {
    volume.map_or_else(|e| format!("not read ({e})"), |v| format!("{v:.4}"))
}

pub(crate) fn run(
    app: &[AppMatch],
    record: &mut (dyn FnMut(&Lowered) -> bool + Send),
    stop: &AtomicBool,
) -> Result<Verdict, TestError> {
    check_version()?;
    on_thread(|com| test(com, app, record, stop))
}

fn test(
    com: &Com,
    app: &[AppMatch],
    record: &mut (dyn FnMut(&Lowered) -> bool + Send),
    stop: &AtomicBool,
) -> Result<Verdict, TestError> {
    let target = CaptureTarget::Apps(app.to_vec());
    let root = match jobs(com, &target)?[..] {
        [(root, _)] => root,
        _ => {
            return Err(TestError::Refused(
                "More than one copy of that app is playing. Close all but one and test again.",
            ));
        }
    };
    let binary = image_path(root)
        .and_then(|p| Some(p.rsplit(['\\', '/']).next()?.to_owned()))
        .unwrap_or_else(|| "unknown".into());
    log::note("silencing", || {
        let (major, minor, build) = version().unwrap_or_default();
        format!("test of {binary} on Windows {major}.{minor} build {build}")
    });
    let session = playing_session(com, root)?;
    // SAFETY: COM is initialized on this thread, which got the interface.
    let (own, mute) = unsafe {
        (
            session
                .simple
                .GetMasterVolume()
                .map_err(failed("read the app's volume"))?,
            session
                .simple
                .GetMute()
                .map_err(failed("read the app's mute"))?
                .as_bool(),
        )
    };
    log::note("silencing", || {
        format!("its session volume is {own:.4}, muted: {mute}, on the default output: yes")
    });
    if mute {
        return Err(TestError::Refused(
            "That app is muted in the Windows Volume Mixer. Unmute it and test again.",
        ));
    }
    if own < MIN_OWN {
        return Err(TestError::Refused(
            "That app is turned down very low in the Windows Volume Mixer. Turn it up and test again.",
        ));
    }

    let mut ears = Ears {
        capture: open(target)?,
        raw: Client::start(root, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE)?
            .ok_or(TestError::Refused("That app has quit."))?,
        speakers: Speakers::open(com)
            .inspect_err(|e| {
                log::note("silencing", || format!("the speakers cannot be read: {e}"));
            })
            .ok(),
    };
    if stop.load(Ordering::Relaxed) {
        return Err(TestError::Stopped);
    }
    let lowered = Lowered {
        session: session.id,
        was: own,
        set: vec![Step::Quarter.volume(own), NEAR_SILENT],
    };
    if !record(&lowered) {
        return Err(TestError::Refused(
            "AudioMosh could not write down the app's volume first, so it changed nothing.",
        ));
    }
    let mut readings = Vec::with_capacity(STEPS.len());
    {
        let turned = Turned {
            simple: &session.simple,
            was: own,
        };
        for step in STEPS {
            let volume = step.volume(own);
            turned.set(volume).map_err(failed("set the app's volume"))?;
            let at_once = turned.now();
            let r = ears.read(stop)?;
            let at_end = turned.now();
            log::note("silencing", || {
                format!(
                    "{step:?} at volume {volume:.4}, read back {} at once and {} at the end: before the undo {:.2} dB, after it {:.2} dB, speakers {}",
                    volume_text(at_once),
                    volume_text(at_end),
                    r.raw_db,
                    r.undone_db,
                    speakers_text(r.speakers_db)
                )
            });
            readings.push(r);
        }
    }
    let readings: [Reading; STEPS.len()] = readings
        .try_into()
        .map_err(|_| TestError::Backend("a step is missing".into()))?;
    for step in [Step::Quarter, Step::NearSilent] {
        let c = change(own, &readings, step);
        log::note("silencing", || {
            format!(
                "{step:?} changed: expected {:.2} dB, before the undo {:.2} dB, after it {:.2} dB, undo off by {:.2?} dB, speakers {}",
                c.expected_db,
                c.raw_db,
                c.undone_db,
                c.undo_errors_db,
                speakers_text(c.speakers_db)
            )
        });
    }
    Ok(judge(own, &readings))
}

pub(crate) fn restore(lowered: &Lowered) -> Result<Restored, TestError> {
    on_thread(|com| {
        let (all, whole) = sessions(com)?;
        let mut found = Restored::NoSession;
        for s in all.iter().filter(|s| s.id == lowered.session) {
            // SAFETY: COM is initialized on this thread, which got the interface. A null context
            // is allowed.
            unsafe {
                let now = s
                    .simple
                    .GetMasterVolume()
                    .map_err(failed("read the app's volume"))?;
                if let Some(volume) = lowered.put_back(now) {
                    s.simple
                        .SetMasterVolume(volume, std::ptr::null())
                        .map_err(failed("put the app's volume back"))?;
                    log::note("silencing", || {
                        format!("put a player's volume back from {now:.4} to {volume:.4}")
                    });
                }
            }
            found = Restored::Done;
        }
        if found == Restored::NoSession && !whole {
            return Err(TestError::Backend("an output device did not read".into()));
        }
        Ok(found)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in CI, on a runner with no sound card, and plays nothing.
    #[test]
    fn an_app_that_is_not_there_is_refused_before_anything_is_recorded() {
        let app = [AppMatch::Binary("no such app".into())];
        let mut recorded = false;
        let ran = run(
            &app,
            &mut |_| {
                recorded = true;
                true
            },
            &AtomicBool::new(false),
        );
        assert!(ran.is_err() && !recorded, "{ran:?}");
    }

    #[test]
    fn a_session_that_is_not_there_is_never_reported_restored() {
        let lowered = Lowered {
            session: "no such session".into(),
            was: 1.0,
            set: vec![0.25, NEAR_SILENT],
        };
        assert!(!matches!(restore(&lowered), Ok(Restored::Done)));
    }
}
