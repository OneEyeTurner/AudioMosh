//! Whether a PC can silence a player for "Hear it with the room" (docs/design/hear-with-room.md).
//!
//! On Windows the only way to silence a player is to set its audio session's volume near zero and
//! undo that in the capture. That works only if process loopback hears an app after its session
//! volume, which Microsoft documents nowhere. This test answers it on a real PC with the music
//! the person already plays. It turns that one player down and up a few times ([`STEPS`]), reads
//! its level in three places each time, and [`judge`] says what the readings mean.
//!
//! The rules and the arithmetic are here, so their tests run on every OS. Only Windows can run
//! the test itself (`capture::windows::probe`). [`tap`] is the same question for macOS.

use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::capture::AppMatch;

#[cfg(any(target_os = "macos", test))]
pub(crate) mod deadline;
pub mod tap;

/// The session volume "Hear it with the room" would silence a player with, -54 dB.
pub const NEAR_SILENT: f32 = 0.002;
/// The quietest the person's own volume may be. Lower, and [`NEAR_SILENT`] is too close to it to
/// tell the two apart.
pub const MIN_OWN: f32 = 0.1;

/// A level at the player's own volume under this is a pause or a passage too quiet to read.
const TOO_QUIET_DB: f64 = -50.0;
/// How far the song may move between the two readings on either side of a step.
const SONG_MOVES_DB: f64 = 8.0;
/// How far a step may miss what it should read. The song plays on between two readings, so this
/// is wide. The two answers are 12 dB apart at a quarter and 34 dB or more near silence.
const STEP_DB: f64 = 4.0;
/// How far the undo may miss. Both sides of it are read over the same seconds, so the song
/// cancels out.
const UNDO_DB: f64 = 1.0;
/// How much quieter the speakers must get.
const SPEAKERS_DROP_DB: f64 = 30.0;

/// The volume of one reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The volume the player had.
    Own,
    /// A quarter of it.
    Quarter,
    /// [`NEAR_SILENT`].
    NearSilent,
}

/// The readings in order. Each turned-down one stands between two at the player's own volume, so
/// a song that gets louder or quieter shows, and each is taken twice.
pub const STEPS: [Step; 9] = [
    Step::Own,
    Step::Quarter,
    Step::Own,
    Step::NearSilent,
    Step::Own,
    Step::Quarter,
    Step::Own,
    Step::NearSilent,
    Step::Own,
];

impl Step {
    /// The session volume of this step for a player whose own volume is `own`.
    pub fn volume(self, own: f32) -> f32 {
        match self {
            Step::Own => own,
            Step::Quarter => own * 0.25,
            Step::NearSilent => NEAR_SILENT,
        }
    }
}

/// The player's level over one step, in dB of full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// From process loopback, before any undo.
    pub raw_db: f64,
    /// From the capture a share uses, which undoes the session volume.
    pub undone_db: f64,
    /// From what the output device plays, every app in it. `None` when that could not be read.
    pub speakers_db: Option<f64>,
}

/// The level of `samples` in dB of full scale: -200 for silence and for no samples at all.
pub fn level_db(samples: &[f32]) -> f64 {
    let sum: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    10.0 * (sum / samples.len().max(1) as f64).max(1e-20).log10()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Loopback follows the volume, the undo holds and the speakers go quiet.
    Works,
    /// As [`Verdict::Works`], but nothing read the speakers.
    WorksSpeakersUnread,
    /// As [`Verdict::Works`], but the speakers stayed loud.
    SpeakersLoud,
    /// Loopback does not follow the volume: Windows hands it out before the volume.
    BeforeVolume,
    /// Neither loopback nor the speakers got quieter, so nothing says that the volume changed.
    DidNotTake,
    /// Loopback follows the volume, and the capture does not undo it right.
    UndoOff,
    TooQuiet,
    SongChanged,
    /// The readings fit neither answer.
    Unclear,
}

