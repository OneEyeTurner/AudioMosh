//! The pure half of Windows control: which media sessions are a share's players, and which of an
//! app's sessions a call acts on. Windows builds it over SMTC, and tests on every OS over a fake.
//!
//! A media session of the System Media Transport Controls (SMTC) names its app only by an AUMID
//! and carries no pid, so [`aumid::wanted`] matches it to the share, as what's playing does. An
//! app can hold several sessions under one AUMID, such as Edge with a tab each, and the hand-off
//! takes them as one player named by the AUMID ([`Apps`]). SMTC names no session either, so
//! [`Ours`] keeps the sessions AudioMosh paused, and a play goes to those.

use std::sync::{Mutex, MutexGuard, PoisonError};

use mosh_core::handoff::RESUME_TRIES;

use super::ControlError;
use super::media::{self, Status};
use super::{PlayerRef, Target};
use crate::playing::aumid::{self, Ident};

/// The share's players: each AUMID among `aumids` that `target` wants, once, in order. `procs`
/// are the processes of the shared apps, or of the excluded apps for a share of everything. A
/// session of AudioMosh's own process (`own`) is never one. SMTC names no process, so the owner
/// is the AUMID too: a player that quit and came back under it counts as the same one.
pub fn players(target: &Target, aumids: &[String], procs: &[Ident], own: &Ident) -> Vec<PlayerRef> {
    let ours = |id: &str| aumid::wanted(&Target::Apps(Vec::new()), id, std::slice::from_ref(own));
    let mut names: Vec<&String> = Vec::new();
    for id in aumids {
        if !ours(id) && aumid::wanted(target, id, procs) && !names.contains(&id) {
            names.push(id);
        }
    }
    names
        .into_iter()
        .map(|n| PlayerRef {
            name: n.clone(),
            owner: n.clone(),
        })
        .collect()
}

/// An app's sessions as one player: playing while one plays, else unknown while one does not
/// say, else paused while one is paused, else stopped. Unknown for no session.
pub fn status_of(states: &[Option<Status>]) -> Option<Status> {
    if states.contains(&Some(Status::Playing)) {
        Some(Status::Playing)
    } else if states.is_empty() || states.contains(&None) {
        None
    } else if states.contains(&Some(Status::Paused)) {
        Some(Status::Paused)
    } else {
        Some(Status::Stopped)
    }
}

/// What the hand-off and the room's keys ask of a player, by their MPRIS names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    Pause,
    Play,
    PlayPause,
    Next,
    Previous,
}

impl Call {
    /// The call an MPRIS method names, such as `Pause`.
    pub fn of_method(method: &str) -> Option<Call> {
        match method {
            "Pause" => Some(Call::Pause),
            "Play" => Some(Call::Play),
            "PlayPause" => Some(Call::PlayPause),
            "Next" => Some(Call::Next),
            "Previous" => Some(Call::Previous),
            _ => None,
        }
    }

    /// The call an MPRIS property says a player allows, such as `CanPause`.
    pub fn of_property(property: &str) -> Option<Call> {
        match property {
            "CanPause" => Some(Call::Pause),
            "CanPlay" => Some(Call::Play),
            "CanGoNext" => Some(Call::Next),
            "CanGoPrevious" => Some(Call::Previous),
            _ => None,
        }
    }
}

/// The sessions, by index, that `call` acts on by their states alone: a pause each that plays; a
/// play the first that is paused, never more, since a state does not say who paused it; a toggle
/// or a skip the first that plays, else the first that is paused, else the first. [`Apps`] sends a
/// play, and a toggle or a skip while none plays, to the sessions AudioMosh paused instead, while
/// one of them is still paused.
pub fn acts_on(call: Call, states: &[Option<Status>]) -> Vec<usize> {
    let each = |want: Status| -> Vec<usize> {
        (0..states.len())
            .filter(|&i| states[i] == Some(want))
            .collect()
    };
    match call {
        Call::Pause => each(Status::Playing),
        Call::Play => states
            .iter()
            .position(|s| *s == Some(Status::Paused))
            .into_iter()
            .collect(),
        Call::PlayPause | Call::Next | Call::Previous => {
            let first = |want: Status| states.iter().position(|s| *s == Some(want));
            first(Status::Playing)
                .or_else(|| first(Status::Paused))
                .or((!states.is_empty()).then_some(0))
                .into_iter()
                .collect()
        }
    }
}

