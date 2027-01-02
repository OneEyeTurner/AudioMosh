//! The macOS tests of `mosh_audio::silencing::tap`: the mute, and a crash while the player is muted.
//!
//! The mute lives in a tap of this process, so there is no volume to put back. But nothing proves
//! that macOS gives the player its sound back when the process dies. So before each mute the app
//! writes [`FILE`], and removes it once the tap is gone. A start that finds the file knows that the
//! process died in between, by the crash test or by accident. It removes what is left of the tap
//! and asks the person whether the music came back by itself.
//!
//! A test that macOS's audio system never answered keeps the file: its tap may still be there.

use std::cell::Cell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use mosh_audio::capture::AppMatch;
use mosh_audio::log;
use mosh_audio::silencing::TestError;
use mosh_audio::silencing::tap::{self, Heard, Measured, Reading, Uids, Way};
use serde::{Deserialize, Serialize};

use super::{Outcome, Running, lock};
use crate::commands::Res;

/// The one player that is muted now, or was when AudioMosh died. Not `monitor.json`: that file
/// lists volumes to put back and goes once the list is empty.
pub const FILE: &str = "silenced.json";
const MAX_FILE: u64 = 4096;
/// As the name of an app everywhere else.
const MAX_APP_CHARS: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Marker {
    /// The app's name as the list showed it.
    app: String,
    /// When it was written, in ms since 1970.
    at: u64,
    #[serde(flatten)]
    uids: Uids,
}

impl Marker {
    fn is_valid(&self) -> bool {
        self.app.chars().count() <= MAX_APP_CHARS
            && !self.app.chars().any(char::is_control)
            && self.uids.is_valid()
    }
}

/// The answer to "Did the music come back by itself?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CameBack {
    Yes,
    No,
    /// The person did not listen, or does not remember.
    Unknown,
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    /// What an earlier process left, until the person says how the player fared.
    left: Mutex<Option<Marker>>,
    /// Whether macOS answered the cleanup of `left`. Until then the file stays for the next start.
    cleaned: AtomicBool,
    /// Whether macOS left a test of this run unanswered that had written the file. Rooms open again once macOS answers, and
    /// the tests only at the next start: another one would write over the file, which is what has
    /// that start clean up and ask.
    unanswered: AtomicBool,
    /// A test that waits for what the person heard, and the player it silenced.
    asked: Mutex<Option<(String, Reading)>>,
    /// The player the person last heard go silent in this run of the app, and the way that did
    /// it. The crash test runs only on that player, that way.
    worked: Mutex<Option<(String, Way)>>,
}

#[derive(Clone, Default)]
pub struct TapTest(Arc<Inner>);

impl TapTest {
    pub(super) fn load(path: Option<PathBuf>) -> TapTest {
        let left = path.as_deref().and_then(read);
        TapTest(Arc::new(Inner {
            path,
            left: Mutex::new(left),
            ..Inner::default()
        }))
    }

    /// The player that was muted when AudioMosh died, while the person has not said how it fared.
    pub fn left(&self) -> Option<String> {
        lock(&self.0.left).as_ref().map(|m| m.app.clone())
    }

    /// Removes what is left of a dead process's tap. A build that never `asks` how the player fared
    /// forgets the crash too, or it would clean up at each start for good. Off the main thread: it
    /// waits up to 10 s for macOS. Without an answer the next start tries again.
    pub(super) fn remove_left(&self, asks: bool) {
        let marker = lock(&self.0.left).clone();
        if let Some(m) = marker {
            let answered = tap::remove_left(&m.uids).is_ok();
            self.0.cleaned.store(answered, Ordering::Release);
            if answered && !asks {
                *lock(&self.0.left) = None;
                self.forget();
            }
        }
    }

    /// False when the file could not be written: the player must not be muted then.
    fn record(&self, marker: &Marker) -> bool {
        // The next start removes a file it cannot read, with no cleanup and no question.
        if !marker.is_valid() {
            log::note("silencing", || format!("{FILE} would not read back"));
            return false;
        }
        let written = match &self.0.path {
            Some(path) => to_json(marker)
                .map_err(std::io::Error::from)
                .and_then(|json| crate::files::write_atomic(path, &json)),
            None => Err(std::io::Error::other("no config folder")),
        };
        if let Err(e) = &written {
            log::note("silencing", || format!("{FILE} could not be saved: {e}"));
        }
        written.is_ok()
    }

