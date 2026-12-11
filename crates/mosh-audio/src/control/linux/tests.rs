//! The stage hand-off's model driven against fake MPRIS players on a private bus: what happens to
//! the shared player, and to another app's player, as the share's stage moves. The share's player
//! matches by name here, as a paused player with no stream does: the bus has no PipeWire beside it.
//! The room's media keys run through the same model and land on the same player.

use std::sync::{Arc, Mutex};

use mosh_core::handoff::{Action, Handoff, Outcome, Policy, Stage, Step, Support};
use mosh_core::remote::MediaAction;

use super::ProcFs;
use super::mpris::{Bus, PATH, ZBus};
use super::testbus::{daemon, on_thread};
use crate::capture::AppMatch;
use crate::control::media;
use crate::control::players::{self, PlayerInfo};
use crate::control::{PauseResult, Paused, PlayResult, PressResult, ResumeResult};

type Status = Arc<Mutex<&'static str>>;

struct Root(&'static str);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        self.0.into()
    }
}

struct Player(Status);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn pause(&self) {
        *self.0.lock().unwrap() = "Paused";
    }
    fn play(&self) {
        *self.0.lock().unwrap() = "Playing";
    }
    fn play_pause(&self) {
        let mut s = self.0.lock().unwrap();
        *s = if *s == "Playing" { "Paused" } else { "Playing" };
    }
    #[zbus(property)]
    fn playback_status(&self) -> String {
        (*self.0.lock().unwrap()).into()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
}

/// A fake player on the bus at `address`, served until the connection drops.
fn serve(
    address: &str,
    name: &str,
    identity: &'static str,
    status: &Status,
) -> zbus::blocking::Connection {
    zbus::blocking::connection::Builder::address(address)
        .unwrap()
        .name(format!("org.mpris.MediaPlayer2.{name}"))
        .unwrap()
        .serve_at(PATH, Root(identity))
        .unwrap()
        .serve_at(PATH, Player(status.clone()))
        .unwrap()
        .build()
        .unwrap()
}

const PAUSE: Support = Support {
    pause: true,
    mute: false,
};

/// Runs what the model asks for at `now`, as the engine does, on the players of a Spotify share.
struct Driver {
    bus: ZBus,
    ours: Vec<PlayerInfo>,
    to_play: Vec<PlayerInfo>,
    paused: Option<Paused>,
}

impl Driver {
    /// The fake players run in this process, so AudioMosh's own pid here is one no process has.
    fn new(address: &str) -> Driver {
        let bus = ZBus::at(address).unwrap();
        let all = bus.players().unwrap();
        let wanted = [AppMatch::Name("Spotify".into())];
        let ours: Vec<PlayerInfo> = players::for_apps(&all, &[], &wanted, &ProcFs, u32::MAX)
            .into_iter()
            .cloned()
            .collect();
        assert_eq!(ours.len(), 1, "{all:?}");
        let to_play = players::to_play(&all, &[], &wanted, &ProcFs, u32::MAX)
            .into_iter()
            .cloned()
            .collect();
        Driver {
            bus,
            ours,
            to_play,
            paused: None,
        }
    }

    fn drive(&mut self, h: &mut Handoff, now: u64) -> Vec<Action> {
        let mut acted = Vec::new();
        while let Step::Act(a) = h.next(now) {
            let outcome = self.act(a);
            h.outcome(outcome, now);
            acted.push(a);
        }
        acted
    }

    fn act(&mut self, action: Action) -> Outcome {
        let ours: Vec<_> = self.ours.iter().map(PlayerInfo::player_ref).collect();
        match action {
            Action::Pause => match media::pause(&self.bus, &ours) {
                PauseResult::Paused(p) => {
                    self.paused = Some(p);
                    Outcome::Done
                }
                PauseResult::NotPlaying => Outcome::Nothing,
                PauseResult::Unable => Outcome::Failed,
            },
            Action::Resume => match media::resume(&self.bus, self.paused.as_ref().unwrap()) {
                ResumeResult::Resumed => Outcome::Done,
                ResumeResult::Nothing => Outcome::Nothing,
                ResumeResult::Failed(_) => Outcome::Failed,
            },
            Action::Check => {
                let p = self.paused.as_mut().unwrap();
                if media::check(&self.bus, p) {
                    Outcome::Done
                } else {
                    Outcome::Nothing
                }
            }
            Action::Play => {
                let to_play: Vec<_> = self.to_play.iter().map(PlayerInfo::player_ref).collect();
                match media::play(&self.bus, &to_play) {
                    PlayResult::Played => Outcome::Done,
                    PlayResult::Nothing => Outcome::Nothing,
                    PlayResult::Unable => Outcome::Failed,
                }
            }
            // The engine presses the players a pick may play.
            Action::Press(key) => {
                let to_play: Vec<_> = self.to_play.iter().map(PlayerInfo::player_ref).collect();
                match media::press(&self.bus, &to_play, key) {
                    Ok(PressResult::Done) => Outcome::Done,
                    Ok(PressResult::NoPlayer) => Outcome::Nothing,
                    Ok(PressResult::Refused) | Err(_) => Outcome::Failed,
                }
            }
            // No test here says a song changed: `songs::tests` has the pause at a song's start.
            Action::Mute | Action::Unmute | Action::PauseAtStart => Outcome::Failed,
        }
    }
}

