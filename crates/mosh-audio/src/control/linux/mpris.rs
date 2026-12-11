//! MPRIS players on the D-Bus session bus.
//!
//! [`ZBus`] lists the players and runs the shared rules of [`super::super::media`] through
//! [`Players`]. Every call has a 1 s timeout, so a player that hangs cannot hold the hand-off, and
//! connecting gives up after 2 s. While a connect given up on still runs, no other starts.

use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, Proxy, connection, proxy};
use zbus::names::BusName;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedValue};
use zbus::{MatchRule, message};

use super::super::ControlError;
use super::super::media::{Owner, Players, Status};
use super::super::players::{PREFIX, PlayerInfo};

pub(crate) const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const TIMEOUT: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Lists the players on the bus. A trait so tests use a fake.
pub trait Bus {
    fn players(&self) -> Result<Vec<PlayerInfo>, ControlError>;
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

    /// The connection, for a stream of the messages it receives.
    pub(super) fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Asks the bus to send this connection each change of a player's properties. Their
    /// `PropertiesChanged` signals then reach a stream of [`Self::connection`].
    pub(super) fn match_player_changes(&self) -> Result<(), ControlError> {
        let rule = MatchRule::builder()
            .msg_type(message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.path(PATH))
            .and_then(|b| b.arg(0, PLAYER))
            .map_err(backend)?
            .build();
        self.dbus.add_match_rule(rule).map_err(backend)
    }

    /// Puts the player's song `track` back at its start (`SetPosition`). A player ignores it when
    /// `track` is no longer its song.
    pub(super) fn rewind(&self, name: &str, track: &str) -> Result<(), ControlError> {
        let track = ObjectPath::try_from(track).map_err(backend)?;
        let proxy = self
            .proxy(name, PLAYER)
            .ok_or_else(|| ControlError::Backend(format!("no player {name}")))?;
        proxy
            .call_method("SetPosition", &(track, 0_i64))
            .map(drop)
            .map_err(failed)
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

/// A failed call: [`ControlError::Timeout`] when the player did not answer in time.
fn failed(e: zbus::Error) -> ControlError {
    if late(&e) {
        ControlError::Timeout
    } else {
        backend(e)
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
                let Owner::Is(owner) = self.owner(name) else {
                    return None;
                };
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
}

impl Players for ZBus {
    fn owner(&self, name: &str) -> Owner {
        let Ok(bus_name) = BusName::try_from(name) else {
            return Owner::Gone;
        };
        match self.dbus.get_name_owner(bus_name) {
            Ok(owner) => Owner::Is(owner.to_string()),
            Err(zbus::fdo::Error::NameHasNoOwner(_)) => Owner::Gone,
            Err(_) => Owner::NoAnswer,
        }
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
        proxy.call_method(method, &()).map(drop).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A fake MPRIS player, served on a private bus.
    mod private_bus {
        use super::super::*;
        use crate::control::linux::testbus::daemon;
        use crate::control::media::{can, check, pause, press, resume};
        use crate::control::{Can, MediaAction, PauseResult, PressResult, ResumeResult};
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

            let PauseResult::Paused(mut paused) = pause(&bus, &[found.player_ref()]) else {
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
                can(&bus, &[found.player_ref()]),
                Can {
                    next: true,
                    previous: false,
                    play_pause: true,
                }
            );
            assert_eq!(
                press(&bus, &[found.player_ref()], MediaAction::Next).unwrap(),
                PressResult::Done
            );
            assert_eq!(*keys.lock().unwrap(), ["Next"]);
            assert_eq!(
                press(&bus, &[found.player_ref()], MediaAction::Previous).unwrap(),
                PressResult::Refused,
                "it says it cannot go back"
            );
            assert_eq!(*keys.lock().unwrap(), ["Next"]);
            assert_eq!(
                press(&bus, &[found.player_ref()], MediaAction::PlayPause).unwrap(),
                PressResult::Done
            );
            assert_eq!(*status.lock().unwrap(), "Paused");
            assert_eq!(
                press(&bus, &[found.player_ref()], MediaAction::PlayPause).unwrap(),
                PressResult::Done
            );
            assert_eq!(*status.lock().unwrap(), "Playing");
            assert_eq!(bus.status("org.mpris.MediaPlayer2.nobody"), None);
            assert_eq!(bus.owner("org.mpris.MediaPlayer2.nobody"), Owner::Gone);
        }
    }
}
