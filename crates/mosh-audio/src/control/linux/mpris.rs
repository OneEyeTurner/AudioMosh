//! Pausing, resuming and playing MPRIS players on the D-Bus session bus, and pressing their media
//! keys.
//!
//! The rules run against the small [`Bus`] trait, so tests use a fake. [`ZBus`] is the real bus.
//! Every call has a 1 s timeout, so a player that hangs cannot hold the hand-off, and connecting
//! gives up after 2 s. While a connect given up on still runs, no other starts.

use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, Proxy, connection, proxy};
use zbus::names::BusName;
use zbus::proxy::CacheProperties;
use zbus::zvariant::OwnedValue;

use super::super::players::{PREFIX, PlayerInfo};
use super::super::{
    Can, ControlError, MediaAction, PauseResult, Paused, PlayResult, PlayerRef, PressResult,
    ResumeResult,
};

pub(crate) const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const TIMEOUT: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    Stopped,
}

/// What the hand-off needs from the session bus.
pub trait Bus {
    fn players(&self) -> Result<Vec<PlayerInfo>, ControlError>;
    /// The unique name of the connection that owns `name` now. `None` when no one owns it or the
    /// bus did not answer.
    fn owner(&self, name: &str) -> Option<String>;
    /// `None` when the player did not answer or sent something else.
    fn status(&self, name: &str) -> Option<Status>;
    /// A boolean player property such as `CanPause`. False when the player did not answer.
    fn can(&self, name: &str, property: &str) -> bool;
    /// Calls a player method such as `Pause`.
    fn call(&self, name: &str, method: &str) -> Result<(), ControlError>;
}

fn still_owned(bus: &impl Bus, name: &str, owner: &str) -> bool {
    bus.owner(name).as_deref() == Some(owner)
}