/// One media session: the real one on Windows, a fake in tests. A clone is the same session, and
/// equal to it.
pub trait MediaSession: Clone + PartialEq {
    /// How it plays. A session that is opening or changing tracks has not said.
    fn status(&self) -> Option<Status>;
    /// Whether the session takes `call` now.
    fn allows(&self, call: Call) -> bool;
    /// Sends `call`. `ControlError::Timeout` when it did not answer in time; it may still land.
    fn send(&self, call: Call) -> Result<(), ControlError>;
}

/// The media sessions there are now.
pub trait Sessions {
    type Session: MediaSession;
    /// The sessions of the app with this AUMID.
    fn of(&self, aumid: &str) -> Result<Vec<Self::Session>, ControlError>;
}

/// The sessions AudioMosh paused, by AUMID, until a play starts them or they fail
/// [`RESUME_TRIES`] plays. Kept across calls, since each call lists the sessions again and SMTC
/// names no session.
pub struct Ours<S>(Mutex<Vec<(String, Vec<Kept<S>>)>>);

/// A session AudioMosh paused, and the plays it failed since.
struct Kept<S> {
    session: S,
    fails: u8,
}

impl<S: MediaSession> Ours<S> {
    pub const fn new() -> Ours<S> {
        Ours(Mutex::new(Vec::new()))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(String, Vec<Kept<S>>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The kept sessions of `aumid` that read paused now. It only reads: `can` runs beside the
    /// calls that pause and play, and a write here could undo theirs.
    fn paused(&self, aumid: &str) -> Vec<S> {
        let kept: Vec<S> = (self.lock().iter())
            .find(|(id, _)| id == aumid)
            .map(|(_, kept)| kept.iter().map(|k| k.session.clone()).collect())
            .unwrap_or_default();
        (kept.into_iter())
            .filter(|s| s.status() == Some(Status::Paused))
            .collect()
    }

    /// Keeps `sessions` for `aumid`, in place of what it kept before.
    fn set(&self, aumid: &str, sessions: Vec<S>) {
        let mut all = self.lock();
        all.retain(|(id, _)| id != aumid);
        if !sessions.is_empty() {
            let kept = (sessions.into_iter()).map(|session| Kept { session, fails: 0 });
            all.push((aumid.to_owned(), kept.collect()));
        }
    }

    /// After a play went to kept sessions of `aumid`, each with whether it started: lets go of one
    /// that started or has failed [`RESUME_TRIES`] plays. A session it no longer keeps, since a
    /// newer pause took its place, changes nothing.
    fn played(&self, aumid: &str, sent: impl IntoIterator<Item = (S, bool)>) {
        let mut all = self.lock();
        let Some(at) = all.iter().position(|(id, _)| id == aumid) else {
            return;
        };
        let kept = &mut all[at].1;
        for (session, started) in sent {
            let Some(i) = kept.iter().position(|k| k.session == session) else {
                continue;
            };
            let fails = kept[i].fails + u8::from(!started);
            if started || fails >= RESUME_TRIES {
                kept.remove(i);
            } else {
                kept[i].fails = fails;
            }
        }
        if kept.is_empty() {
            all.remove(at);
        }
    }
}

/// An app's sessions as one player per AUMID, for the shared rules in `media`.
pub struct Apps<'a, L: Sessions> {
    pub list: &'a L,
    pub ours: &'a Ours<L::Session>,
}

/// The sessions a call goes to, and what it does to the ones AudioMosh keeps.
enum Pick<S> {
    /// Sessions that play, which the call pauses: kept once paused.
    Pauses(Vec<S>),
    /// Kept sessions, which the call starts: let go once started, or out of tries.
    Starts(Vec<S>),
    /// What is kept stays as it was.
    Other(Vec<S>),
}

impl<S> Pick<S> {
    fn sessions(&self) -> &[S] {
        match self {
            Pick::Pauses(s) | Pick::Starts(s) | Pick::Other(s) => s,
        }
    }
}

impl<L: Sessions> Apps<'_, L> {
    /// A listing that fails reads as no session.
    fn sessions(&self, aumid: &str) -> Vec<L::Session> {
        self.list.of(aumid).unwrap_or_default()
    }

