//! Whether a Mac can silence a player for "Hear it with the room", and what happens to the player
//! when AudioMosh dies while it is silenced.
//!
//! A process tap set to `CATapMutedWhenTapped` should keep the player off the speakers while
//! AudioMosh reads the tap, and still hand over its sound. [`run`] reads the tap of a share
//! unmuted, muted and unmuted again. Nothing on macOS says whether the speakers went quiet: a tap
//! hears an app before the output device, and one project found that `ProcessIsAudible` and the
//! device's process mute do not follow a tap's mute. So the person who listens says it ([`Heard`]),
//! and [`judge`] puts the two together.
//!
//! There are two ways to mute ([`Way`]). The log holds the mute behavior that macOS reports for the
//! tap after each mute, so a mute that macOS ignored reads apart from one that does not work.
//!
//! Core Audio can stop answering, for every app on the Mac. So each call the tests make has a
//! deadline (`silencing::deadline`), and [`TestError::NotAnswering`] tells the person how to get
//! the sound back.
//!
//! [`crash`] kills this process while the player is silenced. Apple does not say what becomes of
//! the player then, and one project reports that it stays silent.
//!
//! The rules are here, so their tests run on every OS. Only macOS runs the tests themselves
//! (`capture::macos::probe`).

use std::convert::Infallible;
#[cfg(any(target_os = "macos", test))]
use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(any(target_os = "macos", test))]
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};
#[cfg(any(target_os = "macos", test))]
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[cfg(any(target_os = "macos", test))]
use super::deadline::{self, Calls, Ended, Left};
use super::{SONG_MOVES_DB, STEP_DB, TOO_QUIET_DB, TestError};
use crate::capture::{AppInfo, AppMatch};
#[cfg(any(target_os = "macos", test))]
use crate::log;

/// What macOS needs for a process tap. `AudioHardwareCreateProcessTap` arrived in 14.2.
pub const TOO_OLD: &str = "This test needs macOS 14.2 or later. Update macOS to run it.";
/// Under this a tap delivered zeros. macOS hands them over when it may not record audio, and so
/// does a paused player.
const NOTHING_DB: f64 = -150.0;
/// A tap that falls this far with the mute lost the player. No song is taken for that.
const TAP_LOST_DB: f64 = -20.0;

/// What to tell the person when macOS's audio system stopped answering, in the test and wherever
/// AudioMosh then refuses to use it. Waiting comes first, as it may only be slow. Then quitting: it takes the tap and any open question
/// about the permission with it. The app then ends with [`exit_now`], so an update cannot reopen it.
pub const NOT_ANSWERING: &str = "macOS's audio system stopped answering AudioMosh. Wait a minute and try again: AudioMosh goes on once macOS answers. If it does not, or an app stays silent, quit AudioMosh. If sound does not come back within a few minutes, restart the Mac. Or open Terminal, type sudo killall coreaudiod, press Return and enter your password. That restarts only the audio system. Other apps may stay quiet until you quit them and open them again. Then open AudioMosh again yourself: Restart to update only quits it now. If macOS asked whether AudioMosh may record audio and the question stayed open, that is the likely cause: answer it right away next time.";

/// Why a call into macOS's audio system has no result. No other OS gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unanswered {
    /// Nothing may count on macOS's audio system until it answers again ([`stuck`]).
    #[error("{}", NOT_ANSWERING)]
    Stuck,
    /// macOS did not do this in time, and the person may ask for it again.
    #[error(
        "macOS did not {} in time. {} a moment and try again. If that does not help, quit AudioMosh and open it again yourself: Restart to update only quits it now. Or restart the Mac.",
        .0.what(),
        .0.first()
    )]
    Late(Request),
    #[error("AudioMosh made a mistake")]
    Died,
}

/// What a person asks macOS's audio system for, and may ask for again after a miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    ListApps,
    StartShare,
    ListInputs,
    OpenInput,
    ListOutputs,
    OpenOutput,
}

impl Request {
    /// Completes "macOS did not ... in time".
    fn what(self) -> &'static str {
        match self {
            Request::ListApps => "list the playing apps",
            Request::StartShare => "start the share",
            Request::ListInputs => "list the input devices",
            Request::OpenInput => "open the input device",
            Request::ListOutputs => "list the output devices",
            Request::OpenOutput => "open the output device",
        }
    }

    /// What to do before trying again, up to "a moment": answer the question macOS may be asking.
    fn first(self) -> &'static str {
        match self {
            Request::ListApps | Request::StartShare => {
                "If it is asking whether AudioMosh may record audio, answer that first. Then wait"
            }
            Request::ListInputs | Request::OpenInput => {
                "If it is asking whether AudioMosh may use the microphone, answer that first. Then wait"
            }
            Request::ListOutputs | Request::OpenOutput => "Wait",
        }
    }
}

