//! The pure half of Windows control: which media sessions are a share's players, and which of an
//! app's sessions a call acts on. Windows builds it, and so do tests on every OS.
//!
//! A media session of the System Media Transport Controls (SMTC) names its app only by an AUMID
//! and carries no pid, so [`aumid::wanted`] matches it to the share, as what's playing does. An
//! app can hold several sessions under one AUMID, such as Edge with a tab each, and the hand-off
//! takes them as one player named by the AUMID.

use super::media::Status;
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

/// The sessions, by index, that `call` acts on: a pause each that plays; a play the first that is
/// paused, never more, since SMTC names no session and a resume could not tell the ones AudioMosh
/// paused from those the user did; a toggle or a skip the first that plays, else the first that is
/// paused, else the first.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::AppMatch;

    fn exe(b: &str) -> Ident {
        Ident {
            binary: Some(b.into()),
            packaged: None,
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

    /// `impl Players for Smtc` in `control/windows.rs`, line for line, over fake sessions: one
    /// AUMID's sessions are one player, `status` is `status_of`, `can` and `call` act on the
    /// sessions `acts_on` picks. Every session allows every call and every call lands.
    mod windows_glue {
        use super::super::*;
        use crate::control::media::{self, Players};
        use crate::control::{ControlError, PauseResult, ResumeResult};
        use std::cell::RefCell;

        struct Sessions(RefCell<Vec<(String, Option<Status>)>>);

        impl Sessions {
            fn of(&self, name: &str) -> Vec<(usize, Option<Status>)> {
                (self.0.borrow().iter().enumerate())
                    .filter(|(_, (id, _))| id == name)
                    .map(|(i, (_, s))| (i, *s))
                    .collect()
            }
            fn state(&self, i: usize) -> Option<Status> {
                self.0.borrow()[i].1
            }
        }

        impl Players for Sessions {
            fn owner(&self, name: &str) -> Option<String> {
                (!self.of(name).is_empty()).then(|| name.to_owned())
            }
            fn status(&self, name: &str) -> Option<Status> {
                let states: Vec<_> = self.of(name).into_iter().map(|(_, s)| s).collect();
                status_of(&states)
            }
            fn can(&self, name: &str, property: &str) -> bool {
                let Some(call) = Call::of_property(property) else {
                    return false;
                };
                let states: Vec<_> = self.of(name).into_iter().map(|(_, s)| s).collect();
                !acts_on(call, &states).is_empty()
            }
            fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
                let call = Call::of_method(method).unwrap();
                let sessions = self.of(name);
                let states: Vec<_> = sessions.iter().map(|(_, s)| *s).collect();
                for i in acts_on(call, &states) {
                    let next = match call {
                        Call::Pause => Status::Paused,
                        // TryTogglePlayPauseAsync.
                        Call::PlayPause if states[i] == Some(Status::Playing) => Status::Paused,
                        _ => Status::Playing,
                    };
                    self.0.borrow_mut()[sessions[i].0].1 = Some(next);
                }
                Ok(())
            }
        }

        const EDGE: &str = "MSEdge";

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
            let s = Sessions(RefCell::new(vec![
                (EDGE.into(), Some(Status::Paused)),
                (EDGE.into(), Some(Status::Playing)),
            ]));
            let PauseResult::Paused(paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            assert_eq!(s.state(1), Some(Status::Paused), "the hand-off paused tab 1");
            assert_eq!(media::resume(&s, &paused), ResumeResult::Resumed);
            assert_eq!(
                (s.state(0), s.state(1)),
                (Some(Status::Paused), Some(Status::Playing)),
                "tab 0 is the user's pause, tab 1 the hand-off's"
            );
        }

        /// The room hears tab 1; the user paused tab 0 earlier. The room presses Play/Pause to
        /// pause, then again to play: the tab it paused should play again.
        #[test]
        fn the_rooms_second_play_pause_plays_the_tab_its_first_paused() {
            use crate::control::{MediaAction, PressResult};
            let s = Sessions(RefCell::new(vec![
                (EDGE.into(), Some(Status::Paused)),
                (EDGE.into(), Some(Status::Playing)),
            ]));
            let key = MediaAction::PlayPause;
            assert_eq!(media::press(&s, &edge(), key).unwrap(), PressResult::Done);
            assert_eq!(s.state(1), Some(Status::Paused), "the room paused tab 1");
            assert_eq!(media::press(&s, &edge(), key).unwrap(), PressResult::Done);
            assert_eq!(
                (s.state(0), s.state(1)),
                (Some(Status::Paused), Some(Status::Playing)),
                "the room's Play started the tab the user paused"
            );
        }

        /// Two tabs play. The hand-off pauses both, and its resume should play both again.
        #[test]
        fn resume_plays_every_tab_the_hand_off_paused() {
            let s = Sessions(RefCell::new(vec![
                (EDGE.into(), Some(Status::Playing)),
                (EDGE.into(), Some(Status::Playing)),
            ]));
            let PauseResult::Paused(paused) = media::pause(&s, &edge()) else {
                panic!("not paused");
            };
            assert_eq!(media::resume(&s, &paused), ResumeResult::Resumed);
            assert_eq!(
                (s.state(0), s.state(1)),
                (Some(Status::Playing), Some(Status::Playing)),
                "a tab the hand-off paused stays paused, and nothing holds it any more"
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