    /// The sessions of `aumid` that `call` goes to: those [`acts_on`] picks, but a play, and a
    /// toggle or a skip while none plays, go to the kept sessions still paused while there are
    /// any, and a skip to the first of them.
    fn pick(&self, aumid: &str, call: Call) -> Pick<L::Session> {
        let sessions = self.sessions(aumid);
        let states: Vec<_> = sessions.iter().map(MediaSession::status).collect();
        let listed = || {
            (acts_on(call, &states).into_iter())
                .map(|i| sessions[i].clone())
                .collect()
        };
        let plays = states.contains(&Some(Status::Playing));
        match call {
            Call::Pause => Pick::Pauses(listed()),
            Call::PlayPause if plays => Pick::Pauses(listed()),
            Call::Next | Call::Previous if plays => Pick::Other(listed()),
            Call::Play | Call::PlayPause | Call::Next | Call::Previous => {
                let mut ours = self.ours.paused(aumid);
                if ours.is_empty() {
                    Pick::Other(listed())
                } else if call == Call::Play || call == Call::PlayPause {
                    Pick::Starts(ours)
                } else {
                    ours.truncate(1);
                    Pick::Other(ours)
                }
            }
        }
    }
}

impl<L: Sessions> media::Players for Apps<'_, L> {
    fn owner(&self, name: &str) -> media::Owner {
        match self.list.of(name) {
            Err(_) => media::Owner::NoAnswer,
            Ok(sessions) if sessions.is_empty() => media::Owner::Gone,
            Ok(_) => media::Owner::Is(name.to_owned()),
        }
    }

    fn status(&self, name: &str) -> Option<Status> {
        let states: Vec<_> = self
            .sessions(name)
            .iter()
            .map(MediaSession::status)
            .collect();
        status_of(&states)
    }

    fn can(&self, name: &str, property: &str) -> bool {
        let Some(call) = Call::of_property(property) else {
            return false;
        };
        (self.pick(name, call).sessions().iter()).any(|s| s.allows(call))
    }

    fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
        let call = Call::of_method(method)
            .ok_or_else(|| ControlError::Backend(format!("no call {method}")))?;
        let pick = self.pick(name, call);
        if pick.sessions().is_empty() {
            return Err(ControlError::Backend(format!("no session to {call:?}")));
        }
        // Each one is asked, so one that fails does not leave the rest as they were.
        let results: Vec<_> = pick.sessions().iter().map(|s| s.send(call)).collect();
        let failed = results.iter().any(Result::is_err);
        match pick {
            Pick::Pauses(paused) if !failed => self.ours.set(name, paused),
            Pick::Pauses(paused) if call == Call::Pause => {
                // A pause that timed out may still have landed. If every session reads paused now,
                // the pause worked and the shared rules record it.
                if paused.iter().all(|s| s.status() == Some(Status::Paused)) {
                    self.ours.set(name, paused);
                    return Ok(());
                }
                // Else the app plays on, the pause fails, and nothing would record the sessions
                // that did pause: play them again rather than leave them paused for good.
                for (s, _) in paused.iter().zip(&results).filter(|(_, r)| r.is_ok()) {
                    let _ = s.send(Call::Play);
                }
            }
            Pick::Starts(kept) => {
                // One that did not start stays kept for a later play, while it has tries left.
                let started = results.iter().map(Result::is_ok);
                self.ours.played(name, kept.into_iter().zip(started));
            }
            Pick::Pauses(_) | Pick::Other(_) => {}
        }
        results.into_iter().try_for_each(|r| r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::AppMatch;

    fn exe(b: &str) -> Ident {
        Ident {
            binary: Some(b.into()),
            ..Ident::default()
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn names(players: Vec<PlayerRef>) -> Vec<String> {
        players
            .into_iter()
            .map(|p| {
                assert_eq!(p.owner, p.name, "the AUMID stands for its owner");
                p.name
            })
            .collect()
    }

    const STORE: &str = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";

    #[test]
    fn an_app_share_takes_its_own_sessions_once() {
        let sessions = ids(&["Spotify.exe", "MSEdge", "Spotify.exe", STORE]);
        let own = exe("audiomosh-app");
        let spotify = Target::Apps(vec![AppMatch::Binary("Spotify".into())]);
        assert_eq!(
            names(players(&spotify, &sessions, &[exe("Spotify")], &own)),
            ["Spotify.exe"],
            "the Store build's id names no binary, only its own processes report it"
        );
        let store = Ident {
            binary: Some("Spotify".into()),
            packaged: Some(STORE.into()),
            families: Vec::new(),
        };
        assert_eq!(
            names(players(&spotify, &sessions, &[store], &own)),
            ["Spotify.exe", STORE]
        );
        let edge = Target::Apps(vec![AppMatch::Binary("msedge".into())]);
        assert_eq!(
            names(players(&edge, &sessions, &[exe("msedge")], &own)),
            ["MSEdge"]
        );
    }

    #[test]
    fn a_share_of_everything_takes_all_but_the_excluded_and_audiomosh() {
        let sessions = ids(&[
            "Spotify.exe",
            "com.squirrel.Discord.Discord",
            "audiomosh-app",
            "MSEdge",
        ]);
        let everything = Target::Everything {
            except: crate::capture::default_exclusions(),
        };
        let own = exe("audiomosh-app");
        assert_eq!(
            names(players(&everything, &sessions, &[], &own)),
            ["Spotify.exe", "MSEdge"]
        );
        // AudioMosh is never its own share's player, even when a share names it.
        let named = Target::Apps(vec![AppMatch::Binary("audiomosh-app".into())]);
        assert!(players(&named, &sessions, std::slice::from_ref(&own), &own).is_empty());
    }

    #[test]
    fn an_apps_sessions_read_as_one_player() {
        use Status::{Paused, Playing, Stopped};
        assert_eq!(status_of(&[Some(Paused), Some(Playing)]), Some(Playing));
        assert_eq!(status_of(&[None, Some(Playing)]), Some(Playing));
        assert_eq!(status_of(&[Some(Paused), None]), None, "one did not say");
        assert_eq!(status_of(&[Some(Stopped), Some(Paused)]), Some(Paused));
        assert_eq!(status_of(&[Some(Stopped)]), Some(Stopped));
        assert_eq!(status_of(&[]), None, "no session, no answer");
    }

    #[test]
    fn a_call_acts_on_the_sessions_it_fits() {
        use Status::{Paused, Playing, Stopped};
        let states = [
            Some(Paused),
            Some(Playing),
            None,
            Some(Playing),
            Some(Stopped),
        ];
        assert_eq!(acts_on(Call::Pause, &states), [1, 3]);
        assert_eq!(acts_on(Call::Play, &states), [0]);
        assert_eq!(
            acts_on(Call::Play, &[Some(Playing), Some(Paused), Some(Paused)]),
            [1],
            "one paused tab, not every tab the user paused too"
        );
        assert_eq!(acts_on(Call::Next, &states), [1], "the one that plays");
        assert_eq!(acts_on(Call::PlayPause, &states), [1]);
        assert_eq!(Call::of_method("PlayPause"), Some(Call::PlayPause));
        assert_eq!(acts_on(Call::Previous, &[None, Some(Paused)]), [1]);
        assert_eq!(acts_on(Call::Next, &[Some(Stopped), None]), [0]);
        assert!(acts_on(Call::Next, &[]).is_empty());
        assert!(acts_on(Call::Pause, &[Some(Paused)]).is_empty());
    }

    /// [`Apps`], the glue Windows runs, over fake browser tabs under one AUMID.
    mod windows_glue {
        use super::super::*;
        use crate::control::media;
        use crate::control::{ControlError, PauseResult, PlayResult, ResumeResult};
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        /// Each tab's AUMID, how it plays, and whether it answers.
        type Rows = Rc<RefCell<Vec<(String, Option<Status>, bool)>>>;

        /// Media sessions. Each allows every call. A call to one that answers lands, and a call to
        /// one that does not fails and does not land. The listing fails while the flag is set.
        struct Tabs(Rows, Cell<bool>);

        /// One of the tabs, by index.
        #[derive(Clone)]
        struct Tab(Rows, usize);

        impl PartialEq for Tab {
            fn eq(&self, other: &Tab) -> bool {
                Rc::ptr_eq(&self.0, &other.0) && self.1 == other.1
            }
        }

        const EDGE: &str = "MSEdge";

        impl Tabs {
            /// Edge, with a tab in each of `states`.
            fn edge(states: &[Status]) -> Tabs {
                let rows = states.iter().map(|s| (EDGE.into(), Some(*s), true));
                Tabs(Rc::new(RefCell::new(rows.collect())), Cell::new(false))
            }
            /// SMTC's listing fails, as a failed `GetSessions` or `Size` does.
            fn listing_fails(&self, fails: bool) {
                self.1.set(fails);
            }
            fn state(&self, i: usize) -> Option<Status> {
                self.0.borrow()[i].1
            }
            /// The user plays, pauses or stops tab `i` by hand.
            fn set(&self, i: usize, status: Status) {
                self.0.borrow_mut()[i].1 = Some(status);
            }
            fn answers(&self, i: usize, answers: bool) {
                self.0.borrow_mut()[i].2 = answers;
            }
            /// Tab `i` closes: SMTC lists it no more, and it answers nothing.
            fn close(&self, i: usize) {
                self.0.borrow_mut()[i] = (String::new(), Some(Status::Stopped), false);
            }
            /// Edge restarts with tab `i` paused: SMTC lists it no more, it still reads as it did
            /// and answers nothing, and Edge opens a new paused session in its place, at the end.
            fn restart(&self, i: usize) {
                let mut rows = self.0.borrow_mut();
                rows[i].0 = String::new();
                rows[i].2 = false;
                rows.push((EDGE.into(), Some(Status::Paused), true));
            }
        }

        impl Sessions for Tabs {
            type Session = Tab;
            fn of(&self, aumid: &str) -> Result<Vec<Tab>, ControlError> {
                if self.1.get() {
                    return Err(ControlError::Timeout);
                }
                let rows = self.0.borrow();
                Ok((0..rows.len())
                    .filter(|&i| rows[i].0 == aumid)
                    .map(|i| Tab(self.0.clone(), i))
                    .collect())
            }
        }

        impl MediaSession for Tab {
            fn status(&self) -> Option<Status> {
                self.0.borrow()[self.1].1
            }
            fn allows(&self, _: Call) -> bool {
                true
            }
            fn send(&self, call: Call) -> Result<(), ControlError> {
                let mut rows = self.0.borrow_mut();
                let (_, status, answers) = &mut rows[self.1];
                if !*answers {
                    return Err(ControlError::Timeout);
                }
                *status = Some(match call {
                    Call::Pause => Status::Paused,
                    // TryTogglePlayPauseAsync.
                    Call::PlayPause if *status == Some(Status::Playing) => Status::Paused,
                    _ => Status::Playing,
                });
                Ok(())
            }
        }

        fn edge() -> [PlayerRef; 1] {
            [PlayerRef {
                name: EDGE.into(),
                owner: EDGE.into(),
            }]
        }

        /// The user paused tab 0 earlier and listens to tab 1. Someone else takes the stage, the
        /// hand-off pauses tab 1, and the share comes back: tab 1 should play again, tab 0 stay.
        #[test]
        fn resume_plays_the_tab_the_hand_off_paused() {
            let tabs = Tabs::edge(&[Status::Paused, Status::Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let PauseResult::Paused(paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            assert_eq!(
                tabs.state(1),
                Some(Status::Paused),
                "the hand-off paused tab 1"
            );
            assert_eq!(media::resume(&s, &paused), ResumeResult::Resumed);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Status::Paused), Some(Status::Playing)),
                "tab 0 is the user's pause, tab 1 the hand-off's"
            );
        }

        /// The room hears tab 1; the user paused tab 0 earlier. The room presses Play/Pause to
        /// pause, then again to play: the tab it paused should play again.
        #[test]
        fn the_rooms_second_play_pause_plays_the_tab_its_first_paused() {
            use crate::control::{MediaAction, PressResult};
            let tabs = Tabs::edge(&[Status::Paused, Status::Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let key = MediaAction::PlayPause;
            assert_eq!(media::press(&s, &edge(), key).unwrap(), PressResult::Done);
            assert_eq!(tabs.state(1), Some(Status::Paused), "the room paused tab 1");
            assert_eq!(media::press(&s, &edge(), key).unwrap(), PressResult::Done);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Status::Paused), Some(Status::Playing)),
                "the room's Play started the tab the user paused"
            );
        }

        /// Two tabs play. The hand-off pauses both, and its resume should play both again.
        #[test]
        fn resume_plays_every_tab_the_hand_off_paused() {
            let tabs = Tabs::edge(&[Status::Playing, Status::Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let PauseResult::Paused(paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            assert_eq!(media::resume(&s, &paused), ResumeResult::Resumed);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Status::Playing), Some(Status::Playing)),
                "a tab the hand-off paused stays paused, and nothing holds it any more"
            );
        }

        /// The user paused both tabs, and AudioMosh paused none. The share is picked for the
        /// stage, and its play starts one tab: the first.
        #[test]
        fn with_nothing_kept_a_play_starts_the_first_paused_tab() {
            let tabs = Tabs::edge(&[Status::Paused, Status::Paused]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            assert_eq!(media::play(&s, &edge()), PlayResult::Played);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Status::Playing), Some(Status::Paused))
            );
        }

        /// The user paused tab 0, and the hand-off paused tabs 1, 2 and 3. Then the user played tab
        /// 2 to its end and closed tab 3. The room's Play/Pause starts tab 1 alone.
        #[test]
        fn a_kept_tab_that_ended_or_closed_gets_no_play() {
            use crate::control::{MediaAction, PressResult};
            use Status::{Paused, Playing, Stopped};
            let tabs = Tabs::edge(&[Paused, Playing, Playing, Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            assert!(matches!(media::pause(&s, &edge()), PauseResult::Paused(_)));
            tabs.set(2, Stopped);
            tabs.close(3);
            let key = MediaAction::PlayPause;
            assert_eq!(
                media::press(&s, &edge(), key).unwrap(),
                PressResult::Done,
                "the closed tab does not answer, so a press that went to it would fail"
            );
            assert_eq!(
                (tabs.state(0), tabs.state(1), tabs.state(2)),
                (Some(Paused), Some(Playing), Some(Stopped)),
                "only the tab the hand-off paused and nothing changed since plays"
            );
        }

        /// The hand-off paused tab 1; the user paused tab 0. Tab 1 does not answer the resume, so
        /// the hand-off tries again, and the retry plays tab 1, not tab 0.
        #[test]
        fn a_play_that_failed_keeps_its_tab_for_the_retry() {
            use Status::{Paused, Playing};
            let tabs = Tabs::edge(&[Paused, Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let PauseResult::Paused(paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            tabs.answers(1, false);
            let ResumeResult::Failed(again) = media::resume(&s, &paused) else {
                panic!("tab 1 did not answer, so the resume did not fail");
            };
            assert_eq!((tabs.state(0), tabs.state(1)), (Some(Paused), Some(Paused)));
            tabs.answers(1, true);
            assert_eq!(media::resume(&s, &again), ResumeResult::Resumed);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Paused), Some(Playing)),
                "the retry played the tab the user paused"
            );
        }

        /// The room paused Edge's tab with Play/Pause, and Edge restarted: the old session still
        /// reads paused and answers nothing, and Edge opened a new paused one. The room's
        /// Play/Pause goes to the old session as many times as a resume is tried, then to the new.
        #[test]
        fn a_kept_tab_that_stopped_answering_gets_its_tries_then_the_new_one_plays() {
            use crate::control::{MediaAction, PressResult};
            use Status::{Paused, Playing};
            let tabs = Tabs::edge(&[Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let press = || media::press(&s, &edge(), MediaAction::PlayPause);
            assert_eq!(press().unwrap(), PressResult::Done);
            tabs.restart(0);
            for _ in 0..RESUME_TRIES {
                assert!(
                    matches!(press(), Err(ControlError::Timeout)),
                    "the press went to the old session, which does not answer"
                );
                assert_eq!(tabs.state(1), Some(Paused), "the new session got no press");
            }
            assert_eq!(press().unwrap(), PressResult::Done);
            assert_eq!(
                tabs.state(1),
                Some(Playing),
                "out of tries, the new one plays"
            );
        }

        /// A resume that finishes after a newer pause, as one that timed out can: the hand-off
        /// paused tab 0, its resume sent a play, and the room paused tab 1 before the play
        /// answered. Whether that play failed or started, tab 1 stays kept for the next play.
        #[test]
        fn a_late_resume_leaves_a_newer_pause_alone() {
            let tabs = Tabs::edge(&[Status::Paused, Status::Paused]);
            let ours: Ours<Tab> = Ours::new();
            let tab = |i| Tab(tabs.0.clone(), i);
            let kept = || ours.paused(EDGE).iter().map(|t| t.1).collect::<Vec<_>>();
            ours.set(EDGE, vec![tab(0)]);
            ours.set(EDGE, vec![tab(1)]);
            ours.played(EDGE, [(tab(0), false)]);
            assert_eq!(kept(), [1], "a late play that failed");
            ours.played(EDGE, [(tab(0), true)]);
            assert_eq!(kept(), [1], "a late play that started");
        }

        /// The hand-off paused the tab. Then SMTC's listing fails: the check keeps the pause and
        /// the resume tries again, and once SMTC answers, the retry plays the tab.
        #[test]
        fn a_listing_that_failed_keeps_the_pause() {
            let tabs = Tabs::edge(&[Status::Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let PauseResult::Paused(mut paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            tabs.listing_fails(true);
            assert!(
                media::check(&s, &mut paused),
                "the check let go of the pause"
            );
            let ResumeResult::Failed(again) = media::resume(&s, &paused) else {
                panic!("the resume let go instead of trying again");
            };
            assert_eq!(tabs.state(0), Some(Status::Paused));
            tabs.listing_fails(false);
            assert_eq!(media::resume(&s, &again), ResumeResult::Resumed);
            assert_eq!(tabs.state(0), Some(Status::Playing));
        }

        /// The room hears tab 1; the user paused tab 0. The room pauses with Play/Pause, then
        /// presses Next: the skip goes to tab 1, the tab the room heard.
        #[test]
        fn next_while_none_plays_goes_to_the_tab_the_room_paused() {
            use crate::control::{MediaAction, PressResult};
            use Status::{Paused, Playing};
            let tabs = Tabs::edge(&[Paused, Playing]);
            let ours = Ours::new();
            let s = Apps {
                list: &tabs,
                ours: &ours,
            };
            let press = |key| media::press(&s, &edge(), key).unwrap();
            assert_eq!(press(MediaAction::PlayPause), PressResult::Done);
            assert_eq!(press(MediaAction::Next), PressResult::Done);
            assert_eq!(
                (tabs.state(0), tabs.state(1)),
                (Some(Paused), Some(Playing)),
                "Next went to the tab the user paused"
            );
        }
    }

    #[test]
    fn calls_go_by_their_mpris_names() {
        for (method, property, call) in [
            ("Pause", "CanPause", Call::Pause),
            ("Play", "CanPlay", Call::Play),
            ("Next", "CanGoNext", Call::Next),
            ("Previous", "CanGoPrevious", Call::Previous),
        ] {
            assert_eq!(Call::of_method(method), Some(call));
            assert_eq!(Call::of_property(property), Some(call));
        }
        assert_eq!(Call::of_method("Stop"), None);
        assert_eq!(Call::of_property("CanSeek"), None);
    }
}