    /// Removes the file. Nothing to remove is fine.
    fn forget(&self) {
        if let Some(path) = &self.0.path
            && let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::note("silencing", || format!("{FILE} could not be removed: {e}"));
        }
    }

    /// Runs `test` with a `record` that writes the file, and removes that file once `test` is back:
    /// its tap is gone then. After [`TestError::NotAnswering`] nobody knows that, so the file stays
    /// and the next start cleans up and asks.
    fn marked<T>(
        &self,
        app: String,
        test: impl FnOnce(&mut dyn FnMut(&Uids) -> bool) -> Result<T, TestError>,
    ) -> Res<Result<T, TestError>> {
        if self.left().is_some() {
            return Err("First answer what happened to the music the last time.".into());
        }
        if self.0.unanswered.load(Ordering::Acquire) {
            return Err("macOS did not answer the last test. Quit AudioMosh and open it again, then test again.".into());
        }
        *lock(&self.0.asked) = None;
        let forget = Forget {
            test: self,
            written: Cell::new(false),
        };
        let ended = test(&mut |uids| {
            forget.written.set(true);
            self.record(&Marker {
                app: app.clone(),
                at: crate::recent::now_ms(),
                uids: uids.clone(),
            })
        });
        if matches!(ended, Err(TestError::NotAnswering)) && forget.written.replace(false) {
            self.0.unanswered.store(true, Ordering::Release);
        }
        Ok(ended)
    }

    /// Mutes the player for a moment. Blocks for its 10 seconds.
    pub(super) fn run(
        &self,
        name: String,
        app: &[AppMatch],
        way: Way,
        running: Running,
    ) -> Res<Outcome> {
        let ended = self.marked(name.clone(), |record| {
            tap::run(app, way, record, &running.stop)
        })?;
        match ended {
            Ok(Measured::Muted(reading)) => {
                *lock(&self.0.asked) = Some((name, reading));
                Ok(Outcome::Ask)
            }
            Ok(Measured::Refused(verdict)) => Ok(said(verdict, false)),
            Err(e) => Err(no_verdict(e)),
        }
    }

    /// Mutes the player and kills AudioMosh, if `alone` still says that no room is open then.
    /// Returns only when it did not.
    pub(super) fn crash(
        &self,
        name: String,
        app: &[AppMatch],
        alone: &dyn Fn() -> bool,
        running: Running,
    ) -> Res<()> {
        let worked = lock(&self.0.worked).clone();
        let Some(worked) = worked
            .filter(|(heard, _)| *heard == name)
            .map(|(_, way)| way)
        else {
            return Err(no_verdict(NOT_PROVEN));
        };
        let ended = self.marked(name, |record| {
            tap::crash(app, worked, record, alone, &running.stop)
        })?;
        match ended {
            Ok(never) => match never {},
            Err(e) => Err(no_verdict(e)),
        }
    }

    /// The verdict of the test that waits for `heard`. A player that played on through the first
    /// way is worth a try with the second.
    pub(super) fn heard(&self, heard: Heard) -> Res<Outcome> {
        let asked = lock(&self.0.asked).take();
        let (name, reading) = asked.ok_or("There is no test to answer for. Run it again.")?;
        log::note("silencing", || {
            format!(
                "did the music go silent with {}? {}. macOS reported the tap as muted: {}",
                reading.way.text(),
                match heard {
                    Heard::Silence => "yes, and it is back",
                    Heard::Music => "no, it played on",
                    Heard::StillSilent => "yes, and it is still silent",
                },
                reading.applied
            )
        });
        let verdict = tap::judge(reading, heard);
        if verdict == tap::Verdict::Works {
            *lock(&self.0.worked) = Some((name, reading.way));
        }
        let second_way = heard == Heard::Music && reading.way == Way::Created;
        Ok(said(verdict, second_way))
    }

    /// Logs whether the player came back by itself after AudioMosh died, and forgets the crash,
    /// unless what is left of its tap may still be there: then the next start cleans up and asks
    /// again.
    pub(super) fn came_back(&self, back: CameBack) -> Res<String> {
        let marker = lock(&self.0.left).take();
        let marker = marker.ok_or("There is no crash to answer for.")?;
        if self.0.cleaned.load(Ordering::Acquire) {
            self.forget();
        } else {
            log::note("silencing", || {
                format!("macOS has not answered the cleanup, so {FILE} stays for the next start")
            });
        }
        log::note("silencing", || {
            format!(
                "AudioMosh died with a player muted ({}, at {} ms) on {}. Did it come back by itself? {}",
                marker.app,
                marker.at,
                tap::system(),
                match back {
                    CameBack::Yes => "yes",
                    CameBack::No => "no",
                    CameBack::Unknown => "the person does not know",
                }
            )
        });
        Ok(match back {
            CameBack::Yes => "Good. The player comes back by itself when AudioMosh crashes, so there is nothing to repair. Send us the log.",
            CameBack::No => "Thank you, that is what we needed to know. If the player is still silent, pause it and play again. If that does not help, quit the player and open it again. Then send us the log.",
            CameBack::Unknown => "That is fine. If the player is silent now, pause it and play again. If that does not help, quit the player and open it again. If you can, run the crash test once more and listen for 10 seconds after the window is gone. Then send us the log.",
        }
        .into())
    }
}

