//! The rules for pausing, resuming and playing a share's media players, the same on every OS.
//!
//! A player is whatever the OS lets AudioMosh press pause and play on: an MPRIS service on Linux,
//! a media session (SMTC) on Windows, Spotify or Music through AppleScript on macOS. Each platform
//! implements the small [`Players`] trait, and these rules run on it, so tests use a fake.

use super::{
    Can, ControlError, MediaAction, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

/// Who holds a player's name now, as the OS answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// This connection (Linux), process (macOS) or app (Windows) holds it.
    Is(String),
    /// No player has the name: it quit.
    Gone,
    /// The OS did not answer. The player may still be there. macOS always answers.
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
    NoAnswer,
}

/// What the rules need from the OS's media players. Properties and methods go by their MPRIS
/// names (`CanPause`, `Pause`, `CanPlay`, `Play`), which each platform maps to its own.
pub trait Players {
    /// Who holds the player called `name` now, so a player that quit and came back is not taken
    /// for the one AudioMosh paused: on Linux the unique name of its bus connection.
    fn owner(&self, name: &str) -> Owner;
    /// `None` when the player did not answer or sent something else.
    fn status(&self, name: &str) -> Option<Status>;
    /// A boolean player property such as `CanPause`. False when the player did not answer.
    fn can(&self, name: &str, property: &str) -> bool;
    /// Calls a player method such as `Pause`.
    fn call(&self, name: &str, method: &str) -> Result<(), ControlError>;
}

/// Whether a player is still the one a share matched, as the OS answered.
#[derive(PartialEq, Eq)]
enum Same {
    Yes,
    /// It quit, or another owner took its name since.
    No,
    /// The OS did not say who holds the name.
    NoAnswer,
}

fn same(bus: &impl Players, p: &PlayerRef) -> Same {
    match bus.owner(&p.name) {
        Owner::Is(owner) if owner == p.owner => Same::Yes,
        Owner::Is(_) | Owner::Gone => Same::No,
        Owner::NoAnswer => Same::NoAnswer,
    }
}

