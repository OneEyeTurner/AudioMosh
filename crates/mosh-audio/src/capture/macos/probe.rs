//! The macOS half of [`crate::silencing::tap`]: it mutes one playing app through the tap of an
//! ordinary app share and reads the tap, as "Hear it with the room" would.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::{AppMatch, Capture, CaptureError, CaptureTarget, Handle, RING_SAMPLES};
use super::{check_os, hal, model, open_with, processes, set_taps_muted};
use crate::log;
use crate::silencing::tap::{
    Levels, Measured, Reading, TOO_OLD, Uids, Verdict, Way, refusal, spared,
};
use crate::silencing::{TestError, level_db};

/// From a change of the mute until the tap delivers what follows it.
const SETTLE: Duration = Duration::from_millis(300);
/// Seconds of one reading with the player at the speakers, and with it muted. The person must
/// notice the silence.
const OPEN_SECS: usize = 2;
const MUTED_SECS: usize = 4;
/// The samples of a second.
const SECOND: usize = 48_000 * 2;
/// How long the end of a share waits for macOS to forget the tap, before it looks for leftovers.
const GONE: Duration = Duration::from_millis(500);

const NOT_WRITTEN: TestError = TestError::Refused(
    "AudioMosh could not write down what it is about to do, so it changed nothing.",
);

fn failed(e: CaptureError) -> TestError {
    TestError::Backend(e.to_string())
}

pub(crate) fn system() -> String {
    format!("macOS {}", hal::os_text())
}

/// Logs what plays and where, and refuses when `app` does not play.
fn check_playing(app: &[AppMatch]) -> Result<(), TestError> {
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
    Ok(())
}

/// Waits up to `within` until macOS names neither the tap nor its device. A destroyed object can
/// keep its name for a moment.
fn gone(uids: &Uids, within: Duration) -> bool {
    let end = Instant::now() + within;
    while hal::any_named(uids) {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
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
    /// Opens an ordinary share, or one whose tap is created `muted`. `ready` gets the names before
    /// the tap is read, and false from it ends the open with nothing muted.
    fn open(
        app: &[AppMatch],
        muted: bool,
        ready: &mut dyn FnMut(&Uids) -> bool,
    ) -> Result<Share, TestError> {
        let (producer, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
        let dropped = Arc::default();
        let mut refused = false;
        let opened = open_with(
            CaptureTarget::Apps(app.to_vec()),
            producer,
            Arc::clone(&dropped),
            muted,
            |uids| {
                refused = !ready(uids);
                if refused {
                    return Err(CaptureError::Backend("refused".into()));
                }
                Ok(())
            },
        );
        if refused {
            return Err(NOT_WRITTEN);
        }
        let handle = opened.map_err(failed)?;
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
            muted,
            capture: Some(Capture {
                rx,
                dropped,
                handle: Handle::Sys(handle),
            }),
        })
    }

    /// Whether macOS reports the tap as muted, with what it reports in the log.
    fn reads_muted(&self, when: &str) -> bool {
        let Some(Handle::Sys(handle)) = self.capture.as_ref().map(|c| &c.handle) else {
            return false;
        };
        let read = handle.running.tap().mute_behavior();
        log::note("silencing", || {
            format!(
                "{when}, macOS reports the tap as: {}",
                model::mute_text(read)
            )
        });
        read == Ok(model::MUTED_WHEN_TAPPED)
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
        gone(&self.uids, GONE);
        let left = hal::remove_named(&self.uids);
        log::note("silencing", || {
            let unmuted = unmuted.map_or_else(|e| format!("failed: {e}"), |()| "ok".into());
            format!("the test let go of the player. Unmute {unmuted}. After the end: {left}")
        });
    }
}

/// Opens an ordinary share and reads it. The error holds why the player must not be muted.
fn before(app: &[AppMatch], stop: &AtomicBool) -> Result<Result<(Share, f64), Verdict>, TestError> {
    check_playing(app)?;
    let mut share = Share::open(app, false, &mut |_| true)?;
    let before_db = share.hear("before the mute", OPEN_SECS, stop)?;
    Ok(match refusal(before_db) {
        Some(verdict) => Err(verdict),
        None => Ok((share, before_db)),
    })
}