impl Verdict {
    /// What to tell the person who ran the test.
    pub fn says(self) -> &'static str {
        match self {
            Verdict::Works => {
                "Silencing works on this PC. AudioMosh turned the player down to almost nothing and still heard it at its full level."
            }
            Verdict::WorksSpeakersUnread => {
                "Silencing looks right on this PC, but AudioMosh could not measure your speakers. Write down whether the player went almost silent."
            }
            Verdict::SpeakersLoud => {
                "AudioMosh heard the player right, but your speakers did not go quiet. Another app may have been playing. Close it and test again."
            }
            Verdict::BeforeVolume => {
                "On this PC Windows gives AudioMosh the player's sound before its volume is applied. Silencing needs a change in AudioMosh before it can work here."
            }
            Verdict::DidNotTake => {
                "AudioMosh turned the player down, but it did not go quiet, so the test learned nothing. The player may set its own volume back, or another app was playing. Close other apps and test again, or pick another player."
            }
            Verdict::UndoOff => {
                "AudioMosh heard the player get quieter and could not bring it back to its full level. Silencing does not work on this PC yet."
            }
            Verdict::TooQuiet => {
                "The music was too quiet or paused, so the test cannot tell. Play something louder and test again."
            }
            Verdict::SongChanged => {
                "The music got much louder or quieter during the test, so the test cannot tell. Pick a song with a steady level and test again."
            }
            Verdict::Unclear => {
                "The numbers fit neither answer. Send the log, and test again with another song if you can."
            }
        }
    }
}

/// How one kind of step changed the levels, each against the mean of the readings before and
/// after it. All but the undo's errors are averaged over the times the step was taken.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// What the session volume alone explains.
    pub expected_db: f64,
    pub raw_db: f64,
    pub undone_db: f64,
    /// By how much the undo missed, each time the step was taken. The song cancels out of these,
    /// and a mean would hide two misses in opposite directions.
    pub undo_errors_db: Vec<f64>,
    pub speakers_db: Option<f64>,
}

/// How `step` changed the levels of a player whose own volume is `own`.
pub fn change(own: f32, readings: &[Reading; STEPS.len()], step: Step) -> Change {
    let expected_db = 20.0 * f64::from(step.volume(own) / own).log10();
    let at: Vec<usize> = (1..STEPS.len() - 1).filter(|&i| STEPS[i] == step).collect();
    let moved = |of: &dyn Fn(&Reading) -> f64| -> Vec<f64> {
        at.iter()
            .map(|&i| of(&readings[i]) - (of(&readings[i - 1]) + of(&readings[i + 1])) / 2.0)
            .collect()
    };
    let mean = |of: &dyn Fn(&Reading) -> f64| moved(of).iter().sum::<f64>() / at.len() as f64;
    let read = readings.iter().all(|r| r.speakers_db.is_some());
    Change {
        expected_db,
        raw_db: mean(&|r| r.raw_db),
        undone_db: mean(&|r| r.undone_db),
        undo_errors_db: moved(&|r| r.undone_db - r.raw_db)
            .into_iter()
            .map(|db| db + expected_db)
            .collect(),
        speakers_db: read.then(|| mean(&|r| r.speakers_db.unwrap_or_default())),
    }
}

