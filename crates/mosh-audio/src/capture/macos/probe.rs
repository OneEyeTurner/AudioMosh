//! The macOS half of [`crate::silencing::tap`]: it mutes one playing app through the tap of an
//! ordinary app share and reads the tap, as "Hear it with the room" would.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::{AppMatch, Capture, CaptureTarget, Handle, open};
use super::{check_os, hal, model, processes, set_taps_muted};
use crate::log;
use crate::silencing::tap::{Levels, Measured, TOO_OLD, Uids, refusal};
use crate::silencing::{TestError, level_db};

/// From a change of the mute until the tap delivers what follows it.
const SETTLE: Duration = Duration::from_millis(300);
/// Seconds of one reading with the player at the speakers, and with it muted. The person must
/// notice the silence.
const OPEN_SECS: usize = 2;
const MUTED_SECS: usize = 4;
/// The samples of a second.
const SECOND: usize = 48_000 * 2;

fn failed(e: super::CaptureError) -> TestError {
    TestError::Backend(e.to_string())
}

pub(crate) fn system() -> String {
    format!("macOS {}", hal::os_text())
}

/// The share under test. Dropping it gives the player its sound back and destroys the tap, a panic
/// included.
struct Share {
    app: Vec<AppMatch>,
    tap: u32,
    uids: Uids,
    muted: bool,
    /// `None` only while it drops.
    capture: Option<Capture>,
}

impl Share {
    fn open(app: &[AppMatch]) -> Result<Share, TestError> {
        check_os().map_err(|_| TestError::Refused(TOO_OLD))?;
        let own = std::process::id();
        let playing: Vec<_> = processes()
            .map_err(failed)?
            .into_iter()
            .filter(|(p, a)| p.running_output && p.pid != own && app.iter().any(|m| m.matches(a)))
            .collect();
        log::note("silencing", || {
            let names: Vec<String> = playing
                .iter()
                .map(|(p, a)| {
                    let bundle = p.bundle_id.as_deref().unwrap_or("no bundle id");
                    format!("{} ({bundle})", a.binary.as_deref().unwrap_or("unknown"))
                })
                .collect();
            format!("test on {}, playing: {}", system(), names.join(", "))
        });
        log::note("silencing", || match hal::default_output() {
            Some((transport, rate)) => format!(
                "the default output is {} at {rate} Hz",
                model::transport_text(transport)
            ),
            None => "the default output does not read".into(),
        });
        if playing.is_empty() {
            return Err(TestError::Refused(
                "That app is not playing now. Start its music and test again.",
            ));
        }
        let capture = open(CaptureTarget::Apps(app.to_vec())).map_err(failed)?;
        let Handle::Sys(handle) = &capture.handle else {
            return Err(TestError::Backend("the capture is not a tap".into()));
        };
        let (tap, uids) = (handle.running.tap().id(), handle.running.uids());
        log::note("silencing", || {
            format!(
                "the tap runs at {} Hz, macOS finds it by its name: {}",
                handle.nominal_rate,
                hal::tap_named(&uids.tap).is_some()
            )
        });
        Ok(Share {
            app: app.to_vec(),
            tap,
            uids,
            muted: false,
            capture: Some(capture),
        })
    }

    fn mute(&mut self, muted: bool) -> Result<(), TestError> {
        // First, so the drop unmutes after a failure that muted all the same.
        self.muted |= muted;
        set_taps_muted(&self.app, &[(self.tap, muted)]).map_err(failed)?;
        self.muted = muted;
        Ok(())
    }