/// Removes the file this test wrote when the test ends, a panic included.
struct Forget<'a> {
    test: &'a TapTest,
    written: Cell<bool>,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if self.written.get() {
            self.test.forget();
        }
    }
}

fn said(verdict: tap::Verdict, second_way: bool) -> Outcome {
    let says = verdict.says();
    log::note("silencing", || format!("verdict {verdict:?}. {says}"));
    Outcome::Done {
        verdict: verdict.into(),
        says: says.into(),
        second_way,
    }
}

/// A kill with nothing muted would say nothing about a crash, and macOS's own report of the mute
/// may only repeat what AudioMosh asked for. So the person's ears decide.
const NOT_PROVEN: &str = "First run Test silencing on this Mac with this player, and answer that the music went silent. Then run this test.";

fn no_verdict(e: impl std::fmt::Display) -> String {
    log::note("silencing", || format!("no verdict: {e}"));
    e.to_string()
}

fn to_json(marker: &Marker) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(marker)
}

/// A file that does not read is removed: it only says that there is a question to ask.
fn read(path: &Path) -> Option<Marker> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .ok()?;
    let marker = (bytes.len() as u64 <= MAX_FILE)
        .then(|| serde_json::from_slice::<Marker>(&bytes).ok())
        .flatten()
        .filter(Marker::is_valid);
    if marker.is_none() {
        log::note("silencing", || format!("{FILE} is unreadable; removed"));
        let _ = std::fs::remove_file(path);
    }
    marker
}

#[cfg(test)]
mod tests {
    use mosh_audio::silencing::tap::Levels;

    use super::super::SilencingTest;
    use super::super::tests::Dir;
    use super::*;

    fn uids() -> Uids {
        Uids {
            tap: "6F1A0F0E-0000-4000-8000-000000000001".into(),
            device: "6F1A0F0E-0000-4000-8000-000000000002".into(),
        }
    }

    fn marker() -> Marker {
        Marker {
            app: "Spotify".into(),
            at: 1_798_900_000_000,
            uids: uids(),
        }
    }

    fn open(dir: &Dir) -> TapTest {
        TapTest::load(Some(dir.0.join(FILE)))
    }

    /// v0.4.0 never reads this file, so it has a fixture and no module in `last-stable`.
    #[test]
    fn the_file_is_what_the_next_release_will_read() {
        crate::files::downgrade_fixture(FILE, &to_json(&marker()).unwrap());
    }