/// What the readings of [`STEPS`] say of a player whose own volume is `own`.
pub fn judge(own: f32, readings: &[Reading; STEPS.len()]) -> Verdict {
    let songs: Vec<f64> = STEPS
        .iter()
        .zip(readings)
        .filter(|(s, _)| **s == Step::Own)
        .map(|(_, r)| r.undone_db)
        .collect();
    if songs.iter().any(|&db| db < TOO_QUIET_DB) {
        return Verdict::TooQuiet;
    }
    if songs
        .windows(2)
        .any(|w| (w[0] - w[1]).abs() > SONG_MOVES_DB)
    {
        return Verdict::SongChanged;
    }
    let both = [Step::Quarter, Step::NearSilent].map(|step| change(own, readings, step));
    let speakers_db = both[1].speakers_db;
    let speakers_loud = speakers_db.is_some_and(|db| db > -SPEAKERS_DROP_DB);
    if both.iter().all(|c| c.raw_db.abs() <= STEP_DB) {
        return if speakers_loud {
            Verdict::DidNotTake
        } else {
            Verdict::BeforeVolume
        };
    }
    if !both
        .iter()
        .all(|c| (c.raw_db - c.expected_db).abs() <= STEP_DB)
    {
        return Verdict::Unclear;
    }
    if both
        .iter()
        .flat_map(|c| &c.undo_errors_db)
        .any(|db| db.abs() > UNDO_DB)
    {
        return Verdict::UndoOff;
    }
    if speakers_loud {
        Verdict::SpeakersLoud
    } else if speakers_db.is_none() {
        Verdict::WorksSpeakersUnread
    } else {
        Verdict::Works
    }
}

/// A player's session volume that AudioMosh is about to change: enough to find the session again
/// and put it back after a crash. Windows saves the volume for the app's next sessions, so it
/// outlives both programs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lowered {
    /// The session identifier, which names the app on one output device and is the same for the
    /// app's next session there. It holds the path of the app, so it never goes in the log.
    pub session: String,
    /// The volume it had.
    pub was: f32,
    /// The volumes AudioMosh sets.
    pub set: Vec<f32>,
}

impl Lowered {
    /// The most bytes of a session identifier. Windows' own take a few hundred: a device's id, the
    /// path of the app and a GUID.
    pub const MAX_SESSION: usize = 4096;
    /// The most volumes AudioMosh sets on one session. The test sets two.
    pub const MAX_SET: usize = 8;

    /// What to set a session at `now` to: the volume it had, when `now` is one AudioMosh set.
    /// `None` leaves it, because it is back already or someone moved the slider since.
    pub fn put_back(&self, now: f32) -> Option<f32> {
        let near = |v: f32| (now - v).abs() <= v * 0.05;
        let ours = !near(self.was) && self.set.iter().any(|&v| near(v));
        ours.then_some(self.was)
    }

    /// Whether the volumes are ones a session can have and nothing is over its limit. A file can
    /// hold anything.
    pub fn is_valid(&self) -> bool {
        let ok = |v: &f32| (0.0..=1.0).contains(v);
        self.session.len() <= Self::MAX_SESSION
            && self.set.len() <= Self::MAX_SET
            && ok(&self.was)
            && self.set.iter().all(ok)
    }
}

/// What [`restore`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    /// The app's session is there, and is not at a volume AudioMosh set.
    Done,
    /// The app has no session now. Its next one starts at the saved volume, so try again then.
    NoSession,
}

#[derive(Debug, thiserror::Error)]
pub enum TestError {
    #[error("This test does not run on this system.")]
    Unsupported,
    /// Nothing was changed, and the person can fix why.
    #[error("{0}")]
    Refused(&'static str),
    #[error("The test was stopped.")]
    Stopped,
    #[error("The test failed: {0}")]
    Backend(String),
    /// A call into macOS's audio system missed its deadline. Its thread may still hold a tap.
    #[error("{}", tap::NOT_ANSWERING)]
    NotAnswering,
}

/// Runs the test on the one player that `app` matches, in about 12 seconds, and logs every number.
/// `record` gets what will change before it changes, and stops the test by returning false.
/// `stop` ends it early. However it ends, the player's volume is put back first, except when the
/// process is killed: then [`restore`] puts it back from the record.
pub fn run(
    app: &[AppMatch],
    record: &mut (dyn FnMut(&Lowered) -> bool + Send),
    stop: &AtomicBool,
) -> Result<Verdict, TestError> {
    #[cfg(target_os = "windows")]
    return crate::capture::windows::probe::run(app, record, stop);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, record, stop);
        Err(TestError::Unsupported)
    }
}