/// What to tell the person once when the stage hand-off's mute or unmute of the app they share got
/// no answer. Both come right by themselves if macOS answers later: a late mute is taken back, and a
/// late unmute lands.
pub(crate) const MUTE_NOT_ANSWERED: &str = "macOS did not answer, so the app you share may be silent at your speakers. If it stays silent, stop sharing it or quit AudioMosh.";

/// What to tell the person when a share leaves the stage after [`MISSED_MUTES`].
pub(crate) const MUTES_OFF: &str = "macOS stopped answering twice when AudioMosh muted an app, so AudioMosh mutes no more apps until you quit it and open it again. You keep hearing the app you share.";

/// After this many mutes of a shared app that macOS did not answer in time, none is asked for in
/// this run any more. Each one can stop the sound of the whole Mac for as long as it hangs.
#[cfg(any(target_os = "macos", test))]
const MISSED_MUTES: u32 = 2;

/// For a call, or the few that build or destroy a tap. macOS needs well under a second for them:
/// on a CI runner a whole test that builds a tap and destroys it takes 0.1 to 0.4 s. Any miss but
/// that of opening the output device refuses every room until macOS answers again, so a Mac that is
/// only slow should not reach it.
#[cfg(target_os = "macos")]
pub(crate) const CALL: Duration = Duration::from_secs(10);

/// For a list of apps or devices, which macOS reads in milliseconds. A miss costs one more click,
/// so it is shorter than [`CALL`]: the song reader and the hand-off give a whole step, list
/// included, 5 s.
#[cfg(target_os = "macos")]
pub(crate) const LIST: Duration = Duration::from_secs(4);

/// For the first start of a capture, which waits while macOS asks whether AudioMosh may record
/// audio. Nothing public tells that wait from a hang. Core Audio gives up on the question after 60 s
/// (Chromium, `catap_audio_input_stream.mm`), and this leaves it the time to say so.
#[cfg(target_os = "macos")]
pub(crate) const FIRST_START: Duration = Duration::from_secs(90);

#[cfg(target_os = "macos")]
pub(crate) static CORE_AUDIO: Server = Server::new(crate::capture::macos::answers, CALL);

/// What this process knows about an audio server that can stop answering. Tests have their own.
///
/// A missed deadline of [`Server::bounded`] makes it stuck: nothing in this process may count on the server then. It is
/// over once every thread that may be inside the server has come back and the server answers a
/// question ([`Server::wait_for_answer`]).
#[cfg(any(target_os = "macos", test))]
pub(crate) struct Server {
    state: Mutex<State>,
    /// Asks the server something that changes nothing and needs no permission, and says whether it
    /// answered.
    answers: fn() -> bool,
    /// An answer that takes longer does not count. Also the pause before the next question.
    patience: Duration,
}

