//! The rules for pausing, resuming and playing a share's media players, the same on every OS.
//!
//! A player is whatever the OS lets AudioMosh press pause and play on: an MPRIS service on Linux,
//! a media session (SMTC) on Windows, Spotify or Music through AppleScript on macOS. Each platform
//! implements the small [`Players`] trait, and these rules run on it, so tests use a fake.

use super::{ControlError, PauseResult, Paused, PlayResult, PlayerRef, ResumeResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

/// What the rules need from the OS's media players. Properties and methods go by their MPRIS
/// names (`CanPause`, `Pause`, `CanPlay`, `Play`), which each platform maps to its own.
pub trait Players {
    /// Who holds the player called `name` now, so a player that quit and came back is not taken
    /// for the one AudioMosh paused: on Linux the unique name of its bus connection. `None` when
    /// no player has the name or the OS did not answer.
    fn owner(&self, name: &str) -> Option<String>;
    /// `None` when the player did not answer or sent something else.
    fn status(&self, name: &str) -> Option<Status>;
    /// A boolean player property such as `CanPause`. False when the player did not answer.
    fn can(&self, name: &str, property: &str) -> bool;
    /// Calls a player method such as `Pause`.
    fn call(&self, name: &str, method: &str) -> Result<(), ControlError>;
}

fn still_owned(bus: &impl Players, name: &str, owner: &str) -> bool {
    bus.owner(name).as_deref() == Some(owner)
}

/// Pauses each of `players` that plays. A player that plays but cannot be paused, or did not say
/// whether it plays, makes the result `Unable` unless another one paused, so a mute can follow.
pub fn pause(bus: &impl Players, players: &[PlayerRef]) -> PauseResult {
    let mut paused = Vec::new();
    let mut unable = players.is_empty();
    for p in players {
        if !still_owned(bus, &p.name, &p.owner) {
            continue;
        }
        match bus.status(&p.name) {
            Some(Status::Playing) => {
                // A call that timed out may still have paused it: then it is ours to resume.
                let asked = bus.can(&p.name, "CanPause")
                    && (bus.call(&p.name, "Pause").is_ok()
                        || bus.status(&p.name) == Some(Status::Paused));
                if asked {
                    paused.push(PlayerRef {
                        name: p.name.clone(),
                        owner: p.owner.clone(),
                    });
                } else {
                    unable = true;
                }
            }
            Some(Status::Paused | Status::Stopped) => {}
            None => unable = true,
        }
    }
    if !paused.is_empty() {
        PauseResult::Paused(Paused { players: paused })
    } else if unable {
        PauseResult::Unable
    } else {
        PauseResult::NotPlaying
    }
}

/// Plays each of `players` that is paused, whoever paused it, unless one of them plays already:
/// the share is heard then. A stopped player may have nothing to play and is left alone, as is one
/// that did not say how it plays.
pub fn play(bus: &impl Players, players: &[PlayerRef]) -> PlayResult {
    let mut paused = Vec::new();
    for p in players {
        if !still_owned(bus, &p.name, &p.owner) {
            continue;
        }
        match bus.status(&p.name) {
            Some(Status::Playing) => return PlayResult::Nothing,
            Some(Status::Paused) => paused.push(p),
            Some(Status::Stopped) | None => {}
        }
    }
    let mut result = PlayResult::Nothing;
    for p in paused {
        // A call that timed out may still have started it.
        let played = bus.can(&p.name, "CanPlay")
            && (bus.call(&p.name, "Play").is_ok() || bus.status(&p.name) == Some(Status::Playing));
        if played {
            result = PlayResult::Played;
        } else if result == PlayResult::Nothing {
            result = PlayResult::Unable;
        }
    }
    result
}

/// Plays each player of `paused` that is still the same connection and still paused. A player
/// the user resumed, stopped or quit is let go. One that is still paused and did not answer, or
/// would not play, comes back in `Failed`, to try again.
pub fn resume(bus: &impl Players, paused: &Paused) -> ResumeResult {
    let mut resumed = false;
    let mut failed = Vec::new();
    for r in &paused.players {
        if !still_owned(bus, &r.name, &r.owner) {
            continue;
        }
        match bus.status(&r.name) {
            Some(Status::Paused) => {
                // A call that timed out may still have started it.
                let played = bus.can(&r.name, "CanPlay")
                    && (bus.call(&r.name, "Play").is_ok()
                        || bus.status(&r.name) == Some(Status::Playing));
                if played {
                    resumed = true;
                } else {
                    failed.push(r.clone());
                }
            }
            Some(Status::Playing | Status::Stopped) => {}
            None => failed.push(r.clone()),
        }
    }
    if !failed.is_empty() {
        ResumeResult::Failed(Paused { players: failed })
    } else if resumed {
        ResumeResult::Resumed
    } else {
        ResumeResult::Nothing
    }
}

/// Forgets each player of `paused` that the user resumed or stopped, or that quit. A player that
/// did not answer stays. Returns false when none is left.
pub fn check(bus: &impl Players, paused: &mut Paused) -> bool {
    paused.players.retain(|r| {
        still_owned(bus, &r.name, &r.owner)
            && !matches!(bus.status(&r.name), Some(Status::Playing | Status::Stopped))
    });
    !paused.players.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// A player's owner, status, CanPause and CanPlay.
    type FakePlayer = (String, Option<Status>, bool, bool);

    /// Players by name. Records every call.
    #[derive(Default)]
    struct Fake {
        players: RefCell<HashMap<String, FakePlayer>>,
        calls: RefCell<Vec<String>>,
        /// Calls such as "Play a" that fail, and whether each still lands, as a call that
        /// timed out after the player acted does.
        failing: RefCell<HashMap<String, bool>>,
    }

    impl Fake {
        fn with(players: &[(&str, Option<Status>, bool)]) -> Fake {
            let f = Fake::default();
            for &(name, status, can) in players {
                f.players
                    .borrow_mut()
                    .insert(name.into(), (format!(":{name}"), status, can, can));
            }
            f
        }
        fn set(&self, name: &str, status: Status) {
            self.players.borrow_mut().get_mut(name).unwrap().1 = Some(status);
        }
        fn fail(&self, call: &str, lands: bool) {
            self.failing.borrow_mut().insert(call.into(), lands);
        }
        fn info(&self, name: &str) -> PlayerRef {
            PlayerRef {
                name: name.into(),
                owner: format!(":{name}"),
            }
        }
    }

    impl Players for Fake {
        fn owner(&self, name: &str) -> Option<String> {
            self.players.borrow().get(name).map(|p| p.0.clone())
        }
        fn status(&self, name: &str) -> Option<Status> {
            self.players.borrow().get(name)?.1
        }
        fn can(&self, name: &str, property: &str) -> bool {
            let players = self.players.borrow();
            let Some(p) = players.get(name) else {
                return false;
            };
            if property == "CanPause" { p.2 } else { p.3 }
        }
        fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
            let call = format!("{method} {name}");
            self.calls.borrow_mut().push(call.clone());
            let failing = self.failing.borrow().get(&call).copied();
            if failing != Some(false) {
                let next = if method == "Pause" {
                    Status::Paused
                } else {
                    Status::Playing
                };
                self.set(name, next);
            }
            match failing {
                Some(_) => Err(ControlError::Backend("no answer".into())),
                None => Ok(()),
            }
        }
    }

    fn refs(bus: &Fake, names: &[&str]) -> Vec<PlayerRef> {
        names.iter().map(|n| bus.info(n)).collect()
    }

    #[test]
    fn pauses_only_what_plays_and_resumes_only_what_it_paused() {
        let bus = Fake::with(&[
            ("a", Some(Status::Playing), true),
            ("b", Some(Status::Paused), true),
        ]);
        let infos = refs(&bus, &["a", "b"]);
        let PauseResult::Paused(paused) = pause(&bus, &infos) else {
            panic!("nothing paused");
        };
        assert_eq!(paused.players.len(), 1);
        assert_eq!(paused.players[0].name, "a");
        assert_eq!(resume(&bus, &paused), ResumeResult::Resumed);
        assert_eq!(*bus.calls.borrow(), ["Pause a", "Play a"]);
        assert_eq!(
            bus.status("b"),
            Some(Status::Paused),
            "b was paused by hand"
        );
    }

    #[test]
    fn nothing_playing_is_not_a_failure() {
        let bus = Fake::with(&[("a", Some(Status::Stopped), true)]);
        let infos = refs(&bus, &["a"]);
        assert_eq!(pause(&bus, &infos[0..1]), PauseResult::NotPlaying);
    }

    #[test]
    fn no_player_or_one_that_cannot_pause_is_unable() {
        let bus = Fake::with(&[("a", Some(Status::Playing), false), ("b", None, true)]);
        assert_eq!(pause(&bus, &[]), PauseResult::Unable);
        let infos = refs(&bus, &["a", "b"]);
        assert_eq!(pause(&bus, &infos[0..1]), PauseResult::Unable);
        assert_eq!(pause(&bus, &infos[1..2]), PauseResult::Unable);
        assert!(bus.calls.borrow().is_empty());
    }

    #[test]
    fn a_player_resumed_or_restarted_by_the_user_is_forgotten() {
        let bus = Fake::with(&[
            ("a", Some(Status::Playing), true),
            ("b", Some(Status::Playing), true),
            ("c", Some(Status::Playing), true),
        ]);
        let infos = refs(&bus, &["a", "b", "c"]);
        let PauseResult::Paused(mut paused) = pause(&bus, &infos) else {
            panic!("nothing paused");
        };
        assert!(check(&bus, &mut paused));
        bus.set("a", Status::Playing);
        // c quit and came back as a new connection.
        bus.players.borrow_mut().get_mut("c").unwrap().0 = ":new".into();
        assert!(check(&bus, &mut paused));
        assert_eq!(paused.players.len(), 1);
        assert_eq!(resume(&bus, &paused), ResumeResult::Resumed);
        bus.set("b", Status::Stopped);
        assert!(!check(&bus, &mut paused));
    }

    #[test]
    fn resume_leaves_a_player_that_plays_again_alone() {
        let bus = Fake::with(&[("a", Some(Status::Playing), true)]);
        let infos = refs(&bus, &["a"]);
        let PauseResult::Paused(paused) = pause(&bus, &infos[0..1]) else {
            panic!("nothing paused");
        };
        bus.set("a", Status::Playing);
        assert_eq!(resume(&bus, &paused), ResumeResult::Nothing);
        assert_eq!(*bus.calls.borrow(), ["Pause a"]);
    }

    #[test]
    fn a_player_that_would_not_play_comes_back_to_try_again() {
        let bus = Fake::with(&[
            ("a", Some(Status::Playing), true),
            ("b", Some(Status::Playing), true),
        ]);
        let infos = refs(&bus, &["a", "b"]);
        let PauseResult::Paused(paused) = pause(&bus, &infos) else {
            panic!("nothing paused");
        };
        bus.fail("Play a", false);
        let ResumeResult::Failed(rest) = resume(&bus, &paused) else {
            panic!("a failure was not reported");
        };
        assert_eq!(rest.players.len(), 1);
        assert_eq!(rest.players[0].name, "a");
        assert_eq!(bus.status("b"), Some(Status::Playing));
        bus.failing.borrow_mut().clear();
        assert_eq!(resume(&bus, &rest), ResumeResult::Resumed);
        assert_eq!(bus.status("a"), Some(Status::Playing));
    }

    #[test]
    fn a_call_that_timed_out_after_it_landed_counts() {
        let bus = Fake::with(&[("a", Some(Status::Playing), true)]);
        let infos = refs(&bus, &["a"]);
        bus.fail("Pause a", true);
        let PauseResult::Paused(paused) = pause(&bus, &infos[0..1]) else {
            panic!("a pause that landed was not recorded");
        };
        bus.fail("Play a", true);
        assert_eq!(resume(&bus, &paused), ResumeResult::Resumed);
    }

    #[test]
    fn play_starts_paused_players_whoever_paused_them() {
        let bus = Fake::with(&[
            ("a", Some(Status::Paused), true),
            ("b", Some(Status::Stopped), true),
            ("c", None, true),
        ]);
        let infos = refs(&bus, &["a", "b", "c"]);
        assert_eq!(play(&bus, &infos), PlayResult::Played);
        assert_eq!(
            *bus.calls.borrow(),
            ["Play a"],
            "stopped and silent players stay"
        );
        assert_eq!(bus.status("b"), Some(Status::Stopped));
    }

    #[test]
    fn play_does_nothing_while_one_of_the_players_plays() {
        let bus = Fake::with(&[
            ("a", Some(Status::Paused), true),
            ("b", Some(Status::Playing), true),
        ]);
        let infos = refs(&bus, &["a", "b"]);
        assert_eq!(play(&bus, &infos), PlayResult::Nothing);
        assert_eq!(play(&bus, &[]), PlayResult::Nothing);
        assert!(bus.calls.borrow().is_empty());
        assert_eq!(bus.status("a"), Some(Status::Paused));
    }

    #[test]
    fn play_reports_a_player_that_would_not_play() {
        let bus = Fake::with(&[("a", Some(Status::Paused), false)]);
        let infos = refs(&bus, &["a"]);
        assert_eq!(play(&bus, &infos[0..1]), PlayResult::Unable);
        assert!(bus.calls.borrow().is_empty(), "CanPlay is false");

        let bus = Fake::with(&[("a", Some(Status::Paused), true)]);
        let infos = refs(&bus, &["a"]);
        bus.fail("Play a", false);
        assert_eq!(play(&bus, &infos[0..1]), PlayResult::Unable);
        bus.fail("Play a", true);
        assert_eq!(
            play(&bus, &infos[0..1]),
            PlayResult::Played,
            "timed out, but it landed"
        );
        // A player that quit and came back as a new connection is not the one matched.
        let bus = Fake::with(&[("a", Some(Status::Paused), true)]);
        let infos = refs(&bus, &["a"]);
        bus.players.borrow_mut().get_mut("a").unwrap().0 = ":new".into();
        assert_eq!(play(&bus, &infos[0..1]), PlayResult::Nothing);
    }

    #[test]
    fn a_pause_that_did_not_land_is_unable() {
        let bus = Fake::with(&[("a", Some(Status::Playing), true)]);
        let infos = refs(&bus, &["a"]);
        bus.fail("Pause a", false);
        assert_eq!(pause(&bus, &infos[0..1]), PauseResult::Unable);
        assert_eq!(bus.status("a"), Some(Status::Playing));
    }
}