/// Puts back the volume of a player that a killed test left turned down.
pub fn restore(lowered: &Lowered) -> Result<Restored, TestError> {
    #[cfg(target_os = "windows")]
    return crate::capture::windows::probe::restore(lowered);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = lowered;
        Err(TestError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PC as the test sees it.
    #[derive(Clone, Copy)]
    struct Pc {
        own: f32,
        /// The player's level in each step, before any volume.
        song_db: [f64; STEPS.len()],
        /// Process loopback hears the app after its session volume.
        after_volume: bool,
        /// The capture's gain misses by this much on a turned-down step.
        undo_off_db: f64,
        /// Another app's level at the speakers.
        other_db: f64,
    }

    const PC: Pc = Pc {
        own: 1.0,
        song_db: [
            -18.0, -20.5, -17.0, -19.0, -21.0, -16.5, -18.5, -20.0, -17.5,
        ],
        after_volume: true,
        undo_off_db: 0.0,
        other_db: -200.0,
    };

    impl Pc {
        fn readings(self) -> [Reading; STEPS.len()] {
            std::array::from_fn(|i| {
                let volume_db = 20.0 * f64::from(STEPS[i].volume(self.own)).log10();
                let song = self.song_db[i];
                let raw_db = song + if self.after_volume { volume_db } else { 0.0 };
                let off = if STEPS[i] == Step::Own {
                    0.0
                } else {
                    self.undo_off_db
                };
                let power = |db: f64| 10f64.powf(db / 10.0);
                let speakers = power(song + volume_db) + power(self.other_db);
                Reading {
                    raw_db,
                    // A boosted sample is clamped to full scale.
                    undone_db: (raw_db - volume_db + off).min(0.0),
                    speakers_db: Some(10.0 * speakers.log10()),
                }
            })
        }

        fn verdict(self) -> Verdict {
            judge(self.own, &self.readings())
        }
    }

    #[test]
    fn a_pc_that_hears_the_player_after_its_volume_works_at_any_own_volume() {
        for own in [1.0, 0.5, MIN_OWN] {
            assert_eq!(Pc { own, ..PC }.verdict(), Verdict::Works, "at {own}");
        }
    }

    #[test]
    fn a_pc_that_hears_the_player_before_its_volume_is_told_apart() {
        for own in [1.0, 0.5, MIN_OWN] {
            let pc = Pc {
                own,
                after_volume: false,
                ..PC
            };
            assert_eq!(pc.verdict(), Verdict::BeforeVolume, "at {own}");
        }
    }

    #[test]
    fn a_volume_that_did_not_take_is_not_read_as_loopback_before_the_volume() {
        // The player sets its volume back at once, so every step sounds like its own volume.
        let mut readings = PC.readings();
        for (r, song_db) in readings.iter_mut().zip(PC.song_db) {
            (r.raw_db, r.undone_db, r.speakers_db) = (song_db, song_db, Some(song_db));
        }
        assert_eq!(judge(1.0, &readings), Verdict::DidNotTake);
        let before = Pc {
            after_volume: false,
            ..PC
        };
        let covered = Pc {
            other_db: -30.0,
            ..before
        };
        assert_eq!(covered.verdict(), Verdict::DidNotTake, "another app plays");
        let mut unread = before.readings();
        unread[4].speakers_db = None;
        assert_eq!(judge(1.0, &unread), Verdict::BeforeVolume);
    }

    #[test]
    fn an_undo_that_misses_once_or_both_ways_is_not_averaged_away() {
        // Steps 1 and 5 are the two at a quarter.
        for (a, b) in [(1.5, -1.5), (1.5, 0.0), (0.0, -1.5)] {
            let mut readings = PC.readings();
            readings[1].undone_db += a;
            readings[5].undone_db += b;
            assert_eq!(judge(1.0, &readings), Verdict::UndoOff, "{a} and {b} dB");
        }
    }

    #[test]
    fn an_undo_that_misses_by_more_than_a_decibel_shows_through_a_changing_song() {
        for (undo_off_db, want) in [
            (0.8, Verdict::Works),
            (1.3, Verdict::UndoOff),
            (-1.3, Verdict::UndoOff),
            (-12.0, Verdict::UndoOff),
        ] {
            let pc = Pc { undo_off_db, ..PC };
            assert_eq!(pc.verdict(), want, "{undo_off_db} dB off");
        }
    }

    #[test]
    fn speakers_that_stay_loud_or_cannot_be_read_are_said() {
        let other = |other_db| Pc { other_db, ..PC };
        assert_eq!(other(-30.0).verdict(), Verdict::SpeakersLoud);
        assert_eq!(other(-60.0).verdict(), Verdict::Works);
        let mut readings = PC.readings();
        readings[4].speakers_db = None;
        assert_eq!(judge(1.0, &readings), Verdict::WorksSpeakersUnread);
    }

    #[test]
    fn a_pause_or_a_song_that_jumps_is_no_answer() {
        let silent = Pc {
            song_db: [-200.0; STEPS.len()],
            ..PC
        };
        assert_eq!(silent.verdict(), Verdict::TooQuiet);
        let mut paused = PC;
        paused.song_db[6..].fill(-200.0);
        assert_eq!(paused.verdict(), Verdict::TooQuiet);
        let mut jumps = PC;
        jumps.song_db[4..].fill(-30.0);
        assert_eq!(jumps.verdict(), Verdict::SongChanged);
    }

    #[test]
    fn readings_that_fit_neither_answer_are_unclear() {
        // Loopback that follows half of the volume, in dB.
        let mut readings = PC.readings();
        for (i, r) in readings.iter_mut().enumerate() {
            r.raw_db = (r.raw_db + PC.song_db[i]) / 2.0;
        }
        assert_eq!(judge(1.0, &readings), Verdict::Unclear);
    }

    #[test]
    fn a_level_is_the_power_of_every_sample() {
        assert_eq!(level_db(&[1.0, -1.0]), 0.0);
        assert!((level_db(&[0.5; 8]) + 6.0206).abs() < 1e-3);
        assert_eq!(level_db(&[0.0; 8]), -200.0);
        assert_eq!(level_db(&[]), -200.0);
    }

    fn lowered(was: f32) -> Lowered {
        Lowered {
            session: "{device}|Spotify.exe%b{0}".into(),
            was,
            set: vec![Step::Quarter.volume(was), NEAR_SILENT],
        }
    }

    #[test]
    fn only_a_volume_the_test_set_is_put_back() {
        for was in [1.0, 0.5, MIN_OWN] {
            let l = lowered(was);
            for &v in &l.set {
                assert_eq!(l.put_back(v), Some(was));
            }
            assert_eq!(l.put_back(was), None, "it is back");
            assert_eq!(l.put_back(was * 0.7), None, "the user moved it");
            assert_eq!(l.put_back(0.0), None, "the user moved it to nothing");
        }
    }

    #[test]
    fn a_record_over_a_limit_is_not_valid() {
        let session = |n| Lowered {
            session: "x".repeat(n),
            ..lowered(1.0)
        };
        assert!(session(Lowered::MAX_SESSION).is_valid());
        assert!(!session(Lowered::MAX_SESSION + 1).is_valid());
        let set = |n| Lowered {
            set: vec![0.25; n],
            ..lowered(1.0)
        };
        assert!(set(Lowered::MAX_SET).is_valid());
        assert!(!set(Lowered::MAX_SET + 1).is_valid());
    }

    #[test]
    fn a_record_with_a_volume_no_session_has_is_not_valid() {
        assert!(lowered(1.0).is_valid());
        for v in [f32::NAN, -0.1, 1.5, f32::INFINITY] {
            assert!(
                !Lowered {
                    was: v,
                    ..lowered(1.0)
                }
                .is_valid()
            );
            assert!(
                !Lowered {
                    set: vec![v],
                    ..lowered(1.0)
                }
                .is_valid()
            );
        }
    }
}