#[cfg(any(target_os = "macos", test))]
struct State {
    health: Health,
    /// The threads that may be inside the server now, those nobody waits for included.
    inside: usize,
    /// Whether a thread runs [`Server::wait_for_answer`].
    asking: bool,
    /// The mutes of shared apps that missed their deadline in this run.
    missed_mutes: u32,
    /// What missed its deadline in [`Server::attempt`], each alive while its thread is.
    late: Vec<(Request, Weak<()>)>,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Health {
    Answers,
    /// A call missed its deadline.
    Stuck,
    /// A test found that the question about recording audio ran out with nobody answering it. Every
    /// call came back, and Chromium found that none gets through to Core Audio any more.
    StuckForGood,
}

/// A thread that may be inside the server. It lives on that thread and ends with it.
#[cfg(any(target_os = "macos", test))]
struct Inside(&'static Server);

#[cfg(any(target_os = "macos", test))]
impl Drop for Inside {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.inside -= 1;
        self.0.ask_again(state);
    }
}

#[cfg(any(target_os = "macos", test))]
impl Server {
    pub(crate) const fn new(answers: fn() -> bool, patience: Duration) -> Server {
        Server {
            state: Mutex::new(State {
                health: Health::Answers,
                inside: 0,
                asking: false,
                missed_mutes: 0,
                late: Vec::new(),
            }),
            answers,
            patience,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stuck(&self) -> bool {
        self.lock().health != Health::Answers
    }

    /// Counts a mute of a shared app that missed its deadline.
    pub(crate) fn mute_missed(&self) {
        let mut state = self.lock();
        state.missed_mutes += 1;
        let last = state.missed_mutes == MISSED_MUTES;
        drop(state);
        if last {
            log::note("silencing", || MUTES_OFF.into());
        }
    }

    /// Whether the stage hand-off mutes no more apps in this run.
    pub(crate) fn mutes_off(&self) -> bool {
        self.lock().missed_mutes >= MISSED_MUTES
    }

    pub(crate) fn unanswered(&self) -> bool {
        let state = self.lock();
        state.inside > 0 || state.health != Health::Answers
    }

    /// Runs `work` with a deadline for each of its calls. While the server is stuck, nothing
    /// starts.
    pub(crate) fn bounded<T, Q, A>(
        &'static self,
        work: impl FnOnce(&Calls<Q, A>) -> Result<T, TestError> + Send + 'static,
        answer: impl FnMut(Q) -> A,
    ) -> Result<T, TestError>
    where
        T: Send + 'static,
        Q: Send + 'static,
        A: Send + 'static,
    {
        let inside = {
            let mut state = self.lock();
            if state.health != Health::Answers {
                return Err(TestError::NotAnswering);
            }
            state.inside += 1;
            Inside(self)
        };
        let work = move |calls: &Calls<Q, A>| {
            let _inside = inside;
            work(calls)
        };
        match deadline::run(work, answer) {
            Ok(Err(TestError::NotAnswering)) => {
                // Also when another call missed its deadline meanwhile.
                self.lock().health = Health::StuckForGood;
                Err(TestError::NotAnswering)
            }
            Ok(ended) => ended,
            Err(Ended::Late(what, within)) => {
                log::note("silencing", || {
                    format!("macOS did not answer within {within:?}: {what}")
                });
                let mut state = self.lock();
                if state.health == Health::Answers {
                    state.health = Health::Stuck;
                }
                // The thread may have come back before this.
                self.ask_again(state);
                Err(TestError::NotAnswering)
            }
            Err(Ended::Died) => Err(TestError::Backend("AudioMosh made a mistake".into())),
        }
    }

    /// Runs `f`, which the person can ask for again, and waits for it `within` at most. A miss does
    /// not make the server stuck, which would refuse every room: macOS may only wait for the
    /// person's answer about the permission. While a late one hangs, the same request misses at
    /// once, so they do not pile up. What `f` returns too late is dropped on its own thread.
    pub(crate) fn attempt<T: Send + 'static>(
        &'static self,
        request: Request,
        within: Duration,
        f: impl FnOnce(&Calls<Infallible, ()>) -> T + Send + 'static,
    ) -> Result<T, Unanswered> {
        let here = Arc::new(());
        let hangs = Arc::downgrade(&here);
        let inside = {
            let mut state = self.lock();
            if state.health != Health::Answers {
                return Err(Unanswered::Stuck);
            }
            state.late.retain(|(_, here)| here.strong_count() > 0);
            if state.late.iter().any(|(late, _)| *late == request) {
                return Err(Unanswered::Late(request));
            }
            state.inside += 1;
            Inside(self)
        };
        let what = request.what();
        let tried = deadline::run(
            move |calls: &Calls<Infallible, ()>| {
                let _inside = inside;
                let _here = here;
                calls.call(what, within, || f(calls))
            },
            |never| match never {},
        );
        match tried {
            Ok(Ok(out)) => Ok(out),
            Ok(Err(Left)) | Err(Ended::Late(..)) => {
                log::note("app", || format!("macOS did not {what} within {within:?}"));
                self.lock().late.push((request, hangs));
                Err(Unanswered::Late(request))
            }
            Err(Ended::Died) => Err(Unanswered::Died),
        }
    }

    /// Runs `f`, which gives something back to the server, and waits for it `within` at most. Where
    /// that cannot start, because the server is stuck or has no thread to spare, `f` runs on a
    /// thread nobody waits for. It never runs, and is never dropped, on the caller's thread: either
    /// could block there for good.
    pub(crate) fn let_go(
        &'static self,
        what: &'static str,
        within: Duration,
        f: impl FnOnce() + Send + 'static,
    ) {
        let waiting = Arc::new(Mutex::new(Some(f)));
        let take =
            |from: &Mutex<Option<_>>| from.lock().unwrap_or_else(PoisonError::into_inner).take();
        let started = Arc::clone(&waiting);
        let _ = self.bounded(
            move |calls: &Calls<Infallible, ()>| {
                if let Some(f) = take(&started) {
                    calls.clean_up(what, within, f);
                }
                Ok(())
            },
            |never| match never {},
        );
        let Some(f) = take(&waiting) else {
            return;
        };
        // A spawn that fails drops its closure here, and with it only the wrapper: `f` leaks. What
        // it holds then stays with the server until AudioMosh quits, which is better than a hang.
        let f = ManuallyDrop::new(f);
        self.lock().inside += 1;
        let inside = Inside(self);
        let spawned = std::thread::Builder::new().spawn(move || {
            let _inside = inside;
            ManuallyDrop::into_inner(f)();
        });
        if let Err(e) = spawned {
            log::note("silencing", || format!("{what} waits for the quit: {e}"));
        }
    }

    /// A server of a test, which lives as long as the test's threads may.
    #[cfg(test)]
    pub(crate) fn fake(answers: fn() -> bool) -> &'static Server {
        Box::leak(Box::new(Server::new(answers, Duration::from_millis(50))))
    }