    /// The level of the next `secs` seconds, from [`SETTLE`] on. A tap that delivers less than that
    /// counts as silent for the rest.
    fn hear(&mut self, what: &str, secs: usize, stop: &AtomicBool) -> Result<f64, TestError> {
        let mut samples = Vec::new();
        let (start, mut settled) = (Instant::now(), false);
        let end = SETTLE + Duration::from_secs(secs as u64);
        while start.elapsed() < end {
            if stop.load(Ordering::Relaxed) {
                return Err(TestError::Stopped);
            }
            std::thread::sleep(Duration::from_millis(20));
            let Some(capture) = self.capture.as_mut().filter(|c| c.is_running()) else {
                return Err(TestError::Backend(
                    "the capture stopped. The output device may have changed".into(),
                ));
            };
            capture.read(&mut samples);
            if !settled && start.elapsed() >= SETTLE {
                settled = true;
                samples.clear();
            }
        }
        let (heard, full) = (samples.len(), secs * SECOND);
        if heard < full * 4 / 5 {
            samples.resize(full, 0.0);
        }
        let db = level_db(&samples);
        log::note("silencing", || {
            let each: Vec<f64> = samples.chunks(SECOND).take(secs).map(level_db).collect();
            format!("{what}: {db:.2} dB, by the second {each:.2?} dB, {heard} of {full} samples")
        });
        Ok(db)
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let unmuted = if self.muted { self.mute(false) } else { Ok(()) };
        self.capture = None;
        let left = hal::remove_named(&self.uids);
        log::note("silencing", || {
            let unmuted = unmuted.map_or_else(|e| format!("failed: {e}"), |()| "ok".into());
            format!("the test let go of the player. Unmute {unmuted}. After the end: {left}")
        });
    }
}

/// Opens the share and reads it unmuted. The error holds why the player must not be muted.
fn before(
    app: &[AppMatch],
    stop: &AtomicBool,
) -> Result<Result<(Share, f64), crate::silencing::tap::Verdict>, TestError> {
    let mut share = Share::open(app)?;
    let before_db = share.hear("before the mute", OPEN_SECS, stop)?;
    Ok(match refusal(before_db) {
        Some(verdict) => Err(verdict),
        None => Ok((share, before_db)),
    })
}

/// Writes the tap down, mutes it and reads it.
fn muted(
    share: &mut Share,
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<f64, TestError> {
    if !record(&share.uids) {
        return Err(TestError::Refused(
            "AudioMosh could not write down what it is about to do, so it changed nothing.",
        ));
    }
    share.mute(true)?;
    share.hear("muted", MUTED_SECS, stop)
}

pub(crate) fn run(
    app: &[AppMatch],
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Measured, TestError> {
    let (mut share, before_db) = match before(app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Ok(Measured::Refused(verdict)),
    };
    let muted_db = muted(&mut share, record, stop)?;
    share.mute(false)?;
    let levels = Levels {
        before_db,
        muted_db,
        after_db: share.hear("after the mute", OPEN_SECS, stop)?,
    };
    log::note("silencing", || {
        format!("the mute changed the tap by {:.2} dB", levels.change_db())
    });
    Ok(Measured::Muted(levels))
}

pub(crate) fn crash(
    app: &[AppMatch],
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Infallible, TestError> {
    let (mut share, _) = match before(app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Err(TestError::Refused(verdict.says())),
    };
    muted(&mut share, record, stop)?;
    log::note("silencing", || {
        "AudioMosh kills itself now with SIGKILL, the tap still muted and running".into()
    });
    if stop.load(Ordering::Relaxed) {
        return Err(TestError::Stopped);
    }
    hal::kill_self()
}

pub(crate) fn remove_left(uids: &Uids) {
    let left = hal::remove_named(uids);
    log::note("silencing", || {
        format!("after AudioMosh died with a player muted: {left}")
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in CI and plays nothing. `crash` must return here, or it would end the test run.
    #[test]
    fn an_app_that_is_not_there_is_refused_before_anything_is_recorded() {
        let app = [AppMatch::Binary("no such app".into())];
        let stop = AtomicBool::new(false);
        let mut recorded = false;
        let mut record = |_: &Uids| {
            recorded = true;
            true
        };
        assert!(run(&app, &mut record, &stop).is_err());
        assert!(crash(&app, &mut record, &stop).is_err());
        assert!(!recorded);
    }

    #[test]
    fn removing_what_is_not_there_finds_nothing() {
        let uids = Uids {
            tap: "no such tap".into(),
            device: "no such device".into(),
        };
        assert_eq!(hal::remove_named(&uids), "tap gone, its device gone");
    }

    /// Building a tap starts no IO, so it needs no permission.
    #[test]
    fn a_tap_is_found_by_its_name_until_it_is_dropped() {
        if !super::super::can_tap() {
            return;
        }
        let uid = hal::open_tap(&model::Plan::AllBut(vec![]))
            .map(|device| {
                let uid = device.tap_uid().to_owned();
                assert!(hal::tap_named(&uid).is_some());
                uid
            })
            .unwrap();
        assert!(hal::tap_named(&uid).is_none());
    }
}