    #[test]
    fn a_death_while_muted_is_asked_about_until_it_is_answered() {
        let dir = Dir::new("tap-crash");
        assert_eq!(open(&dir).left(), None);
        assert!(open(&dir).record(&marker()));
        // The process ends here with the player muted.
        assert_eq!(open(&dir).left().as_deref(), Some("Spotify"));
        let next = open(&dir);
        next.remove_left(true);
        assert!(next.came_back(CameBack::Yes).is_ok());
        assert_eq!(next.left(), None);
        assert!(next.came_back(CameBack::Yes).is_err());
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn not_knowing_is_an_answer_too() {
        let dir = Dir::new("tap-unknown");
        assert!(open(&dir).record(&marker()));
        let next = open(&dir);
        next.remove_left(true);
        assert!(next.came_back(CameBack::Unknown).is_ok());
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn a_cleanup_macos_never_answered_is_tried_again_at_the_next_start() {
        let dir = Dir::new("tap-not-cleaned");
        assert!(open(&dir).record(&marker()));
        let next = open(&dir);
        assert!(next.came_back(CameBack::No).is_ok());
        assert_eq!(next.left(), None, "one answer is enough for this run");
        assert_eq!(open(&dir).left().as_deref(), Some("Spotify"));
    }

    #[test]
    fn a_build_that_never_asks_forgets_the_crash_once_it_cleaned_up() {
        let dir = Dir::new("tap-release");
        assert!(open(&dir).record(&marker()));
        open(&dir).remove_left(true);
        assert_eq!(open(&dir).left().as_deref(), Some("Spotify"));
        let release = open(&dir);
        release.remove_left(false);
        assert_eq!(release.left(), None);
        assert!(!dir.0.join(FILE).exists());
    }

    #[test]
    fn a_test_that_ends_leaves_no_question() {
        let dir = Dir::new("tap-ends");
        let test = open(&dir);
        let seen = test.marked("Spotify".into(), |record| {
            assert!(record(&uids()));
            Ok(open(&dir).left())
        });
        assert_eq!(seen.unwrap().unwrap().as_deref(), Some("Spotify"));
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn a_test_macos_never_answered_is_asked_about_at_the_next_start() {
        let dir = Dir::new("tap-stuck");
        let test = open(&dir);
        let hangs = |record: &mut dyn FnMut(&Uids) -> bool| {
            assert!(record(&uids()));
            Err::<(), _>(TestError::NotAnswering)
        };
        assert!(test.marked("Spotify".into(), hangs).unwrap().is_err());
        // Another try in the same run is refused, even once macOS answers again.
        let again = |_: &mut dyn FnMut(&Uids) -> bool| -> Result<(), TestError> {
            panic!("it must not start")
        };
        assert!(test.marked("Music".into(), again).is_err());
        assert_eq!(open(&dir).left().as_deref(), Some("Spotify"));
    }

    /// Core Audio was stuck before the test, or got stuck before the mute.
    #[test]
    fn a_test_that_wrote_nothing_may_run_again_once_macos_answers() {
        let dir = Dir::new("tap-stuck-before");
        let test = open(&dir);
        let stuck = test.marked("Spotify".into(), |_| Err::<(), _>(TestError::NotAnswering));
        assert!(matches!(stuck, Ok(Err(TestError::NotAnswering))));
        assert!(matches!(
            test.marked("Spotify".into(), |_| Ok(())),
            Ok(Ok(()))
        ));
    }

    #[test]
    fn a_test_macos_never_answered_says_how_to_get_the_sound_back() {
        let says = no_verdict(TestError::NotAnswering);
        for step in [
            "Wait a minute",
            "quit AudioMosh",
            "within a few minutes, restart the Mac",
            "sudo killall coreaudiod",
            "open AudioMosh again yourself",
        ] {
            assert!(says.contains(step), "{step}");
        }
    }

    #[test]
    fn a_test_that_panics_leaves_no_question() {
        let dir = Dir::new("tap-panics");
        let test = open(&dir);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = test.marked::<()>("Spotify".into(), |record| {
                assert!(record(&uids()));
                panic!("the test fails");
            });
        }));
        assert!(panicked.is_err());
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn nothing_is_muted_before_the_question_is_answered_or_without_a_file() {
        let dir = Dir::new("tap-refused");
        assert!(open(&dir).record(&marker()));
        let left = open(&dir);
        assert!(
            left.marked::<()>("Music".into(), |_| panic!("it ran"))
                .is_err()
        );
        assert_eq!(left.left().as_deref(), Some("Spotify"));
        let nowhere = TapTest::load(None);
        let written = nowhere.marked("Spotify".into(), |record| Ok(record(&uids())));
        assert!(!written.unwrap().unwrap());
    }

    #[test]
    fn a_file_that_makes_no_sense_asks_nothing_and_goes() {
        let dir = Dir::new("tap-bad");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE);
        let long = Marker {
            app: "x".repeat(MAX_APP_CHARS + 1),
            ..marker()
        };
        let mut not_ours = marker();
        not_ours.uids.device = "BuiltInSpeakerDevice".into();
        for bad in [
            b"not json".to_vec(),
            b"{}".to_vec(),
            to_json(&long).unwrap(),
            to_json(&not_ours).unwrap(),
            vec![b' '; MAX_FILE as usize + 1],
        ] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(open(&dir).left(), None);
            assert!(!path.exists());
        }
        let mut later = serde_json::to_value(marker()).unwrap();
        later["later"] = 1.into();
        std::fs::write(&path, later.to_string()).unwrap();
        assert_eq!(open(&dir).left().as_deref(), Some("Spotify"));
    }

    /// `test` after a mute in `way` that waits for the person's answer.
    fn measured(test: &TapTest, way: Way) {
        *lock(&test.0.asked) = Some((
            "Music".into(),
            Reading {
                way,
                applied: true,
                levels: Levels {
                    before_db: -18.0,
                    muted_db: -18.0,
                    after_db: -18.0,
                },
            },
        ));
    }

    #[test]
    fn a_player_that_played_on_is_offered_the_second_way_once() {
        let test = TapTest::default();
        for (way, heard, offered) in [
            (Way::Created, Heard::Music, true),
            (Way::Created, Heard::Silence, false),
            (Way::Created, Heard::StillSilent, false),
            (Way::Switched, Heard::Music, false),
        ] {
            measured(&test, way);
            let Ok(Outcome::Done { second_way, .. }) = test.heard(heard) else {
                panic!("no verdict");
            };
            assert_eq!(second_way, offered, "{way:?} {heard:?}");
        }
    }

    #[test]
    fn the_crash_test_uses_the_way_that_silenced_the_player() {
        let test = TapTest::default();
        measured(&test, Way::Created);
        test.heard(Heard::Music).unwrap();
        assert_eq!(*lock(&test.0.worked), None);
        measured(&test, Way::Switched);
        test.heard(Heard::Silence).unwrap();
        assert_eq!(*lock(&test.0.worked), Some(("Music".into(), Way::Switched)));
    }

    #[test]
    fn an_answer_needs_a_test_and_counts_once() {
        let test = TapTest::default();
        assert!(test.heard(Heard::Silence).is_err());
        measured(&test, Way::Switched);
        let Ok(Outcome::Done { says, .. }) = test.heard(Heard::Silence) else {
            panic!("no verdict");
        };
        assert_eq!(says, tap::Verdict::Works.says());
        assert!(test.heard(Heard::Silence).is_err());
    }

    /// On Linux and Windows the tests refuse, and on macOS no such app plays. So `crash` returns.
    #[test]
    fn a_test_that_cannot_run_frees_the_slot_and_leaves_no_file() {
        let dir = Dir::new("tap-none");
        let (slot, test) = (SilencingTest::default(), open(&dir));
        let app = [AppMatch::Name("no such app".into())];
        let ran = test.run("x".into(), &app, Way::Created, slot.begin().unwrap());
        assert!(ran.is_err());
        let died = test.crash("x".into(), &app, &|| false, slot.begin().unwrap());
        assert!(died.is_err());
        assert!(slot.begin().is_ok() && !dir.0.join(FILE).exists());
    }
}