    #[cfg(test)]
    pub(crate) fn inside(&self) -> usize {
        self.lock().inside
    }

    /// Starts to ask a stuck server whether it answers, once no thread is inside it.
    fn ask_again(&'static self, mut state: MutexGuard<'_, State>) {
        if state.health != Health::Stuck || state.inside > 0 || state.asking {
            return;
        }
        state.asking = true;
        drop(state);
        let asks = std::thread::Builder::new().spawn(|| self.wait_for_answer());
        if asks.is_err() {
            // It stays stuck until the next thread comes back, or AudioMosh quits.
            self.lock().asking = false;
        }
    }

    /// Asks until the server answers in time, which ends being stuck. A question that hangs keeps
    /// the server stuck, and only this thread waits for it.
    fn wait_for_answer(&'static self) {
        loop {
            let asked = Instant::now();
            let answered = (self.answers)() && asked.elapsed() < self.patience;
            let mut state = self.lock();
            // The end of a tap went in meanwhile, and asks again when it comes back. Or a test found
            // that an answer proves nothing any more.
            if state.inside > 0 || state.health != Health::Stuck {
                state.asking = false;
                return;
            }
            if answered {
                state.health = Health::Answers;
                state.asking = false;
                drop(state);
                log::note("silencing", || {
                    "macOS answers again, so rooms and shares open again".into()
                });
                return;
            }
            drop(state);
            std::thread::sleep(self.patience);
        }
    }
}

/// Whether a call of this process missed its deadline and macOS has not answered since. These count:
/// each call of a silencing test, its list of apps and the cleanup at the start, a mute or unmute of
/// a shared app, the end of a share's tap, and the closing of an audio device. So does a question
/// about recording audio that a test left open. A [`Request`] that came too late does not.
pub fn stuck() -> bool {
    #[cfg(target_os = "macos")]
    return CORE_AUDIO.stuck();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Whether a thread may wait inside Core Audio now: a run with a deadline is not through, or Core
/// Audio is [`stuck`].
pub fn unanswered() -> bool {
    #[cfg(target_os = "macos")]
    return CORE_AUDIO.unanswered();
    #[cfg(not(target_os = "macos"))]
    false
}

/// How the tap comes to be muted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    /// A tap of its own is created already muted, as Apple's sample does. The first way.
    Created,
    /// The running tap of an ordinary share is switched to muted, as the stage hand-off does. The
    /// second way, only after the first did not silence the player.
    Switched,
}

impl Way {
    /// For the log.
    pub fn text(self) -> &'static str {
        match self {
            Way::Switched => "a running tap switched to muted",
            Way::Created => "a tap created muted",
        }
    }
}

/// The player's level in the tap, in dB of full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub before_db: f64,
    pub muted_db: f64,
    pub after_db: f64,
}

impl Levels {
    /// How the mute changed the level, against the mean of the readings around it.
    pub fn change_db(&self) -> f64 {
        self.muted_db - (self.before_db + self.after_db) / 2.0
    }

    fn are_numbers(&self) -> bool {
        [self.before_db, self.muted_db, self.after_db]
            .iter()
            .all(|db| db.is_finite())
    }
}

/// One finished mute, as AudioMosh saw it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub way: Way,
    /// Whether macOS reported the tap as muted at the end of the muted seconds.
    pub applied: bool,
    pub levels: Levels,
}

/// The answer to "Did the music go silent?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Heard {
    /// Yes, and it is back.
    Silence,
    /// No, it played on.
    Music,
    /// Yes, and it is still silent.
    StillSilent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Silent at the speakers, at full level in the tap, and back.
    Works,
    /// The player did not come back with the end of the tap.
    StaysSilent,
    /// macOS reported the tap as muted and the tap held its level, and the person still heard the
    /// player.
    NotSilenced,
    /// The person still heard the player, and macOS did not report the tap as muted. So this says
    /// nothing about what a mute does.
    NotApplied,
    /// The tap lost the player with the mute.
    TapLost,
    /// The tap delivered zeros, so nothing was muted.
    NoSound,
    TooQuiet,
    SongChanged,
    Unclear,
}