/// The player while it is muted.
struct Muted {
    share: Share,
    db: f64,
    /// Whether macOS reported the tap as muted at the end of the reading.
    applied: bool,
}

/// Writes the tap down, mutes the player of the open `share` in the given `way` and reads it.
fn muted(
    mut share: Share,
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Muted, TestError> {
    log::note("silencing", || format!("the mute is {}", way.text()));
    match way {
        Way::Switched => {
            if !record(&share.uids) {
                return Err(NOT_WRITTEN);
            }
            share.mute(true)?;
        }
        Way::Created => {
            let app = share.app.clone();
            // First, so only the muted tap reads the player.
            drop(share);
            share = Share::open(&app, true, record)?;
        }
    }
    share.reads_muted("right after the mute");
    let db = share.hear("muted", MUTED_SECS, stop)?;
    let applied = share.reads_muted("at the end of the muted seconds");
    Ok(Muted { share, db, applied })
}

pub(crate) fn run(
    app: &[AppMatch],
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &AtomicBool,
) -> Result<Measured, TestError> {
    let (share, before_db) = match before(app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Ok(Measured::Refused(verdict)),
    };
    let Muted {
        mut share,
        db: muted_db,
        applied,
    } = muted(share, way, record, stop)?;
    match way {
        Way::Switched => {
            share.mute(false)?;
            share.reads_muted("after the undo");
        }
        Way::Created => {
            drop(share);
            share = Share::open(app, false, &mut |_| true)?;
        }
    }
    let levels = Levels {
        before_db,
        muted_db,
        after_db: share.hear("after the mute", OPEN_SECS, stop)?,
    };
    log::note("silencing", || {
        format!("the mute changed the tap by {:.2} dB", levels.change_db())
    });
    Ok(Measured::Muted(Reading {
        way,
        applied,
        levels,
    }))
}

pub(crate) fn crash(
    app: &[AppMatch],
    worked: Option<Way>,
    record: &mut dyn FnMut(&Uids) -> bool,
    alone: &dyn Fn() -> bool,
    stop: &AtomicBool,
) -> Result<Infallible, TestError> {
    let (share, _) = match before(app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Err(TestError::Refused(verdict.says())),
    };
    let way = worked.unwrap_or(Way::Switched);
    // Held to the end: dropping it gives the player its sound back.
    let muted = muted(share, way, record, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(TestError::Stopped);
    }
    if let Some(why) = spared(muted.applied, worked.is_some(), alone()) {
        return Err(TestError::Refused(why));
    }
    log::note("silencing", || {
        format!(
            "AudioMosh kills itself now with SIGKILL, the player muted by {} that still runs. \
             macOS reports it as muted: {}. The person heard this way go silent before: {}",
            way.text(),
            muted.applied,
            worked.is_some()
        )
    });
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
        for way in [Way::Switched, Way::Created] {
            assert!(run(&app, way, &mut record, &stop).is_err());
            assert!(crash(&app, Some(way), &mut record, &|| false, &stop).is_err());
        }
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
        let device = hal::open_tap(&model::Plan::AllBut(vec![]), false).unwrap();
        let uids = device.uids();
        assert!(uids.is_valid(), "the next start would not read {uids:?}");
        assert!(hal::tap_named(&uids.tap).is_some());
        drop(device);
        assert!(gone(&uids, Duration::from_secs(2)), "still named after 2 s");
    }

    /// Nothing reads these taps, so nothing is muted. What macOS reports is the question the
    /// person's test answers, so this only shows that asking works, and prints the answers.
    #[test]
    fn the_mute_behavior_of_a_tap_can_be_asked_for() {
        if !super::super::can_tap() {
            return;
        }
        for created in [false, true] {
            let device = hal::open_tap(&model::Plan::AllBut(vec![]), created).unwrap();
            let tap = device.tap();
            println!(
                "created muted {created}: {}",
                model::mute_text(tap.mute_behavior())
            );
            let switched = tap.set_muted(!created);
            println!(
                "switched to {}, {switched:?}: {}",
                !created,
                model::mute_text(tap.mute_behavior())
            );
        }
    }
}
