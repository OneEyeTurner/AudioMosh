//! The macOS half of [`crate::silencing::tap`]: it mutes one playing app through the tap of an
//! ordinary app share and reads the tap, as "Hear it with the room" would.
//!
//! Every call into Core Audio happens on the thread of [`deadline::run`], which owns the tap and its
//! device from their making to their end.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::macos_shared::Switch;
use super::super::{AppInfo, AppMatch, Capture, CaptureError, CaptureTarget, Handle, RING_SAMPLES};
use super::model::Next;
use super::{check_os, hal, model, open_with, processes};
use crate::log;
use crate::silencing::deadline;
use crate::silencing::tap::{
    CALL, CORE_AUDIO, Levels, Measured, Reading, TOO_OLD, Uids, Verdict, Way, refusal, spared,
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

/// For the first start of a tap, which waits while macOS asks whether AudioMosh may record audio.
/// Nothing public tells that wait from a hang. Core Audio gives up on the question after 60 s
/// (Chromium, `catap_audio_input_stream.mm`), and this leaves it the time to say so.
const FIRST_START: Duration = Duration::from_secs(90);
/// A first start that fails after this long failed on the open question. Chromium found that no
/// call of the process gets through to Core Audio after that.
const QUESTION_LEFT_OPEN: Duration = Duration::from_secs(55);

/// What only the caller of a test can do, on its own thread and only while it still waits.
enum Ask {
    /// Write these names down. False when that failed.
    Record(Uids),
    /// Whether this member is outside a room.
    Alone,
}

type Calls = deadline::Calls<Ask, bool>;

const LISTING: &str = "listing the apps that play";

/// Runs `test` with a deadline for each of its calls. Once one is missed, no later test of this
/// process starts.
fn bounded<T: Send + 'static>(
    record: &mut dyn FnMut(&Uids) -> bool,
    alone: &dyn Fn() -> bool,
    test: impl FnOnce(&Calls) -> Result<T, TestError> + Send + 'static,
) -> Result<T, TestError> {
    CORE_AUDIO.bounded(test, |ask| match ask {
        Ask::Record(uids) => record(&uids),
        Ask::Alone => alone(),
    })
}

const NOT_WRITTEN: TestError = TestError::Refused(
    "AudioMosh could not write down what it is about to do, so it changed nothing.",
);

fn failed(e: CaptureError) -> TestError {
    TestError::Backend(e.to_string())
}

pub(crate) fn system() -> String {
    format!("macOS {}", hal::os_text())
}

/// The apps that play, for the test's own list.
pub(crate) fn list_apps() -> Result<Vec<AppInfo>, TestError> {
    bounded(&mut |_| false, &|| false, |calls| {
        calls
            .call(LISTING, CALL, crate::capture::list_apps)?
            .map_err(failed)
    })
}