impl Verdict {
    /// What to tell the person who ran the test.
    pub fn says(self) -> &'static str {
        match self {
            Verdict::Works => {
                "Silencing works on this Mac. The player went silent at your speakers and AudioMosh still heard it at its full level."
            }
            Verdict::StaysSilent => {
                "The player went silent and did not come back. Quit AudioMosh. If the player is still silent, pause it and play again. If that does not help, quit the player and open it again. Then send the log."
            }
            Verdict::NotSilenced => {
                "AudioMosh asked macOS to silence the player, and you still heard it. Close other apps that play sound and test again, or try another player."
            }
            Verdict::NotApplied => {
                "You still heard the player, and macOS did not report it as muted. So the mute may never have been applied, and this does not say whether muting works. Send the log."
            }
            Verdict::TapLost => {
                "AudioMosh stopped hearing the player while it was silenced. Silencing does not work on this Mac yet."
            }
            Verdict::NoSound => {
                "AudioMosh heard nothing from that app, so it did not silence it. If the music is playing, macOS does not let AudioMosh record audio yet. Turn AudioMosh on in System Settings, Privacy & Security, Screen & System Audio Recording. Then test again."
            }
            Verdict::TooQuiet => {
                "The music was too quiet or paused to tell. Play something louder and test again."
            }
            Verdict::SongChanged => {
                "The music got much louder or quieter during the test, so the test cannot tell. Pick a song with a steady level and test again."
            }
            Verdict::Unclear => {
                "The numbers fit no answer. Send the log, and test again with another song if you can."
            }
        }
    }
}

/// Why a player at `before_db` must not be muted: the test could not tell a tap that goes quiet.
pub fn refusal(before_db: f64) -> Option<Verdict> {
    if before_db < NOTHING_DB {
        Some(Verdict::NoSound)
    } else if !before_db.is_finite() {
        Some(Verdict::Unclear)
    } else if before_db < TOO_QUIET_DB {
        Some(Verdict::TooQuiet)
    } else {
        None
    }
}

/// What the tap's levels, its mute behavior and the person's ears say together.
pub fn judge(reading: Reading, heard: Heard) -> Verdict {
    let levels = reading.levels;
    if heard == Heard::StillSilent {
        return Verdict::StaysSilent;
    }
    if !levels.are_numbers() {
        return Verdict::Unclear;
    }
    if levels.before_db < TOO_QUIET_DB || levels.after_db < TOO_QUIET_DB {
        return Verdict::TooQuiet;
    }
    if (levels.before_db - levels.after_db).abs() > SONG_MOVES_DB {
        return Verdict::SongChanged;
    }
    let change_db = levels.change_db();
    if change_db <= TAP_LOST_DB {
        Verdict::TapLost
    } else if change_db.abs() > STEP_DB {
        Verdict::Unclear
    } else if heard == Heard::Silence {
        Verdict::Works
    } else if reading.applied {
        Verdict::NotSilenced
    } else {
        Verdict::NotApplied
    }
}

/// Why AudioMosh must not kill itself now, if it must not: `alone` is false when a room is open
/// or opens. The caller has made sure that the person heard this way silence this player.
pub fn spared(alone: bool) -> Option<&'static str> {
    (!alone).then_some(
        "A room is open or opening, so AudioMosh did not end itself. The player has its sound back. Leave the room and test again.",
    )
}

/// The names of a tap and of the aggregate device that reads it. Both are random UUIDs, so they
/// find exactly these two again after a crash, in case macOS kept them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uids {
    pub tap: String,
    pub device: String,
}

impl Uids {
    /// Whether both have the shape of `NSUUID.UUIDString`, which is all AudioMosh gives out. A
    /// device of the user has another name, so a changed file cannot have it destroyed.
    pub fn is_valid(&self) -> bool {
        [&self.tap, &self.device].iter().all(|uid| {
            uid.len() == 36
                && uid.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => matches!(b, b'0'..=b'9' | b'A'..=b'F'),
                })
        })
    }
}

/// What [`run`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measured {
    /// Nothing was muted, and why.
    Refused(Verdict),
    /// The player was muted and is not any more. [`judge`] needs the person's answer.
    Muted(Reading),
}

/// Whether this Mac has process taps. False on every other OS.
pub fn supported() -> bool {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::can_tap();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Ends the process without the exit handlers of the libraries it loaded: Core Audio's could wait
/// for a call that never comes back. Only for the very end, with everything of ours closed.
#[cfg(target_os = "macos")]
pub fn exit_now() -> ! {
    crate::capture::macos::probe::exit_now()
}

/// The version and the build of macOS, for the log.
pub fn system() -> String {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::system();
    #[cfg(not(target_os = "macos"))]
    std::env::consts::OS.into()
}

/// The apps that play, for the person to pick from. It blocks for 10 s at most.
pub fn list_apps() -> Result<Vec<AppInfo>, TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::list_apps();
    #[cfg(not(target_os = "macos"))]
    Err(TestError::Unsupported)
}

/// Mutes the player that `app` matches for about 4 s in the given `way`, in a test of about 10 s, and
/// logs every number and the mute behavior macOS reports. `record` gets the names of the tap before
/// a muted one is created or a running one is switched, and stops the test by returning false. `stop` ends it early. However it ends, the tap
/// is destroyed first, except with [`TestError::NotAnswering`].
pub fn run(
    app: &[AppMatch],
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    stop: &Arc<AtomicBool>,
) -> Result<Measured, TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::run(app, way, record, stop);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, way, record, stop);
        Err(TestError::Unsupported)
    }
}