/// Pauses each of `players` that plays. A player that plays but cannot be paused, or did not say
/// whether it plays or who it is, makes the result `Unable` unless another one paused, so a mute
/// can follow.
pub fn pause(bus: &impl Players, players: &[PlayerRef]) -> PauseResult {
    let mut paused = Vec::new();
    let mut unable = players.is_empty();
    for p in players {
        match same(bus, p) {
            Same::Yes => {}
            Same::No => continue,
            Same::NoAnswer => {
                unable = true;
                continue;
            }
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
/// that did not say how it plays or who it is.
pub fn play(bus: &impl Players, players: &[PlayerRef]) -> PlayResult {
    let mut paused = Vec::new();
    for p in players {
        if same(bus, p) != Same::Yes {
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
/// would not play, comes back in `Failed`, to try again, as does one the OS did not say is there.
pub fn resume(bus: &impl Players, paused: &Paused) -> ResumeResult {
    let mut resumed = false;
    let mut failed = Vec::new();
    for r in &paused.players {
        match same(bus, r) {
            Same::Yes => {}
            Same::No => continue,
            Same::NoAnswer => {
                failed.push(r.clone());
                continue;
            }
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
/// did not answer stays, as does one the OS did not say is there. Returns false when none is left.
pub fn check(bus: &impl Players, paused: &mut Paused) -> bool {
    paused.players.retain(|r| match same(bus, r) {
        Same::Yes => !matches!(bus.status(&r.name), Some(Status::Playing | Status::Stopped)),
        Same::No => false,
        Same::NoAnswer => true,
    });
    !paused.players.is_empty()
}

/// The player of `players` a media key goes to: the first by bus name that plays, else the first
/// that is paused, else the first that is stopped. A player that does not say is skipped, and so
/// is a name another connection took over since the share matched it. So a share whose app runs
/// two players, such as two browser tabs, presses the one the room hears.
pub fn pick<'p>(bus: &impl Players, players: &'p [PlayerRef]) -> Option<(&'p PlayerRef, Status)> {
    let mut players: Vec<&PlayerRef> = players.iter().collect();
    players.sort_by(|a, b| a.name.cmp(&b.name));
    let told: Vec<(&PlayerRef, Status)> = players
        .into_iter()
        .filter(|p| same(bus, p) == Same::Yes)
        .filter_map(|p| Some((p, bus.status(&p.name)?)))
        .collect();
    [Status::Playing, Status::Paused, Status::Stopped]
        .into_iter()
        .find_map(|want| told.iter().find(|(_, s)| *s == want).copied())
}

/// The property that says whether a player in `status` takes `action`. A player that cannot be
/// controlled at all says false to each.
fn able(action: MediaAction, status: Status) -> &'static str {
    match action {
        MediaAction::Next => "CanGoNext",
        MediaAction::Previous => "CanGoPrevious",
        MediaAction::PlayPause if status == Status::Playing => "CanPause",
        MediaAction::PlayPause => "CanPlay",
    }
}

/// What the player a key goes to can do. Nothing when no player of the share answers.
pub fn can(bus: &impl Players, players: &[PlayerRef]) -> Can {
    let Some((p, status)) = pick(bus, players) else {
        return Can::default();
    };
    let can = |a| bus.can(&p.name, able(a, status));
    Can {
        next: can(MediaAction::Next),
        previous: can(MediaAction::Previous),
        play_pause: can(MediaAction::PlayPause),
    }
}

/// Presses `action` on the player [`pick`] chooses among `players`, and on no other. A player that
/// says it cannot, or answers the call with an error, refused. A call that ran out of time is an
/// error: the player may still act on it.
pub fn press(
    bus: &impl Players,
    players: &[PlayerRef],
    action: MediaAction,
) -> Result<PressResult, ControlError> {
    let Some((p, status)) = pick(bus, players) else {
        return Ok(PressResult::NoPlayer);
    };
    if !bus.can(&p.name, able(action, status)) {
        return Ok(PressResult::Refused);
    }
    let method = match action {
        MediaAction::Next => "Next",
        MediaAction::Previous => "Previous",
        MediaAction::PlayPause => "PlayPause",
    };
    match bus.call(&p.name, method) {
        Ok(()) => Ok(PressResult::Done),
        Err(ControlError::Timeout) => Err(ControlError::Timeout),
        Err(_) => Ok(PressResult::Refused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// A player's owner, status, CanPause and CanPlay.
    type FakePlayer = (Owner, Option<Status>, bool, bool);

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
                f.players.borrow_mut().insert(
                    name.into(),
                    (Owner::Is(format!(":{name}")), status, can, can),
                );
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
        fn owner(&self, name: &str) -> Owner {
            let players = self.players.borrow();
            players.get(name).map_or(Owner::Gone, |p| p.0.clone())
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
        bus.players.borrow_mut().get_mut("c").unwrap().0 = Owner::Is(":new".into());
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
        bus.players.borrow_mut().get_mut("a").unwrap().0 = Owner::Is(":new".into());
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

    /// The bus does not answer the owner lookup once (a 1 s D-Bus timeout on Linux, a failed
    /// `GetSessions` on Windows): `Players::owner` says `Owner::NoAnswer`. The player is still
    /// there, still paused by the hand-off.
    #[test]
    fn an_owner_lookup_that_did_not_answer_keeps_the_pause() {
        struct NoOwnerAnswer;
        impl Players for NoOwnerAnswer {
            fn owner(&self, _: &str) -> Owner {
                Owner::NoAnswer
            }
            fn status(&self, _: &str) -> Option<Status> {
                Some(Status::Paused)
            }
            fn can(&self, _: &str, _: &str) -> bool {
                true
            }
            fn call(&self, _: &str, _: &str) -> Result<(), ControlError> {
                Ok(())
            }
        }
        let mut paused = Paused {
            players: vec![PlayerRef {
                name: "org.mpris.MediaPlayer2.spotify".into(),
                owner: ":1.42".into(),
            }],
        };
        assert!(
            check(&NoOwnerAnswer, &mut paused),
            "check dropped the paused player: the hand-off lets go and never resumes it"
        );
        assert!(
            matches!(resume(&NoOwnerAnswer, &paused), ResumeResult::Failed(_)),
            "resume reported Nothing: the hand-off lets go instead of trying again"
        );
    }

    /// The paused player quit: no player has its name now.
    #[test]
    fn a_player_that_quit_is_let_go() {
        let bus = Fake::with(&[("a", Some(Status::Playing), true)]);
        let infos = refs(&bus, &["a"]);
        let PauseResult::Paused(mut paused) = pause(&bus, &infos) else {
            panic!("nothing paused");
        };
        bus.players.borrow_mut().remove("a");
        assert_eq!(resume(&bus, &paused), ResumeResult::Nothing);
        assert!(!check(&bus, &mut paused));
    }

    /// The OS does not say who holds `a` while it plays. It may be another player now, so it gets
    /// no pause, and the pause falls back to a mute unless another player paused.
    #[test]
    fn a_player_the_os_did_not_answer_for_is_not_paused() {
        let bus = Fake::with(&[
            ("a", Some(Status::Playing), true),
            ("b", Some(Status::Playing), true),
        ]);
        let infos = refs(&bus, &["a", "b"]);
        bus.players.borrow_mut().get_mut("a").unwrap().0 = Owner::NoAnswer;
        assert_eq!(pause(&bus, &infos[0..1]), PauseResult::Unable);
        let PauseResult::Paused(paused) = pause(&bus, &infos) else {
            panic!("b was not paused");
        };
        assert_eq!(paused.players, [infos[1].clone()]);
        assert_eq!(*bus.calls.borrow(), ["Pause b"]);
    }

    /// Media keys against a fake whose players have any `Can*` properties.
    mod keys {
        use super::super::*;
        use std::cell::RefCell;
        use std::collections::{HashMap, HashSet};

        #[derive(Default)]
        struct Keys {
            status: HashMap<String, Status>,
            /// "name Property" pairs that are true.
            props: HashSet<String>,
            calls: RefCell<Vec<String>>,
            /// What every call returns.
            answer: Option<fn() -> ControlError>,
            /// Names whose owner changed since the share matched them.
            taken: Vec<String>,
        }

        impl Keys {
            fn player(mut self, name: &str, status: Status, props: &[&str]) -> Keys {
                self.status.insert(name.into(), status);
                self.props
                    .extend(props.iter().map(|p| format!("{name} {p}")));
                self
            }
        }

        impl Players for Keys {
            fn owner(&self, name: &str) -> Owner {
                let taken = self.taken.iter().any(|t| t == name);
                Owner::Is(if taken {
                    ":other".into()
                } else {
                    format!(":{name}")
                })
            }
            fn status(&self, name: &str) -> Option<Status> {
                self.status.get(name).copied()
            }
            fn can(&self, name: &str, property: &str) -> bool {
                self.props.contains(&format!("{name} {property}"))
            }
            fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
                self.calls.borrow_mut().push(format!("{method} {name}"));
                self.answer.map_or(Ok(()), |e| Err(e()))
            }
        }

        fn info(name: &str) -> PlayerRef {
            PlayerRef {
                name: name.into(),
                owner: format!(":{name}"),
            }
        }

        const ALL: [&str; 4] = ["CanGoNext", "CanGoPrevious", "CanPause", "CanPlay"];

        #[test]
        fn a_name_another_process_took_since_the_match_gets_no_key() {
            // "a" plays, but its name now belongs to another connection than the one matched.
            let mut bus = Keys::default().player("a", Status::Playing, &ALL).player(
                "b",
                Status::Paused,
                &ALL,
            );
            bus.taken.push("a".into());
            let (a, b) = (info("a"), info("b"));
            assert_eq!(
                press(&bus, &[a.clone(), b.clone()], MediaAction::Next).unwrap(),
                PressResult::Done
            );
            assert_eq!(*bus.calls.borrow(), ["Next b"]);
            bus.taken.push("b".into());
            assert_eq!(
                press(&bus, &[a.clone(), b.clone()], MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(can(&bus, &[a.clone(), b.clone()]), Can::default());
        }

        #[test]
        fn a_key_goes_to_the_shares_player_that_plays_and_to_no_other() {
            // "c" plays too, but it is not one of the share's players.
            let bus = Keys::default()
                .player("a", Status::Paused, &ALL)
                .player("b", Status::Playing, &ALL)
                .player("c", Status::Playing, &ALL);
            let (a, b) = (info("a"), info("b"));
            let ours = [a, b];
            for action in MediaAction::ALL {
                assert_eq!(press(&bus, &ours, action).unwrap(), PressResult::Done);
            }
            assert_eq!(
                *bus.calls.borrow(),
                ["Next b", "Previous b", "PlayPause b"],
                "only the share's player that plays"
            );
        }

        #[test]
        fn with_none_playing_a_key_goes_to_the_first_paused_one() {
            let bus = Keys::default()
                .player("b", Status::Paused, &ALL)
                .player("a", Status::Stopped, &ALL)
                .player("c", Status::Paused, &ALL);
            let (a, b, c) = (info("a"), info("b"), info("c"));
            press(&bus, &[c, a, b], MediaAction::PlayPause).unwrap();
            assert_eq!(*bus.calls.borrow(), ["PlayPause b"]);
        }

        #[test]
        fn no_player_that_answers_is_no_player() {
            let bus = Keys::default();
            let gone = info("gone");
            assert_eq!(
                press(&bus, std::slice::from_ref(&gone), MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(
                press(&bus, &[], MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(can(&bus, std::slice::from_ref(&gone)), Can::default());
            assert!(bus.calls.borrow().is_empty());
        }

        #[test]
        fn what_the_player_says_it_can_do_is_what_the_room_may_press() {
            let bus = Keys::default().player("a", Status::Playing, &["CanGoNext", "CanPlay"]);
            let a = info("a");
            assert_eq!(
                can(&bus, std::slice::from_ref(&a)),
                Can {
                    next: true,
                    previous: false,
                    play_pause: false,
                },
                "playing, it must be able to pause"
            );
            assert_eq!(
                press(&bus, std::slice::from_ref(&a), MediaAction::Previous).unwrap(),
                PressResult::Refused
            );
            assert_eq!(
                press(&bus, std::slice::from_ref(&a), MediaAction::PlayPause).unwrap(),
                PressResult::Refused
            );
            assert!(
                bus.calls.borrow().is_empty(),
                "a key it cannot take is never sent"
            );
            let paused = Keys::default().player("a", Status::Paused, &["CanPlay"]);
            assert!(
                can(&paused, std::slice::from_ref(&a)).play_pause,
                "paused, it must be able to play"
            );
        }

        #[test]
        fn an_error_is_a_refusal_and_a_late_answer_an_error() {
            let mut bus = Keys::default().player("a", Status::Playing, &ALL);
            bus.answer = Some(|| ControlError::Backend("org.mpris.Error".into()));
            let a = info("a");
            assert_eq!(
                press(&bus, std::slice::from_ref(&a), MediaAction::Next).unwrap(),
                PressResult::Refused
            );
            bus.answer = Some(|| ControlError::Timeout);
            assert!(matches!(
                press(&bus, std::slice::from_ref(&a), MediaAction::Next),
                Err(ControlError::Timeout)
            ));
        }
    }
}
