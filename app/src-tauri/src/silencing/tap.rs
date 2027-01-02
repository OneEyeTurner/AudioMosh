//! The macOS tests of `mosh_audio::silencing::tap`: the mute, and a crash while the player is muted.
//!
//! The mute lives in a tap of this process, so there is no volume to put back. But nothing proves
//! that macOS gives the player its sound back when the process dies. So before each mute the app
//! writes [`FILE`], and removes it once the tap is gone. A start that finds the file knows that the
//! process died in between, by the crash test or by accident. It removes what is left of the tap
//! and asks the person whether the music came back by itself.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mosh_audio::capture::AppMatch;
use mosh_audio::log;
use mosh_audio::silencing::tap::{self, Heard, Levels, Measured, Uids};
use serde::{Deserialize, Serialize};

use super::{Outcome, Running, lock};
use crate::commands::Res;

/// The one player that is muted now, or was when AudioMosh died. Not `monitor.json`: that file
/// lists volumes to put back and goes once the list is empty.
pub const FILE: &str = "silenced.json";
const MAX_FILE: u64 = 4096;
/// A UUID has 36.
const MAX_UID: usize = 64;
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
            && [&self.uids.tap, &self.uids.device]
                .iter()
                .all(|u| u.len() <= MAX_UID)
    }
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    /// What an earlier process left, until the person says how the player fared.
    left: Mutex<Option<Marker>>,
    /// The levels of a test that waits for what the person heard.
    asked: Mutex<Option<Levels>>,
}

#[derive(Clone, Default)]
pub struct TapTest(Arc<Inner>);

impl TapTest {
    pub(super) fn load(path: Option<PathBuf>) -> TapTest {
        let left = path.as_deref().and_then(read);
        TapTest(Arc::new(Inner {
            path,
            left: Mutex::new(left),
            asked: Mutex::default(),
        }))
    }

    /// The player that was muted when AudioMosh died, while the person has not said how it fared.
    pub fn left(&self) -> Option<String> {
        lock(&self.0.left).as_ref().map(|m| m.app.clone())
    }

    /// Removes what is left of a dead process's tap. macOS may take its time, so off the main
    /// thread.
    pub(super) fn remove_left(&self) {
        let marker = lock(&self.0.left).clone();
        if let Some(m) = marker {
            tap::remove_left(&m.uids);
        }
    }

    /// False when the file could not be written: the player must not be muted then.
    fn record(&self, marker: &Marker) -> bool {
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

    /// Runs `test` with a `record` that writes the file, and removes the file once `test` is back:
    /// its tap is gone then.
    fn marked<T>(
        &self,
        app: String,
        test: impl FnOnce(&mut dyn FnMut(&Uids) -> bool) -> T,
    ) -> Res<T> {
        if self.left().is_some() {
            return Err("First answer what happened to the music the last time.".into());
        }
        *lock(&self.0.asked) = None;
        let _forget = Forget(self);
        Ok(test(&mut |uids| {
            self.record(&Marker {
                app: app.clone(),
                at: crate::recent::now_ms(),
                uids: uids.clone(),
            })
        }))
    }

    /// Mutes the player for a moment. Blocks for its 9 seconds.
    pub(super) fn run(&self, name: String, app: &[AppMatch], running: Running) -> Res<Outcome> {
        let ended = self.marked(name, |record| tap::run(app, record, &running.stop))?;
        match ended {
            Ok(Measured::Muted(levels)) => {
                *lock(&self.0.asked) = Some(levels);
                Ok(Outcome::Ask)
            }
            Ok(Measured::Refused(verdict)) => Ok(said(verdict)),
            Err(e) => Err(no_verdict(e)),
        }
    }

    /// Mutes the player and kills AudioMosh. Returns only when it did not.
    pub(super) fn crash(&self, name: String, app: &[AppMatch], running: Running) -> Res<()> {
        let ended = self.marked(name, |record| tap::crash(app, record, &running.stop))?;
        match ended {
            Ok(never) => match never {},
            Err(e) => Err(no_verdict(e)),
        }
    }

    /// The verdict of the test that waits for `heard`.
    pub(super) fn heard(&self, heard: Heard) -> Res<Outcome> {
        let levels = lock(&self.0.asked).take();
        let levels = levels.ok_or("There is no test to answer for. Run it again.")?;
        log::note("silencing", || {
            format!("did the music go silent? {heard:?}")
        });
        Ok(said(tap::judge(levels, heard)))
    }

    /// Logs whether the player came back by itself after AudioMosh died, and forgets the crash.
    pub(super) fn came_back(&self, back: bool) -> Res<String> {
        let marker = lock(&self.0.left).take();
        let marker = marker.ok_or("There is no crash to answer for.")?;
        self.forget();
        log::note("silencing", || {
            format!(
                "AudioMosh died with a player muted ({}, at {} ms) on {}. Did it come back by itself? {}",
                marker.app,
                marker.at,
                tap::system(),
                if back { "yes" } else { "no" }
            )
        });
        Ok(if back {
            "Good. The player comes back by itself when AudioMosh crashes, so there is nothing to repair. Send us the log."
        } else {
            "Thank you, that is what we needed to know. If the player is still silent, pause it and play again. If that does not help, quit the player and open it again. Then send us the log."
        }
        .into())
    }
}

/// Removes the file when the test ends, a panic included.
struct Forget<'a>(&'a TapTest);

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.0.forget();
    }
}

fn said(verdict: tap::Verdict) -> Outcome {
    let says = verdict.says();
    log::note("silencing", || format!("verdict {verdict:?}. {says}"));
    Outcome::Done {
        verdict: verdict.into(),
        says: says.into(),
    }
}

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
        assert!(next.came_back(true).is_ok());
        assert_eq!(next.left(), None);
        assert!(next.came_back(true).is_err());
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn a_test_that_ends_leaves_no_question() {
        let dir = Dir::new("tap-ends");
        let test = open(&dir);
        let seen = test.marked("Spotify".into(), |record| {
            assert!(record(&uids()));
            open(&dir).left()
        });
        assert_eq!(seen.unwrap().as_deref(), Some("Spotify"));
        assert_eq!(open(&dir).left(), None);
    }

    #[test]
    fn a_test_that_panics_leaves_no_question() {
        let dir = Dir::new("tap-panics");
        let test = open(&dir);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = test.marked("Spotify".into(), |record| {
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
        assert!(left.marked("Music".into(), |_| panic!("it ran")).is_err());
        assert_eq!(left.left().as_deref(), Some("Spotify"));
        let nowhere = TapTest::load(None);
        assert_eq!(
            nowhere.marked("Spotify".into(), |record| record(&uids())),
            Ok(false)
        );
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
        for bad in [
            b"not json".to_vec(),
            b"{}".to_vec(),
            to_json(&long).unwrap(),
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

    #[test]
    fn an_answer_needs_a_test_and_counts_once() {
        let test = TapTest::default();
        assert!(test.heard(Heard::Silence).is_err());
        *lock(&test.0.asked) = Some(Levels {
            before_db: -18.0,
            muted_db: -18.0,
            after_db: -18.0,
        });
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
        let ran = test.run("x".into(), &app, slot.begin().unwrap());
        assert!(ran.is_err());
        let died = test.crash("x".into(), &app, slot.begin().unwrap());
        assert!(died.is_err());
        assert!(slot.begin().is_ok() && !dir.0.join(FILE).exists());
    }
}