/// Mutes the player as [`run`] does, and after 4 s kills this process with SIGKILL. `way` is the one
/// the person heard silence this player earlier. `alone` says
/// right before the kill whether this member is still outside a room. It returns only when it did
/// not kill ([`spared`] has the rule): then the tap is destroyed.
pub fn crash(
    app: &[AppMatch],
    way: Way,
    record: &mut dyn FnMut(&Uids) -> bool,
    alone: &dyn Fn() -> bool,
    stop: &Arc<AtomicBool>,
) -> Result<Infallible, TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::crash(app, way, record, alone, stop);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, way, record, alone, stop);
        Err(TestError::Unsupported)
    }
}

/// Destroys what a dead process left of a tap, if macOS kept any of it and shows it to this one,
/// and logs what it found. A second call finds nothing. It blocks for 10 s at most, and an error
/// says that macOS did not answer.
pub fn remove_left(uids: &Uids) -> Result<(), TestError> {
    #[cfg(target_os = "macos")]
    return crate::capture::macos::probe::remove_left(uids);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = uids;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    use super::*;

    const LEVELS: Levels = Levels {
        before_db: -18.0,
        muted_db: -19.5,
        after_db: -17.0,
    };

    /// The verdict on a mute that macOS reported as applied.
    fn judge(levels: Levels, heard: Heard) -> Verdict {
        let way = Way::Switched;
        let applied = true;
        super::judge(
            Reading {
                way,
                applied,
                levels,
            },
            heard,
        )
    }

    #[test]
    fn a_mute_macos_does_not_report_is_no_proof_that_muting_fails() {
        let reading = Reading {
            way: Way::Switched,
            applied: false,
            levels: LEVELS,
        };
        let heard = |heard| super::judge(reading, heard);
        assert_eq!(heard(Heard::Music), Verdict::NotApplied);
        assert_eq!(heard(Heard::Silence), Verdict::Works, "ears win");
    }

    #[test]
    fn levels_that_are_no_numbers_never_work() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for i in 0..3 {
                let mut db = [-18.0; 3];
                db[i] = bad;
                let [before_db, muted_db, after_db] = db;
                let levels = Levels {
                    before_db,
                    muted_db,
                    after_db,
                };
                assert_eq!(judge(levels, Heard::Silence), Verdict::Unclear, "{db:?}");
            }
            assert!(refusal(bad).is_some(), "{bad} is never muted");
        }
    }

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(60);

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + LONG;
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A call that hangs until the sender is dropped, and misses its deadline.
    fn miss(server: &'static Server) -> std::sync::mpsc::Sender<()> {
        let (release, released) = std::sync::mpsc::channel::<()>();
        server.let_go("ending a tap", SHORT, move || {
            let _ = released.recv();
        });
        release
    }

    fn runs(server: &'static Server) -> Result<(), TestError> {
        server.bounded(|_: &Calls<(), ()>| Ok(()), |()| ())
    }

    #[test]
    fn a_run_is_unanswered_until_it_is_through() {
        let server = Server::fake(|| false);
        let during = server.bounded(
            |calls: &Calls<(), bool>| Ok(calls.ask(())?),
            |()| server.unanswered(),
        );
        assert!(during.unwrap());
        assert!(!server.unanswered());
    }

    /// What ends a tap holds the tap, so even its drop must not happen on the caller's thread.
    #[test]
    fn after_one_miss_nothing_more_starts_and_nothing_waits() {
        struct Tap(std::sync::mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Tap {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }

        let server = Server::fake(|| false);
        let release = miss(server);
        assert!(server.stuck() && server.unanswered());
        let next = server.bounded(
            |_: &Calls<(), ()>| -> Result<(), TestError> { panic!("it must not start") },
            |()| (),
        );
        assert!(matches!(next, Err(TestError::NotAnswering)));

        let (hold, held) = std::sync::mpsc::channel::<()>();
        let (say, said) = std::sync::mpsc::channel();
        let tap = Tap(say);
        server.let_go("ending another tap", LONG, move || {
            let _ = held.recv();
            drop(tap);
        });
        assert!(said.try_recv().is_err(), "nobody waited for it");
        drop((release, hold));
        let ended_on = said.recv_timeout(LONG).unwrap();
        assert_ne!(ended_on, std::thread::current().id());
    }

    #[test]
    fn a_stuck_server_is_used_again_once_every_late_call_is_back_and_it_answers() {
        static ANSWERS: AtomicBool = AtomicBool::new(true);
        static ASKED: AtomicBool = AtomicBool::new(false);
        let server = Server::fake(|| {
            ASKED.store(true, Relaxed);
            ANSWERS.load(Relaxed)
        });
        let first = miss(server);
        // The end of another tap, which nobody waits for.
        let second = miss(server);
        drop(first);
        wait_until("the first call is back", || server.inside() == 1);
        std::thread::sleep(SHORT);
        assert!(!ASKED.load(Relaxed), "asked while a call hangs");
        assert!(server.stuck());

        ANSWERS.store(false, Relaxed);
        drop(second);
        wait_until("it is asked", || ASKED.load(Relaxed));
        std::thread::sleep(SHORT * 2);
        assert!(server.stuck(), "the server did not answer");
        assert!(matches!(runs(server), Err(TestError::NotAnswering)));

        ANSWERS.store(true, Relaxed);
        wait_until("it answers", || !server.stuck());
        assert!(!server.unanswered());
        assert!(runs(server).is_ok());

        // And a later miss counts like the first.
        let again = miss(server);
        assert!(server.stuck());
        drop(again);
        wait_until("it answers once more", || !server.stuck());
    }

    /// A list that hangs until the sender is dropped.
    fn late_list(server: &'static Server) -> std::sync::mpsc::Sender<()> {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let listed = server.attempt(Request::ListApps, SHORT, move |_| {
            let _ = released.recv();
        });
        assert_eq!(listed, Err(Unanswered::Late(Request::ListApps)));
        release
    }

    #[test]
    fn a_list_that_hangs_is_said_and_refuses_nothing_else() {
        let server = Server::fake(|| panic!("a late list is not waited out"));
        let asked = Instant::now();
        let release = late_list(server);
        assert!(asked.elapsed() < LONG / 2);
        assert!(!server.stuck(), "rooms stay open");
        assert!(server.unanswered(), "the app must not exit as usual");

        // The same list does not hang a second thread. Anything else may start.
        let again = server.attempt(Request::ListApps, LONG, |_| panic!("it must not start"));
        assert_eq!(again, Err::<(), _>(Unanswered::Late(Request::ListApps)));
        assert_eq!(server.attempt(Request::ListOutputs, LONG, |_| 7), Ok(7));
        assert!(runs(server).is_ok());

        drop(release);
        wait_until("the late list is back", || !server.unanswered());
        assert_eq!(server.attempt(Request::ListApps, LONG, |_| 7), Ok(7));
    }

    #[test]
    fn no_list_starts_while_the_server_is_stuck() {
        let server = Server::fake(|| true);
        let late = late_list(server);
        let hangs = miss(server);
        let list = || server.attempt(Request::ListApps, LONG, |_| ());
        assert_eq!(list(), Err(Unanswered::Stuck), "it says the most it knows");
        assert_eq!(Unanswered::Stuck.to_string(), NOT_ANSWERING);
        drop((late, hangs));
        wait_until("it answers", || !server.stuck());
        assert_eq!(list(), Ok(()));
    }

    /// A tap or an output device that opens when nobody waits any more must not run on. The person
    /// may only have taken long over the question about the permission, so nothing else is refused.
    #[test]
    fn what_opens_too_late_is_closed_on_its_own_thread_and_refuses_nothing_else() {
        struct Opened(std::sync::mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Opened {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }

        let server = Server::fake(|| panic!("it is not waited out"));
        for request in [Request::StartShare, Request::OpenOutput, Request::OpenInput] {
            let (release, released) = std::sync::mpsc::channel::<()>();
            let (say, closed) = std::sync::mpsc::channel();
            let (tell, told) = std::sync::mpsc::channel();
            let opened = server.attempt(request, SHORT, move |calls| {
                let _ = released.recv();
                let _ = tell.send(calls.check().is_err());
                Opened(say)
            });
            assert_eq!(opened.err(), Some(Unanswered::Late(request)));
            assert!(!server.stuck(), "rooms and shares stay open");
            assert!(runs(server).is_ok());
            let again = server.attempt(request, LONG, |_| panic!("they pile up"));
            assert_eq!(again, Err::<(), _>(Unanswered::Late(request)));

            assert!(closed.try_recv().is_err());
            drop(release);
            assert_eq!(
                told.recv_timeout(LONG),
                Ok(true),
                "it hears that it is late"
            );
            let closed_on = closed.recv_timeout(LONG).unwrap();
            assert_ne!(closed_on, std::thread::current().id());
            wait_until("the late one is back", || !server.unanswered());
            assert_eq!(server.attempt(request, LONG, |_| 7), Ok(7));
        }
    }

    #[test]
    fn a_miss_names_only_the_question_that_fits() {
        let says = |request| Unanswered::Late(request).to_string();
        let end = "a moment and try again. If that does not help, quit AudioMosh and open it again yourself: Restart to update only quits it now. Or restart the Mac.";
        for (request, start) in [
            (
                Request::StartShare,
                "macOS did not start the share in time. If it is asking whether AudioMosh may record audio, answer that first. Then wait",
            ),
            (
                Request::OpenInput,
                "macOS did not open the input device in time. If it is asking whether AudioMosh may use the microphone, answer that first. Then wait",
            ),
            (
                Request::OpenOutput,
                "macOS did not open the output device in time. Wait",
            ),
        ] {
            assert_eq!(says(request), format!("{start} {end}"));
        }
        assert!(says(Request::ListApps).contains("may record audio"));
        assert!(says(Request::ListInputs).contains("the microphone"));
        assert!(!says(Request::ListOutputs).contains("asking"));
    }

    #[test]
    fn a_permission_question_left_open_is_not_waited_out() {
        let server = Server::fake(|| true);
        let left_open = server.bounded(
            |_: &Calls<(), ()>| -> Result<(), TestError> { Err(TestError::NotAnswering) },
            |()| (),
        );
        assert!(left_open.is_err());
        server.let_go("ending a tap", LONG, || ());
        wait_until("the tap ended", || server.inside() == 0);
        std::thread::sleep(SHORT * 2);
        assert!(server.stuck());
    }

    /// The end of a share misses its deadline while the test waits for the permission.
    #[test]
    fn a_permission_question_left_open_counts_when_macos_is_stuck_already() {
        let server = Server::fake(|| true);
        let left_open = server.bounded(
            |calls: &Calls<(), ()>| -> Result<(), TestError> {
                calls.ask(())?;
                Err(TestError::NotAnswering)
            },
            |()| {
                drop(miss(server));
                assert!(server.stuck());
            },
        );
        assert!(left_open.is_err());
        wait_until("every call is back", || server.inside() == 0);
        std::thread::sleep(SHORT * 4);
        assert!(server.stuck());
    }

    #[test]
    fn audiomosh_ends_itself_only_outside_a_room() {
        assert_eq!(spared(true), None);
        assert!(spared(false).is_some(), "in a room");
    }

    #[test]
    fn only_names_audiomosh_gives_out_are_valid() {
        let ours = "6F1A0F0E-0000-4000-8000-000000000001";
        let valid = |tap: &str, device: &str| {
            let (tap, device) = (tap.into(), device.into());
            Uids { tap, device }.is_valid()
        };
        assert!(valid(ours, ours));
        for other in [
            "",
            "BuiltInSpeakerDevice",
            "~:AMS2_Aggregate:0",
            "6f1a0f0e-0000-4000-8000-000000000001",
            "6F1A0F0E000004000080000000000000001-",
            "6F1A0F0E-0000-4000-8000-00000000001",
            "6F1A0F0E-0000-4000-8000-000000000001 ",
            "G F1A0F0-0000-4000-8000-00000000000é",
        ] {
            assert!(!valid(other, ours) && !valid(ours, other), "{other}");
        }
    }

    #[test]
    fn a_silent_player_at_full_level_in_the_tap_works() {
        assert_eq!(judge(LEVELS, Heard::Silence), Verdict::Works);
        for off in [-3.9, 3.9] {
            let muted_db = -17.5 + off;
            let levels = Levels { muted_db, ..LEVELS };
            assert_eq!(judge(levels, Heard::Silence), Verdict::Works, "{off} dB");
        }
    }

    #[test]
    fn a_player_the_person_still_heard_is_not_silenced() {
        assert_eq!(judge(LEVELS, Heard::Music), Verdict::NotSilenced);
    }

    #[test]
    fn a_player_that_stays_silent_is_said_whatever_the_levels() {
        let ended = Levels {
            after_db: -200.0,
            ..LEVELS
        };
        for levels in [LEVELS, ended] {
            assert_eq!(judge(levels, Heard::StillSilent), Verdict::StaysSilent);
        }
    }

    #[test]
    fn a_tap_that_goes_quiet_with_the_mute_is_lost() {
        for muted_db in [-200.0, -60.0] {
            let levels = Levels { muted_db, ..LEVELS };
            for heard in [Heard::Silence, Heard::Music] {
                assert_eq!(judge(levels, heard), Verdict::TapLost, "{muted_db} dB");
            }
        }
    }

    #[test]
    fn a_level_between_the_answers_is_unclear() {
        for muted_db in [-25.0, -10.0] {
            let levels = Levels { muted_db, ..LEVELS };
            assert_eq!(judge(levels, Heard::Silence), Verdict::Unclear);
        }
    }

    #[test]
    fn a_song_that_ends_or_jumps_is_no_answer() {
        let after = |after_db| Levels { after_db, ..LEVELS };
        assert_eq!(judge(after(-200.0), Heard::Silence), Verdict::TooQuiet);
        assert_eq!(judge(after(-27.0), Heard::Silence), Verdict::SongChanged);
    }

    #[test]
    fn a_player_the_tap_does_not_hear_is_never_muted() {
        assert_eq!(refusal(-200.0), Some(Verdict::NoSound));
        assert_eq!(refusal(-60.0), Some(Verdict::TooQuiet));
        assert_eq!(refusal(-30.0), None);
    }
}