/// Logs what plays and where, and refuses when `app` does not play.
fn check_playing(calls: &Calls, app: &[AppMatch]) -> Result<(), TestError> {
    check_os().map_err(|_| TestError::Refused(TOO_OLD))?;
    let own = std::process::id();
    let playing: Vec<_> = calls
        .call(LISTING, CALL, processes)?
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
    let output = calls.call("reading the output device", CALL, hal::default_output)?;
    log::note("silencing", || match output {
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

/// The share under test. Dropping it stops the reading and destroys the tap, which gives the player
/// its sound back, a panic included. It never switches the mute for that.
struct Share<'a> {
    calls: &'a Calls,
    uids: Uids,
    /// `None` only while it drops.
    capture: Option<Capture>,
}

impl<'a> Share<'a> {
    /// Opens an ordinary share, or one whose tap is created `muted`. The names of a muted one are
    /// written down before macOS is asked for it, or the open ends with nothing created. `start` is
    /// how long the start of the reading may take.
    fn open(
        calls: &'a Calls,
        app: &[AppMatch],
        muted: bool,
        start: Duration,
    ) -> Result<Share<'a>, TestError> {
        let (producer, rx) = rtrb::RingBuffer::new(RING_SAMPLES);
        let dropped = Arc::default();
        let mut refused = None;
        let mut started = None;
        calls.begin("finding the app's processes", CALL)?;
        let opened = open_with(
            CaptureTarget::Apps(app.to_vec()),
            producer,
            Arc::clone(&dropped),
            muted,
            |next| {
                let may = match next {
                    Next::Create(uids) => {
                        let written = if muted {
                            write_down(calls, uids)
                        } else {
                            Ok(())
                        };
                        written.and_then(|()| Ok(calls.begin("building a tap", CALL)?))
                    }
                    Next::Read => {
                        started = Some(Instant::now());
                        let may = calls.begin("starting to read the tap", start);
                        if may.is_err() {
                            let _ = calls.begin("destroying a tap nothing read", CALL);
                        }
                        may.map_err(TestError::from)
                    }
                };
                may.map_err(|e| {
                    refused = Some(e);
                    CaptureError::Backend("refused".into())
                })
            },
        );
        let answered = calls.end();
        if let Some(e) = refused {
            return Err(e);
        }
        let handle = opened.map_err(|e| {
            log::note("silencing", || format!("the tap did not open: {e}"));
            match started {
                Some(at) if at.elapsed() >= QUESTION_LEFT_OPEN => TestError::NotAnswering,
                _ => failed(e),
            }
        })?;
        let uids = handle.uids.clone();
        let rate = handle.nominal_rate;
        // From here its drop destroys the tap, whatever fails.
        let share = Share {
            calls,
            uids,
            capture: Some(Capture {
                rx,
                dropped,
                handle: Handle::Sys(handle),
            }),
        };
        answered?;
        let found = calls.call("finding the tap by its name", CALL, || {
            hal::tap_named(&share.uids.tap).is_some()
        })?;
        log::note("silencing", || {
            format!("the tap runs at {rate} Hz, macOS finds it by its name: {found}")
        });
        Ok(share)
    }

    fn handle(&self) -> Option<&super::Handle> {
        match &self.capture.as_ref()?.handle {
            Handle::Sys(handle) => Some(handle),
            Handle::Device(_) => None,
        }
    }

    fn tap(&self) -> Option<hal::TapControl> {
        self.handle()?.tap()
    }

    /// Whether macOS reports the tap as muted, with what it reports in the log.
    fn reads_muted(&self, when: &str) -> Result<bool, TestError> {
        let Some(tap) = self.tap() else {
            return Ok(false);
        };
        let read = self
            .calls
            .call("reading the mute back", CALL, || tap.mute_behavior())?;
        log::note("silencing", || {
            format!(
                "{when}, macOS reports the tap as: {}",
                model::mute_text(read)
            )
        });
        Ok(read == Ok(model::MUTED_WHEN_TAPPED))
    }

    /// Switches the running tap. [`before`] heard sound in it, as the hand-off asks for too. Not
    /// through the list of live taps: this thread has a deadline already.
    fn switch(&self, muted: bool) -> Result<(), TestError> {
        let Some(tap) = self.tap() else {
            return Ok(());
        };
        self.calls
            .call("switching the running tap", CALL, || tap.set_muted(muted))?
            .map_err(|e| TestError::Backend(format!("switching the running tap: {e}")))
    }

    /// The next `secs` seconds of the tap, from [`SETTLE`] on, which a slow tap may fill only in
    /// part.
    fn listen(&mut self, secs: usize, stop: &AtomicBool) -> Result<Vec<f32>, TestError> {
        let mut samples = Vec::new();
        let (start, mut settled) = (Instant::now(), false);
        let end = SETTLE + Duration::from_secs(secs as u64);
        while start.elapsed() < end {
            if stop.load(Ordering::Relaxed) {
                return Err(TestError::Stopped);
            }
            std::thread::sleep(Duration::from_millis(20));
            let running = self.calls.call("asking whether the tap runs", CALL, || {
                self.handle().is_some_and(super::Handle::delivers)
            })?;
            let Some(capture) = self.capture.as_mut().filter(|_| running) else {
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
        Ok(samples)
    }

    /// The level of the next `secs` seconds. A tap that delivers less than that counts as silent
    /// for the rest.
    fn hear(&mut self, what: &str, secs: usize, stop: &AtomicBool) -> Result<f64, TestError> {
        let mut samples = self.listen(secs, stop)?;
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

impl Drop for Share<'_> {
    fn drop(&mut self) {
        let (capture, uids) = (self.capture.take(), &self.uids);
        self.calls.clean_up("destroying the tap", CALL, || {
            if let Some(Handle::Sys(handle)) = capture.map(|c| c.handle) {
                handle.end_here();
            }
            gone(uids, GONE);
            let left = hal::remove_named(uids);
            log::note("silencing", || {
                format!("the test let go of the player. After the end: {left}")
            });
        });
    }
}

/// Has the names of the tap that will mute written down, before it does: before a muted one is
/// created, or before a running one is switched.
fn write_down(calls: &Calls, uids: &Uids) -> Result<(), TestError> {
    if calls.ask(Ask::Record(uids.clone()))? {
        Ok(())
    } else {
        Err(NOT_WRITTEN)
    }
}

/// Opens an ordinary share and reads it. The error holds why the player must not be muted. Sound in
/// this reading means that macOS lets AudioMosh record, so no later call waits on that question.
fn before<'a>(
    calls: &'a Calls,
    app: &[AppMatch],
    stop: &AtomicBool,
) -> Result<Result<(Share<'a>, f64), Verdict>, TestError> {
    check_playing(calls, app)?;
    let mut share = Share::open(calls, app, false, FIRST_START)?;
    let before_db = share.hear("before the mute", OPEN_SECS, stop)?;
    Ok(match refusal(before_db) {
        Some(verdict) => Err(verdict),
        None => Ok((share, before_db)),
    })
}

/// The player while it is muted.
struct Muted<'a> {
    share: Share<'a>,
    db: f64,
    /// Whether macOS reported the tap as muted at the end of the reading.
    applied: bool,
}

/// Writes the tap down, mutes the player of the open `share` in the given `way` and reads it.
fn muted<'a>(
    mut share: Share<'a>,
    app: &[AppMatch],
    way: Way,
    stop: &AtomicBool,
) -> Result<Muted<'a>, TestError> {
    let calls = share.calls;
    log::note("silencing", || format!("the mute is {}", way.text()));
    match way {
        Way::Created => {
            // First, so only the muted tap reads the player.
            drop(share);
            share = Share::open(calls, app, true, CALL)?;
        }
        Way::Switched => {
            write_down(calls, &share.uids)?;
            share.switch(true)?;
        }
    }
    share.reads_muted("right after the mute")?;
    let db = share.hear("muted", MUTED_SECS, stop)?;
    let applied = share.reads_muted("at the end of the muted seconds")?;
    Ok(Muted { share, db, applied })
}