/// Pauses each of `players` that plays. A player that plays but cannot be paused, or did not say
/// whether it plays, makes the result `Unable` unless another one paused, so a mute can follow.
pub fn pause(bus: &impl Bus, players: &[&PlayerInfo]) -> PauseResult {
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
pub fn play(bus: &impl Bus, players: &[&PlayerInfo]) -> PlayResult {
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
pub fn resume(bus: &impl Bus, paused: &Paused) -> ResumeResult {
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
pub fn check(bus: &impl Bus, paused: &mut Paused) -> bool {
    paused.players.retain(|r| {
        still_owned(bus, &r.name, &r.owner)
            && !matches!(bus.status(&r.name), Some(Status::Playing | Status::Stopped))
    });
    !paused.players.is_empty()
}

/// The player of `players` a media key goes to: the first by bus name that plays, else the first
/// that is paused, else the first that is stopped. A player that does not say is skipped, and so
/// is a name another connection took over since the share matched it. So a share whose app runs
/// two players, such as two browser tabs, presses the one the room hears.
pub fn pick<'p>(bus: &impl Bus, players: &[&'p PlayerInfo]) -> Option<(&'p PlayerInfo, Status)> {
    let mut players = players.to_vec();
    players.sort_by(|a, b| a.name.cmp(&b.name));
    let told: Vec<(&PlayerInfo, Status)> = players
        .into_iter()
        .filter(|p| still_owned(bus, &p.name, &p.owner))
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
pub fn can(bus: &impl Bus, players: &[&PlayerInfo]) -> Can {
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
    bus: &impl Bus,
    players: &[&PlayerInfo],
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

fn backend(e: impl std::fmt::Display) -> ControlError {
    ControlError::Backend(format!("D-Bus: {e}"))
}

/// The thread of the last connect given up on, while it may still run.
type GivenUp = Mutex<Option<JoinHandle<()>>>;

static GIVEN_UP: GivenUp = Mutex::new(None);

/// Connecting has no timeout of its own, so it runs on a thread of its own, given up on after
/// `timeout`. Nothing has changed by then. A thread given up on ends when the connection does, so
/// while it runs no other connect starts: a dbus-daemon that hangs holds one thread, not one per
/// read. Connects take turns, so a second waits for the first to connect or be given up on.
fn connect_within(
    given_up: &GivenUp,
    timeout: Duration,
    builder: impl FnOnce() -> zbus::Result<connection::Builder<'static>> + Send + 'static,
) -> Result<Connection, ControlError> {
    let mut stuck = given_up.lock().unwrap_or_else(PoisonError::into_inner);
    if stuck.as_ref().is_some_and(|t| !t.is_finished()) {
        return Err(backend(
            "the session bus has not answered an earlier connect",
        ));
    }
    *stuck = None;
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("mosh-dbus-connect".into())
        .spawn(move || {
            let _ = tx.send(builder().and_then(|b| b.method_timeout(TIMEOUT).build()));
        })
        .map_err(backend)?;
    match rx.recv_timeout(timeout) {
        Ok(conn) => conn.map_err(backend),
        Err(_) => {
            *stuck = Some(thread);
            Err(backend("the session bus did not answer"))
        }
    }
}

/// A connection to a D-Bus bus.
pub struct ZBus {
    conn: Connection,
    dbus: DBusProxy<'static>,
}

impl ZBus {
    /// The user's session bus.
    pub fn session() -> Result<ZBus, ControlError> {
        ZBus::connect(&GIVEN_UP, connection::Builder::session)
    }

    /// The bus at `address`, for tests on a private bus. Each has a slot of its own, so a slow
    /// connect in one test refuses no other test's.
    #[cfg(test)]
    pub fn at(address: &str) -> Result<ZBus, ControlError> {
        let address = address.to_owned();
        let given_up = GivenUp::new(None);
        ZBus::connect(&given_up, move || {
            connection::Builder::address(address.as_str())
        })
    }

    fn connect(
        given_up: &GivenUp,
        builder: impl FnOnce() -> zbus::Result<connection::Builder<'static>> + Send + 'static,
    ) -> Result<ZBus, ControlError> {
        let conn = connect_within(given_up, CONNECT_TIMEOUT, builder)?;
        let dbus = DBusProxy::new(&conn).map_err(backend)?;
        Ok(ZBus { conn, dbus })
    }

    fn proxy(&self, name: &str, interface: &'static str) -> Option<Proxy<'static>> {
        proxy::Builder::<Proxy<'static>>::new(&self.conn)
            .destination(name.to_owned())
            .ok()?
            .path(PATH)
            .ok()?
            .interface(interface)
            .ok()?
            .cache_properties(CacheProperties::No)
            .build()
            .ok()
    }

    /// A property of the player's `Player` interface. `Err(Late)` when the player did not answer
    /// in time, `Ok(Err(..))` when it answered with an error or something else.
    pub fn player_property<T>(&self, name: &str, property: &str) -> Result<Result<T, String>, Late>
    where
        T: TryFrom<OwnedValue>,
        T::Error: Into<zbus::Error>,
    {
        let Some(proxy) = self.proxy(name, PLAYER) else {
            return Ok(Err(format!("no player {name}")));
        };
        match proxy.get_property::<T>(property) {
            Ok(v) => Ok(Ok(v)),
            Err(e) if late(&e) => Err(Late),
            Err(e) => Ok(Err(format!("D-Bus: {e}"))),
        }
    }
}

/// A player that did not answer in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Late;

/// Whether `e` says the call ran out of time: zbus's own method timeout, or the bus saying the
/// player never replied.
fn late(e: &zbus::Error) -> bool {
    match e {
        zbus::Error::InputOutput(io) => io.kind() == std::io::ErrorKind::TimedOut,
        zbus::Error::FDO(fdo) => matches!(
            **fdo,
            zbus::fdo::Error::TimedOut(_) | zbus::fdo::Error::NoReply(_)
        ),
        _ => false,
    }
}

impl Bus for ZBus {
    fn players(&self) -> Result<Vec<PlayerInfo>, ControlError> {
        let names = self.dbus.list_names().map_err(backend)?;
        Ok(names
            .iter()
            .map(|n| n.as_str())
            .filter(|n| n.starts_with(PREFIX))
            .filter_map(|name| {
                let bus_name = BusName::try_from(name).ok()?;
                let owner = self.owner(name)?;
                let pid = self.dbus.get_connection_unix_process_id(bus_name).ok();
                let root = self.proxy(name, ROOT);
                let text = |p: &str| root.as_ref()?.get_property::<String>(p).ok();
                Some(PlayerInfo {
                    name: name.to_owned(),
                    owner,
                    pid,
                    identity: text("Identity"),
                    desktop_entry: text("DesktopEntry"),
                })
            })
            .collect())
    }

    fn owner(&self, name: &str) -> Option<String> {
        let bus_name = BusName::try_from(name).ok()?;
        let owner = self.dbus.get_name_owner(bus_name).ok()?;
        Some(owner.to_string())
    }

    fn status(&self, name: &str) -> Option<Status> {
        let status = self
            .proxy(name, PLAYER)?
            .get_property::<String>("PlaybackStatus")
            .ok()?;
        match status.as_str() {
            "Playing" => Some(Status::Playing),
            "Paused" => Some(Status::Paused),
            "Stopped" => Some(Status::Stopped),
            _ => None,
        }
    }

    fn can(&self, name: &str, property: &str) -> bool {
        self.proxy(name, PLAYER)
            .and_then(|p| p.get_property::<bool>(property).ok())
            .unwrap_or(false)
    }

    fn call(&self, name: &str, method: &str) -> Result<(), ControlError> {
        let proxy = self
            .proxy(name, PLAYER)
            .ok_or_else(|| ControlError::Backend(format!("no player {name}")))?;
        proxy.call_method(method, &()).map(drop).map_err(|e| {
            if late(&e) {
                ControlError::Timeout
            } else {
                backend(e)
            }
        })
    }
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
        fn info(&self, name: &str) -> PlayerInfo {
            PlayerInfo {
                name: name.into(),
                owner: format!(":{name}"),
                pid: None,
                identity: None,
                desktop_entry: None,
            }
        }
    }

    impl Bus for Fake {
        fn players(&self) -> Result<Vec<PlayerInfo>, ControlError> {
            Ok(self.players.borrow().keys().map(|n| self.info(n)).collect())
        }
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

    fn refs(bus: &Fake, names: &[&str]) -> Vec<PlayerInfo> {
        names.iter().map(|n| bus.info(n)).collect()
    }

    #[test]
    fn pauses_only_what_plays_and_resumes_only_what_it_paused() {
        let bus = Fake::with(&[
            ("a", Some(Status::Playing), true),
            ("b", Some(Status::Paused), true),
        ]);
        let infos = refs(&bus, &["a", "b"]);
        let matched: Vec<&PlayerInfo> = infos.iter().collect();
        let PauseResult::Paused(paused) = pause(&bus, &matched) else {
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
        assert_eq!(pause(&bus, &[&infos[0]]), PauseResult::NotPlaying);
    }

    #[test]
    fn no_player_or_one_that_cannot_pause_is_unable() {
        let bus = Fake::with(&[("a", Some(Status::Playing), false), ("b", None, true)]);
        assert_eq!(pause(&bus, &[]), PauseResult::Unable);
        let infos = refs(&bus, &["a", "b"]);
        assert_eq!(pause(&bus, &[&infos[0]]), PauseResult::Unable);
        assert_eq!(pause(&bus, &[&infos[1]]), PauseResult::Unable);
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
        let matched: Vec<&PlayerInfo> = infos.iter().collect();
        let PauseResult::Paused(mut paused) = pause(&bus, &matched) else {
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
        let PauseResult::Paused(paused) = pause(&bus, &[&infos[0]]) else {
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
        let matched: Vec<&PlayerInfo> = infos.iter().collect();
        let PauseResult::Paused(paused) = pause(&bus, &matched) else {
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
        let PauseResult::Paused(paused) = pause(&bus, &[&infos[0]]) else {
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
        let matched: Vec<&PlayerInfo> = infos.iter().collect();
        assert_eq!(play(&bus, &matched), PlayResult::Played);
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
        let matched: Vec<&PlayerInfo> = infos.iter().collect();
        assert_eq!(play(&bus, &matched), PlayResult::Nothing);
        assert_eq!(play(&bus, &[]), PlayResult::Nothing);
        assert!(bus.calls.borrow().is_empty());
        assert_eq!(bus.status("a"), Some(Status::Paused));
    }

    #[test]
    fn play_reports_a_player_that_would_not_play() {
        let bus = Fake::with(&[("a", Some(Status::Paused), false)]);
        let infos = refs(&bus, &["a"]);
        assert_eq!(play(&bus, &[&infos[0]]), PlayResult::Unable);
        assert!(bus.calls.borrow().is_empty(), "CanPlay is false");

        let bus = Fake::with(&[("a", Some(Status::Paused), true)]);
        let infos = refs(&bus, &["a"]);
        bus.fail("Play a", false);
        assert_eq!(play(&bus, &[&infos[0]]), PlayResult::Unable);
        bus.fail("Play a", true);
        assert_eq!(
            play(&bus, &[&infos[0]]),
            PlayResult::Played,
            "timed out, but it landed"
        );
        // A player that quit and came back as a new connection is not the one matched.
        let bus = Fake::with(&[("a", Some(Status::Paused), true)]);
        let infos = refs(&bus, &["a"]);
        bus.players.borrow_mut().get_mut("a").unwrap().0 = ":new".into();
        assert_eq!(play(&bus, &[&infos[0]]), PlayResult::Nothing);
    }

    #[test]
    fn a_pause_that_did_not_land_is_unable() {
        let bus = Fake::with(&[("a", Some(Status::Playing), true)]);
        let infos = refs(&bus, &["a"]);
        bus.fail("Pause a", false);
        assert_eq!(pause(&bus, &[&infos[0]]), PauseResult::Unable);
        assert_eq!(bus.status("a"), Some(Status::Playing));
    }

    #[test]
    fn a_connect_that_hangs_holds_one_thread_until_it_ends() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, mpsc};
        let given_up = GivenUp::new(None);
        let started = Arc::new(AtomicUsize::new(0));
        let (release, hang) = mpsc::channel::<()>();
        let s = started.clone();
        let hung = connect_within(&given_up, Duration::from_millis(50), move || {
            s.fetch_add(1, Ordering::SeqCst);
            let _ = hang.recv();
            Err(zbus::Error::Failure("hung".into()))
        });
        assert!(matches!(hung, Err(ControlError::Backend(e)) if e.contains("did not answer")));
        // While the first thread still runs, a second connect starts no thread.
        let s = started.clone();
        let refused = connect_within(&given_up, Duration::from_millis(50), move || {
            s.fetch_add(1, Ordering::SeqCst);
            Err(zbus::Error::Failure("never".into()))
        });
        assert!(matches!(refused, Err(ControlError::Backend(e)) if e.contains("earlier connect")));
        assert_eq!(started.load(Ordering::SeqCst), 1);
        // Once it ends, connecting tries again.
        release.send(()).unwrap();
        while given_up
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|t| !t.is_finished())
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let s = started.clone();
        let again = connect_within(&given_up, Duration::from_secs(5), move || {
            s.fetch_add(1, Ordering::SeqCst);
            Err(zbus::Error::Failure("refused".into()))
        });
        assert!(matches!(again, Err(ControlError::Backend(e)) if e.contains("refused")));
        assert_eq!(started.load(Ordering::SeqCst), 2);
        assert!(given_up.lock().unwrap().is_none());
    }

    /// Media keys against a fake bus whose players have any `Can*` properties.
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

        impl Bus for Keys {
            fn players(&self) -> Result<Vec<PlayerInfo>, ControlError> {
                unreachable!("the caller matches players")
            }
            fn owner(&self, name: &str) -> Option<String> {
                let taken = self.taken.iter().any(|t| t == name);
                Some(if taken {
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

        fn info(name: &str) -> PlayerInfo {
            PlayerInfo {
                name: name.into(),
                owner: format!(":{name}"),
                pid: None,
                identity: None,
                desktop_entry: None,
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
                press(&bus, &[&a, &b], MediaAction::Next).unwrap(),
                PressResult::Done
            );
            assert_eq!(*bus.calls.borrow(), ["Next b"]);
            bus.taken.push("b".into());
            assert_eq!(
                press(&bus, &[&a, &b], MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(can(&bus, &[&a, &b]), Can::default());
        }

        #[test]
        fn a_key_goes_to_the_shares_player_that_plays_and_to_no_other() {
            // "c" plays too, but it is not one of the share's players.
            let bus = Keys::default()
                .player("a", Status::Paused, &ALL)
                .player("b", Status::Playing, &ALL)
                .player("c", Status::Playing, &ALL);
            let (a, b) = (info("a"), info("b"));
            let ours = [&a, &b];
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
            press(&bus, &[&c, &a, &b], MediaAction::PlayPause).unwrap();
            assert_eq!(*bus.calls.borrow(), ["PlayPause b"]);
        }

        #[test]
        fn no_player_that_answers_is_no_player() {
            let bus = Keys::default();
            let gone = info("gone");
            assert_eq!(
                press(&bus, &[&gone], MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(
                press(&bus, &[], MediaAction::Next).unwrap(),
                PressResult::NoPlayer
            );
            assert_eq!(can(&bus, &[&gone]), Can::default());
            assert!(bus.calls.borrow().is_empty());
        }

        #[test]
        fn what_the_player_says_it_can_do_is_what_the_room_may_press() {
            let bus = Keys::default().player("a", Status::Playing, &["CanGoNext", "CanPlay"]);
            let a = info("a");
            assert_eq!(
                can(&bus, &[&a]),
                Can {
                    next: true,
                    previous: false,
                    play_pause: false,
                },
                "playing, it must be able to pause"
            );
            assert_eq!(
                press(&bus, &[&a], MediaAction::Previous).unwrap(),
                PressResult::Refused
            );
            assert_eq!(
                press(&bus, &[&a], MediaAction::PlayPause).unwrap(),
                PressResult::Refused
            );
            assert!(
                bus.calls.borrow().is_empty(),
                "a key it cannot take is never sent"
            );
            let paused = Keys::default().player("a", Status::Paused, &["CanPlay"]);
            assert!(
                can(&paused, &[&a]).play_pause,
                "paused, it must be able to play"
            );
        }

        #[test]
        fn an_error_is_a_refusal_and_a_late_answer_an_error() {
            let mut bus = Keys::default().player("a", Status::Playing, &ALL);
            bus.answer = Some(|| ControlError::Backend("org.mpris.Error".into()));
            let a = info("a");
            assert_eq!(
                press(&bus, &[&a], MediaAction::Next).unwrap(),
                PressResult::Refused
            );
            bus.answer = Some(|| ControlError::Timeout);
            assert!(matches!(
                press(&bus, &[&a], MediaAction::Next),
                Err(ControlError::Timeout)
            ));
        }
    }

    /// A fake MPRIS player, served on a private bus.
    mod private_bus {
        use super::super::*;
        use crate::control::linux::testbus::daemon;
        use std::sync::{Arc, Mutex};

        const NAME: &str = "org.mpris.MediaPlayer2.mosh_test";

        struct Root;

        #[zbus::interface(name = "org.mpris.MediaPlayer2")]
        impl Root {
            #[zbus(property)]
            fn identity(&self) -> String {
                "Mosh Test Player".into()
            }
            #[zbus(property)]
            fn desktop_entry(&self) -> String {
                "mosh-test".into()
            }
        }

        struct Player(Arc<Mutex<&'static str>>, Arc<Mutex<Vec<&'static str>>>);

        #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
        impl Player {
            fn pause(&self) {
                *self.0.lock().unwrap() = "Paused";
            }
            fn play(&self) {
                *self.0.lock().unwrap() = "Playing";
            }
            fn next(&self) {
                self.1.lock().unwrap().push("Next");
            }
            fn previous(&self) {
                self.1.lock().unwrap().push("Previous");
            }
            fn play_pause(&self) {
                let mut status = self.0.lock().unwrap();
                *status = if *status == "Playing" {
                    "Paused"
                } else {
                    "Playing"
                };
            }
            #[zbus(property)]
            fn can_go_next(&self) -> bool {
                true
            }
            #[zbus(property)]
            fn can_go_previous(&self) -> bool {
                false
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

        /// zbus waits without a timeout while it connects, so the test runs on a thread and fails
        /// instead of hanging when the daemon misbehaves.
        #[test]
        fn pauses_and_resumes_a_player_on_a_private_bus() {
            let Some(daemon) = daemon() else {
                return;
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let address = daemon.address.clone();
            std::thread::spawn(move || {
                round_trip(&address);
                let _ = tx.send(());
            });
            match rx.recv_timeout(std::time::Duration::from_secs(20)) {
                Ok(()) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("timed out"),
                Err(_) => panic!("the test thread failed"),
            }
        }

        fn round_trip(address: &str) {
            let status = Arc::new(Mutex::new("Playing"));
            let keys = Arc::new(Mutex::new(Vec::new()));
            let _player = zbus::blocking::connection::Builder::address(address)
                .unwrap()
                .name(NAME)
                .unwrap()
                .serve_at(PATH, Root)
                .unwrap()
                .serve_at(PATH, Player(status.clone(), keys.clone()))
                .unwrap()
                .build()
                .unwrap();
            let bus = ZBus::at(address).unwrap();
            let players = bus.players().unwrap();
            let [found] = players.as_slice() else {
                panic!("players: {players:?}");
            };
            assert_eq!(found.name, NAME);
            assert_eq!(found.pid, Some(std::process::id()));
            assert_eq!(found.identity.as_deref(), Some("Mosh Test Player"));
            assert_eq!(found.desktop_entry.as_deref(), Some("mosh-test"));
            assert_eq!(bus.status(NAME), Some(Status::Playing));

            let PauseResult::Paused(mut paused) = pause(&bus, &[found]) else {
                panic!("not paused");
            };
            assert_eq!(*status.lock().unwrap(), "Paused");
            assert!(check(&bus, &mut paused));
            assert_eq!(resume(&bus, &paused), ResumeResult::Resumed);
            assert_eq!(*status.lock().unwrap(), "Playing");
            // Resumed: a check now finds it playing and lets it go.
            assert!(!check(&bus, &mut paused));

            // The room's keys, on the same player, through real D-Bus calls.
            assert_eq!(
                can(&bus, &[found]),
                Can {
                    next: true,
                    previous: false,
                    play_pause: true,
                }
            );
            assert_eq!(
                press(&bus, &[found], MediaAction::Next).unwrap(),
                PressResult::Done
            );
            assert_eq!(*keys.lock().unwrap(), ["Next"]);
            assert_eq!(
                press(&bus, &[found], MediaAction::Previous).unwrap(),
                PressResult::Refused,
                "it says it cannot go back"
            );
            assert_eq!(*keys.lock().unwrap(), ["Next"]);
            assert_eq!(
                press(&bus, &[found], MediaAction::PlayPause).unwrap(),
                PressResult::Done
            );
            assert_eq!(*status.lock().unwrap(), "Paused");
            assert_eq!(
                press(&bus, &[found], MediaAction::PlayPause).unwrap(),
                PressResult::Done
            );
            assert_eq!(*status.lock().unwrap(), "Playing");
            assert_eq!(bus.status("org.mpris.MediaPlayer2.nobody"), None);
            assert_eq!(bus.owner("org.mpris.MediaPlayer2.nobody"), None);
        }
    }
}