/// Spotify is the share's player, VLC another app's. Both start as given.
fn with_players(
    spotify: &'static str,
    vlc: &'static str,
    test: impl FnOnce(&str, &Status, &Status) + Send + 'static,
) {
    let Some(daemon) = daemon() else {
        return;
    };
    let address = daemon.address.clone();
    on_thread(move || {
        let (s, v) = (Arc::new(Mutex::new(spotify)), Arc::new(Mutex::new(vlc)));
        let _spotify = serve(&address, "spotify", "Spotify", &s);
        let _vlc = serve(&address, "vlc", "VLC media player", &v);
        test(&address, &s, &v);
    });
    drop(daemon);
}

fn status(s: &Status) -> &'static str {
    *s.lock().unwrap()
}

/// The owner's report: the user paused Spotify, then their share was picked. It plays now.
#[test]
fn a_share_picked_with_its_player_paused_by_the_user_plays_it() {
    with_players("Paused", "Paused", |address, spotify, vlc| {
        let mut d = Driver::new(address);
        let mut h = Handoff::new(Policy::Pause, PAUSE, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        assert_eq!(
            d.drive(&mut h, 11_000),
            [Action::Pause],
            "not playing: nothing held"
        );
        assert_eq!(status(spotify), "Paused");
        h.stage(Stage::Mine, 20_000);
        assert!(
            d.drive(&mut h, 20_500).is_empty(),
            "the pick holds for a second first"
        );
        assert_eq!(d.drive(&mut h, 21_000), [Action::Play]);
        assert_eq!(status(spotify), "Playing");
        assert_eq!(status(vlc), "Paused", "another app's player is left alone");
    });
}

#[test]
fn a_share_picked_again_resumes_what_the_handoff_paused() {
    with_players("Playing", "Paused", |address, spotify, vlc| {
        let mut d = Driver::new(address);
        let mut h = Handoff::new(Policy::Pause, PAUSE, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        assert_eq!(d.drive(&mut h, 11_000), [Action::Pause]);
        assert_eq!(status(spotify), "Paused");
        assert_eq!(d.drive(&mut h, 13_000), [Action::Check]);
        h.stage(Stage::Mine, 20_000);
        assert_eq!(d.drive(&mut h, 20_250), [Action::Resume]);
        assert_eq!(status(spotify), "Playing");
        assert!(
            d.drive(&mut h, 21_000).is_empty(),
            "the resume was the play"
        );
        assert_eq!(status(vlc), "Paused");
    });
}

#[test]
fn a_pause_pressed_while_on_stage_stays_and_other_players_are_never_touched() {
    with_players("Paused", "Playing", |address, spotify, vlc| {
        let mut d = Driver::new(address);
        let mut h = Handoff::new(Policy::Pause, PAUSE, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(d.drive(&mut h, 6_000), [Action::Play]);
        assert_eq!(status(spotify), "Playing");
        // The user pauses Spotify while the room hears it.
        *spotify.lock().unwrap() = "Paused";
        for t in [7_000, 30_000, 120_000] {
            h.stage(Stage::Mine, t);
            assert!(d.drive(&mut h, t).is_empty());
        }
        assert_eq!(status(spotify), "Paused");
        assert_eq!(status(vlc), "Playing", "never paused by Spotify's hand-off");
    });
}

/// The room pauses the share it just picked before the pick's play runs: the play does not undo
/// the room's pause, and the key never reaches another app's player.
#[test]
fn a_play_pause_the_room_pressed_before_the_pick_played_stays() {
    with_players("Playing", "Paused", |address, spotify, vlc| {
        let mut d = Driver::new(address);
        let mut h = Handoff::new(Policy::Pause, PAUSE, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        let run = h.press(MediaAction::PlayPause).expect("on stage");
        let outcome = d.act(run);
        h.outcome(outcome, 5_100);
        assert_eq!(outcome, Outcome::Done);
        assert_eq!(status(spotify), "Paused");
        assert!(
            d.drive(&mut h, 6_000).is_empty(),
            "no play after the room's pause"
        );
        assert!(d.drive(&mut h, 60_000).is_empty());
        assert_eq!(status(spotify), "Paused");
        assert_eq!(status(vlc), "Paused", "another app's player is left alone");
    });
}