pub(crate) fn run(
    app: &[AppMatch],
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &Arc<AtomicBool>,
) -> Result<Measured, TestError> {
    let (app, stop) = (app.to_vec(), Arc::clone(stop));
    bounded(record, &|| false, move |calls| {
        measure(calls, &app, way, &stop)
    })
}

fn measure(
    calls: &Calls,
    app: &[AppMatch],
    way: Way,
    stop: &AtomicBool,
) -> Result<Measured, TestError> {
    let (share, before_db) = match before(calls, app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Ok(Measured::Refused(verdict)),
    };
    let Muted {
        mut share,
        db: muted_db,
        applied,
    } = muted(share, app, way, stop)?;
    match way {
        Way::Created => {
            drop(share);
            share = Share::open(calls, app, false, CALL)?;
        }
        Way::Switched => {
            share.switch(false)?;
            share.reads_muted("after the undo")?;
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
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    alone: &dyn Fn() -> bool,
    stop: &Arc<AtomicBool>,
) -> Result<Infallible, TestError> {
    let (app, stop) = (app.to_vec(), Arc::clone(stop));
    bounded(record, alone, move |calls| die(calls, &app, way, &stop))
}

fn die(
    calls: &Calls,
    app: &[AppMatch],
    way: Way,
    stop: &AtomicBool,
) -> Result<Infallible, TestError> {
    let (share, _) = match before(calls, app, stop)? {
        Ok(opened) => opened,
        Err(verdict) => return Err(TestError::Refused(verdict.says())),
    };
    // Held to the end: dropping it gives the player its sound back.
    let muted = muted(share, app, way, stop)?;
    if stop.load(Ordering::Relaxed) {
        return Err(TestError::Stopped);
    }
    // The answer also proves that the app still waits for this test: a test that woke up late must
    // not kill it.
    if let Some(why) = spared(calls.ask(Ask::Alone)?) {
        return Err(TestError::Refused(why));
    }
    log::note("silencing", || {
        format!(
            "AudioMosh kills itself now with SIGKILL, the player muted by {} that still runs. \
             macOS reports it as muted: {}. The person heard this way silence this player before",
            way.text(),
            muted.applied
        )
    });
    hal::kill_self()
}

pub(crate) fn exit_now() -> ! {
    hal::exit_now()
}

pub(crate) fn remove_left(uids: &Uids) -> Result<(), TestError> {
    let uids = uids.clone();
    bounded(&mut |_| false, &|| false, move |calls| {
        let left = calls.call("removing what a dead AudioMosh left", CALL, || {
            hal::remove_named(&uids)
        })?;
        log::note("silencing", || {
            format!("after AudioMosh died with a player muted: {left}")
        });
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs in CI and plays nothing. `crash` must return here, or it would end the test run.
    #[test]
    fn an_app_that_is_not_there_is_refused_before_anything_is_recorded() {
        let app = [AppMatch::Binary("no such app".into())];
        let stop = Arc::default();
        let mut recorded = false;
        let mut record = |_: &Uids| {
            recorded = true;
            true
        };
        for way in [Way::Created, Way::Switched] {
            assert!(run(&app, way, &mut record, &stop).is_err());
            assert!(crash(&app, way, &mut record, &|| false, &stop).is_err());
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
        let device = hal::open_tap(&model::Plan::AllBut(vec![]), &hal::new_uids(), false).unwrap();
        let uids = device.uids();
        assert!(uids.is_valid(), "the next start would not read {uids:?}");
        assert!(hal::tap_named(&uids.tap).is_some());
        drop(device);
        assert!(gone(&uids, Duration::from_secs(2)), "still named after 2 s");
    }

    /// Asking a tap for its mute behavior works, and a tap created open says so. The test leaves
    /// the mute alone: a switch needs the audio capture permission, and on a CI runner, where nobody
    /// answers that question, it blocked for a minute, failed with 268451843, and Core Audio
    /// answered no process until the run ended a minute later (2027-01-02).
    #[test]
    fn a_tap_created_open_reports_that_it_is_not_muted() {
        if !super::super::can_tap() {
            return;
        }
        let device = hal::open_tap(&model::Plan::AllBut(vec![]), &hal::new_uids(), false).unwrap();
        assert_eq!(device.tap().mute_behavior(), Ok(0));
    }
}

#[cfg(test)]
mod live {
    use super::super::live::tone_of_afplay;
    use super::super::{set_taps_muted, taps};
    use super::*;
    use crate::codec::testutil::{left, peak};

    /// Shorter than the app's [`FIRST_START`]: the tone ends after 20 s, and nextest ends a test
    /// after 120 s. The first call that hangs ends the test, so it takes about 65 s at most:
    /// 15 s to find afplay, this, 7 s of listening, and 10 s for the last call.
    const TEST_FIRST_START: Duration = Duration::from_secs(30);

    /// The 440 Hz of the next 2 seconds of a tap.
    fn tone(share: &mut Share) -> Result<f64, TestError> {
        let samples = share.listen(2, &AtomicBool::new(false))?;
        assert!(samples.len() >= SECOND, "only {} samples", samples.len());
        Ok(peak(&left(&samples), 48_000.0, 430.0, 450.0).1)
    }

    /// The 440 Hz of 2 seconds of a tap of afplay, and whether macOS reports the tap as muted. The
    /// tap is gone when this returns.
    fn heard(calls: &Calls, app: &[AppMatch], muted: bool) -> Result<(f64, bool), TestError> {
        let start = if muted { CALL } else { TEST_FIRST_START };
        let mut share = Share::open(calls, app, muted, start)?;
        let level = tone(&mut share)?;
        let reads_muted = share.reads_muted("while it is read")?;
        let uids = share.uids.clone();
        drop(share);
        let gone = calls.call("looking for the tap", CALL, || gone(&uids, GONE))?;
        assert!(gone, "the tap outlived its end");
        println!("muted {muted}: {level:.3}, macOS reports it muted: {reads_muted}");
        Ok((level, reads_muted))
    }

    /// Whether the speakers go quiet is for a person to hear. CI runs this on a hosted Mac.
    #[test]
    #[ignore = "plays a tone out loud: stop any screen share with audio, then run with \
                MOSH_TEST_TONE=1; needs macOS 14.2 and audio capture permission"]
    fn a_tap_created_muted_hears_the_tone_at_its_level() {
        let Some(_player) = tone_of_afplay() else {
            return;
        };
        let levels = bounded(&mut |_| true, &|| false, |calls| {
            let app = [AppMatch::Binary("afplay".into())];
            Ok((heard(calls, &app, false)?, heard(calls, &app, true)?))
        });
        let ((open, open_reads_muted), (muted, reads_muted)) = levels.unwrap();
        assert!(
            open > 0.1,
            "440 Hz amplitude {open} in an open tap. Silence most likely means that macOS refused \
             audio recording"
        );
        let db = 20.0 * (muted / open).log10();
        println!("the mute changed the tone by {db:+.2} dB");
        assert!(
            db.abs() < 4.0,
            "the muted tap hears the tone {db:+.1} dB from the open one"
        );
        assert!(reads_muted && !open_reads_muted);
    }

    /// The stage hand-off's own mute and unmute of a share that runs. It never switches a tap that
    /// has heard nothing: without the permission that once stopped Core Audio on a CI runner.
    /// It sorts after the test above, so CI runs the riskier one last.
    #[test]
    #[ignore = "plays a tone out loud: stop any screen share with audio, then run with \
                MOSH_TEST_TONE=1; needs macOS 14.2 and audio capture permission"]
    fn a_tap_switched_while_it_runs_hears_the_tone_at_its_level() {
        let Some(_player) = tone_of_afplay() else {
            return;
        };
        let levels = bounded(&mut |_| true, &|| false, |calls| {
            let app = [AppMatch::Binary("afplay".into())];
            let mut share = Share::open(calls, &app, false, TEST_FIRST_START)?;
            let open = tone(&mut share)?;
            assert!(
                open > 0.1,
                "440 Hz amplitude {open}, so nothing is switched"
            );
            let mut levels = vec![open];
            for muted in [true, false] {
                let listed = taps().into_iter().find(|t| t.apps == app);
                let id = listed.expect("a tap with sound is listed").id;
                let asked = Instant::now();
                set_taps_muted(&app, &[(id, muted)])?;
                println!("switched to muted {muted} in {:?}", asked.elapsed());
                assert_eq!(share.reads_muted("after the switch")?, muted);
                levels.push(tone(&mut share)?);
            }
            Ok(levels)
        });
        let levels = levels.unwrap();
        println!("440 Hz open, muted and open again: {levels:.3?}");
        for level in &levels[1..] {
            let db = 20.0 * (level / levels[0]).log10();
            assert!(db.abs() < 4.0, "{db:+.1} dB from the open tap");
        }
    }
}
