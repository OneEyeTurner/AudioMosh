//! The song watch and the pause at a song's start, against fake players on a private bus. As in
//! the hand-off's tests, the share's player matches by name: the bus has no PipeWire beside it, so
//! the watch is given the matching to use, and production gives it the real one.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::blocking::fdo::DBusProxy;
use zbus::zvariant::{Dict, ObjectPath, OwnedValue, Value};

use super::{Resolve, Watching, pause_at_start_on, watch};
use crate::capture::AppMatch;
use crate::control::linux::ProcFs;
use crate::control::linux::mpris::{Bus, PATH, ZBus};
use crate::control::linux::testbus::{daemon, on_thread};
use crate::control::players::{self, PlayerInfo};
use crate::control::{ControlError, PauseResult, PlayerRef, SongStart};

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const SPOTIFY: &str = "org.mpris.MediaPlayer2.spotify";
const VLC: &str = "org.mpris.MediaPlayer2.vlc";

/// How an id reaches the bus: mpv sends an object path, some players a string.
#[derive(Clone, Copy)]
enum Id {
    Path(&'static str),
    Str(&'static str),
}

#[derive(Clone, Copy)]
struct Song {
    id: Option<Id>,
    title: &'static str,
    artist: &'static str,
    length_us: i64,
}

fn song(id: &'static str, title: &'static str) -> Song {
    Song {
        id: Some(Id::Path(id)),
        title,
        artist: "Ann",
        length_us: 200_000_000,
    }
}

struct State {
    status: &'static str,
    song: Song,
    /// `None` for a player that does not say where it stands.
    position_us: Option<i64>,
    can_seek: bool,
    /// The `SetPosition` calls it took.
    seeks: Vec<(String, i64)>,
}

type Shared = Arc<Mutex<State>>;

struct Root(&'static str);

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        self.0.into()
    }
}

fn metadata(song: &Song) -> HashMap<String, OwnedValue> {
    let owned = |v: Value| OwnedValue::try_from(v).unwrap();
    let mut m = HashMap::new();
    match song.id {
        Some(Id::Path(p)) => {
            let path = ObjectPath::try_from(p).unwrap();
            m.insert("mpris:trackid".into(), owned(Value::from(path)));
        }
        Some(Id::Str(s)) => {
            m.insert("mpris:trackid".into(), owned(Value::from(s)));
        }
        None => {}
    }
    if !song.title.is_empty() {
        m.insert("xesam:title".into(), owned(Value::from(song.title)));
        m.insert("xesam:artist".into(), owned(Value::from(vec![song.artist])));
        m.insert("mpris:length".into(), owned(Value::from(song.length_us)));
    }
    m
}

struct Player(Shared);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn pause(&self) {
        self.0.lock().unwrap().status = "Paused";
    }
    fn play(&self) {
        self.0.lock().unwrap().status = "Playing";
    }
    fn set_position(&self, track: ObjectPath<'_>, position: i64) {
        let mut s = self.0.lock().unwrap();
        s.seeks.push((track.to_string(), position));
        s.position_us = Some(position);
    }
    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.lock().unwrap().status.into()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.0.lock().unwrap().can_seek
    }
    #[zbus(property)]
    fn position(&self) -> zbus::fdo::Result<i64> {
        let at = self.0.lock().unwrap().position_us;
        at.ok_or_else(|| zbus::fdo::Error::NotSupported("no position".into()))
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        metadata(&self.0.lock().unwrap().song)
    }
}

/// A fake player on the bus at `address`.
struct Fake {
    conn: Connection,
    state: Shared,
}

impl Fake {
    fn new(address: &str, name: &str, identity: &'static str, song: Song) -> Fake {
        let state = Arc::new(Mutex::new(State {
            status: "Playing",
            song,
            position_us: Some(90_000_000),
            can_seek: true,
            seeks: Vec::new(),
        }));
        let conn = zbus::blocking::connection::Builder::address(address)
            .unwrap()
            .name(name.to_owned())
            .unwrap()
            .serve_at(PATH, Root(identity))
            .unwrap()
            .serve_at(PATH, Player(state.clone()))
            .unwrap()
            .build()
            .unwrap();
        Fake { conn, state }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    fn status(&self) -> &'static str {
        self.with(|s| s.status)
    }

    fn seeks(&self) -> Vec<(String, i64)> {
        self.with(|s| s.seeks.clone())
    }

    fn signal(&self, changed: HashMap<&str, Value>, invalidated: Vec<&str>) {
        self.conn
            .emit_signal(
                None::<&str>,
                PATH,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &(PLAYER, changed, invalidated),
            )
            .unwrap();
    }

    /// Says what the player holds now, as mpv does when it moves to its next song.
    fn announce(&self) {
        let dict = Dict::from(
            metadata(&self.with(|s| s.song))
                .into_iter()
                .map(|(k, v)| (k, Value::from(v)))
                .collect::<HashMap<_, _>>(),
        );
        self.signal(HashMap::from([("Metadata", Value::from(dict))]), vec![]);
    }

    /// Moves to `song`, with the position mpv reports right then, which is before the song.
    fn move_to(&self, song: Song) {
        self.with(|s| {
            s.song = song;
            s.position_us = Some(-190_000);
        });
        self.announce();
    }

    /// The player's own state changes and the signal names `Metadata` without its value.
    fn move_to_invalidated(&self, song: Song) {
        self.with(|s| s.song = song);
        self.signal(HashMap::new(), vec!["Metadata"]);
    }

    fn me(&self) -> String {
        self.conn.unique_name().unwrap().to_string()
    }
}

fn names(all: &[PlayerInfo], app: &str) -> Result<Vec<PlayerRef>, ControlError> {
    let wanted = [AppMatch::Name(app.into())];
    Ok(players::for_apps(all, &[], &wanted, &ProcFs, u32::MAX)
        .into_iter()
        .map(PlayerInfo::player_ref)
        .collect())
}

/// The share is Spotify's.
fn spotify() -> Resolve {
    Box::new(|all| names(all, "Spotify"))
}

fn start(address: &str) -> (Watching, Receiver<SongStart>) {
    let (tx, rx) = channel();
    let address = address.to_owned();
    let watching = watch(
        move || ZBus::at(&address),
        spotify(),
        Box::new(move |s| {
            let _ = tx.send(s);
        }),
    )
    .unwrap();
    (watching, rx)
}

fn heard(rx: &Receiver<SongStart>) -> SongStart {
    rx.recv_timeout(Duration::from_secs(5))
        .expect("a song start was told")
}

/// Nothing more is told: the watch is given this long to say something it should not.
fn silent(rx: &Receiver<SongStart>) {
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(250)),
        Err(RecvTimeoutError::Timeout)
    );
}

fn with_bus(test: impl FnOnce(&str) + Send + 'static) {
    let Some(daemon) = daemon() else {
        return;
    };
    let address = daemon.address.clone();
    on_thread(move || test(&address));
    drop(daemon);
}

fn one() -> Song {
    song("/1", "One")
}

#[test]
fn a_move_to_the_next_song_is_told_once() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let (_watch, rx) = start(address);
        spotify.move_to(song("/2", "Two"));
        let told = heard(&rx);
        assert_eq!(told.player.name, SPOTIFY);
        assert_eq!(told.player.owner, spotify.me());
        assert_eq!(told.track.as_deref(), Some("/2"));
        // The same song said again, and the same song with other details, are no move.
        spotify.announce();
        spotify.with(|s| s.song.length_us += 1);
        spotify.announce();
        spotify.move_to(song("/3", "Three"));
        assert_eq!(heard(&rx).track.as_deref(), Some("/3"));
        silent(&rx);
    });
}

#[test]
fn a_move_is_told_whichever_way_the_player_names_the_song() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let (_watch, rx) = start(address);
        // An id sent as a string.
        spotify.move_to(Song {
            id: Some(Id::Str("track-2")),
            ..song("", "Two")
        });
        assert_eq!(heard(&rx).track.as_deref(), Some("track-2"));
        // Another title, or another artist, under the same id.
        spotify.move_to(Song {
            title: "Two, live",
            ..spotify.with(|s| s.song)
        });
        assert_eq!(heard(&rx).track.as_deref(), Some("track-2"));
        spotify.move_to(Song {
            artist: "Bo",
            ..spotify.with(|s| s.song)
        });
        assert_eq!(heard(&rx).track.as_deref(), Some("track-2"));
        // No id at all: the title tells.
        spotify.move_to(Song {
            id: None,
            ..song("", "Three")
        });
        assert_eq!(heard(&rx).track, None);
        // The signal names `Metadata` and leaves its value to be read.
        spotify.move_to_invalidated(song("/4", "Four"));
        assert_eq!(heard(&rx).track.as_deref(), Some("/4"));
        silent(&rx);
    });
}

#[test]
fn a_player_with_no_song_has_none_to_move_from_or_to() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let (_watch, rx) = start(address);
        // The empty slot is no song, and a song after it follows nothing.
        spotify.move_to(Song {
            id: Some(Id::Path("/org/mpris/MediaPlayer2/TrackList/NoTrack")),
            ..song("", "")
        });
        spotify.move_to(Song {
            id: Some(Id::Str("")),
            ..song("", "")
        });
        spotify.move_to(song("/2", "Two"));
        silent(&rx);
        spotify.move_to(song("/3", "Three"));
        assert_eq!(heard(&rx).track.as_deref(), Some("/3"));
    });
}

#[test]
fn another_apps_player_is_not_told() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let vlc = Fake::new(address, VLC, "VLC media player", song("/9", "Nine"));
        let (_watch, rx) = start(address);
        vlc.move_to(song("/10", "Ten"));
        spotify.move_to(song("/2", "Two"));
        let told = heard(&rx);
        assert_eq!(told.player.name, SPOTIFY);
        silent(&rx);
        // VLC's song is not read for it, nor looked for again at once.
        vlc.move_to(song("/11", "Eleven"));
        silent(&rx);
    });
}

#[test]
fn a_player_first_seen_later_only_records_its_song() {
    with_bus(|address| {
        let (_watch, rx) = start(address);
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        spotify.announce();
        silent(&rx);
        spotify.move_to(song("/2", "Two"));
        assert_eq!(heard(&rx).track.as_deref(), Some("/2"));
    });
}

#[test]
fn a_player_that_quit_and_came_back_has_no_song_to_compare() {
    with_bus(|address| {
        let first = Fake::new(address, SPOTIFY, "Spotify", one());
        let (_watch, rx) = start(address);
        first.move_to(song("/2", "Two"));
        assert_eq!(heard(&rx).track.as_deref(), Some("/2"));
        let owner = first.me();
        drop(first);
        let again = Fake::new(address, SPOTIFY, "Spotify", song("/5", "Five"));
        assert_ne!(again.me(), owner);
        again.announce();
        silent(&rx);
        again.move_to(song("/6", "Six"));
        let told = heard(&rx);
        assert_eq!(told.player.owner, again.me());
    });
}

fn unique_names(address: &str) -> usize {
    let probe = zbus::blocking::connection::Builder::address(address)
        .unwrap()
        .build()
        .unwrap();
    let names = DBusProxy::new(&probe).unwrap().list_names().unwrap();
    names.iter().filter(|n| n.starts_with(':')).count()
}

/// A watch that hears nothing blocks in the read of its connection until the connection ends:
/// dropping the guard is what ends it.
#[test]
fn the_thread_ends_within_a_second_of_the_drop() {
    with_bus(|address| {
        let _spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let (watching, rx) = start(address);
        silent(&rx);
        let at = Instant::now();
        drop(watching);
        // The callback goes with the thread, so its sender drops when the thread is done.
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Err(RecvTimeoutError::Disconnected),
            "the thread did not end"
        );
        assert!(at.elapsed() < Duration::from_secs(1));
    });
}

#[test]
fn a_share_tracked_and_untracked_many_times_leaves_nothing_behind() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", one());
        let baseline = unique_names(address);
        for n in 0..40_u8 {
            let (watching, rx) = start(address);
            // Some are dropped idle, some after a move was told, some with one in flight.
            match n % 3 {
                0 => {}
                1 => {
                    spotify.move_to(song(format!("/m{n}").leak(), "Next"));
                    heard(&rx);
                }
                _ => spotify.move_to(song(format!("/m{n}").leak(), "Next")),
            }
            drop(watching);
            // A move in flight may still be told. Then the thread ends.
            let at = Instant::now();
            while rx.recv_timeout(Duration::from_secs(1)).is_ok() {}
            assert_eq!(
                rx.try_recv(),
                Err(TryRecvError::Disconnected),
                "round {n}: the thread did not end"
            );
            assert!(at.elapsed() < Duration::from_secs(1), "round {n}");
        }
        // The bus has dropped every connection of the watches.
        let until = Instant::now() + Duration::from_secs(2);
        while unique_names(address) != baseline && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(unique_names(address), baseline);
    });
}

fn playing_at(song: Song, position_us: Option<i64>, can_seek: bool) -> impl FnOnce(&mut State) {
    move |s| {
        s.song = song;
        s.position_us = position_us;
        s.can_seek = can_seek;
    }
}

/// The share's players, and what `start` says of `fake`, as the watch tells it.
fn start_of(fake: &Fake, name: &str, track: Option<&str>) -> SongStart {
    SongStart {
        player: PlayerRef {
            name: name.into(),
            owner: fake.me(),
        },
        track: track.map(str::to_owned),
    }
}

fn ours(address: &str) -> (ZBus, Vec<PlayerRef>) {
    let bus = ZBus::at(address).unwrap();
    let all = bus.players().unwrap();
    let ours = names(&all, "Spotify").unwrap();
    (bus, ours)
}

#[test]
fn a_player_at_its_start_is_paused_and_put_back() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        // mpv's position right at the signal is before the song.
        spotify.with(playing_at(song("/2", "Two"), Some(-190_000), true));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        let result = pause_at_start_on(&bus, &ours, &start).unwrap();
        assert_eq!(
            result,
            PauseResult::Paused(crate::control::Paused {
                players: vec![start.player.clone()]
            })
        );
        assert_eq!(spotify.status(), "Paused");
        assert_eq!(spotify.seeks(), [("/2".to_owned(), 0)]);
    });
}

#[test]
fn a_song_just_inside_three_seconds_is_at_its_start_and_just_past_it_is_not() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        // 3000 ms and some, in microseconds, is still the start.
        spotify.with(|s| s.position_us = Some(3_000_999));
        assert!(matches!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Paused(_)
        ));
        spotify.with(|s| {
            s.status = "Playing";
            s.position_us = Some(3_001_000);
        });
        assert_eq!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::NotPlaying
        );
        assert_eq!(spotify.status(), "Playing");
        assert_eq!(spotify.seeks().len(), 1);
    });
}

#[test]
fn a_player_that_cannot_seek_is_paused_where_it_is() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        spotify.with(playing_at(song("/2", "Two"), Some(120_000), false));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        assert!(matches!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Paused(_)
        ));
        assert_eq!(spotify.status(), "Paused");
        assert!(spotify.seeks().is_empty());
    });
}

#[test]
fn a_player_that_does_not_say_where_it_stands_is_paused_and_not_moved() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        spotify.with(playing_at(song("/2", "Two"), None, true));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        assert!(matches!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Paused(_)
        ));
        assert_eq!(spotify.status(), "Paused");
        assert!(spotify.seeks().is_empty());
    });
}

#[test]
fn a_song_past_three_seconds_is_left_alone() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        spotify.with(playing_at(song("/2", "Two"), Some(3_500_000), true));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        assert_eq!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::NotPlaying
        );
        assert_eq!(spotify.status(), "Playing");
        assert!(spotify.seeks().is_empty());
    });
}

#[test]
fn a_stale_song_changes_nothing() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/3", "Three"));
        spotify.with(playing_at(song("/3", "Three"), Some(-100_000), true));
        let (bus, ours) = ours(address);
        // The watch told "/2", and the player has moved on since.
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        assert_eq!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::NotPlaying
        );
        assert_eq!(spotify.status(), "Playing");
        assert!(spotify.seeks().is_empty());
        // A start that names no id is judged by the position alone.
        let start = start_of(&spotify, SPOTIFY, None);
        assert!(matches!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Paused(_)
        ));
    });
}

#[test]
fn a_player_that_does_not_play_is_left_alone() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        spotify.with(|s| {
            s.status = "Paused";
            s.position_us = Some(-190_000);
        });
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("/2"));
        assert_eq!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::NotPlaying
        );
        assert!(spotify.seeks().is_empty());
    });
}

#[test]
fn a_player_of_another_app_is_unable_and_untouched() {
    with_bus(|address| {
        let spotify = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        let vlc = Fake::new(address, VLC, "VLC media player", song("/1", "Vlc"));
        vlc.with(playing_at(song("/1", "Vlc"), Some(-100_000), true));
        let (bus, ours) = ours(address);
        let start = start_of(&vlc, VLC, Some("/1"));
        assert_eq!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Unable
        );
        assert_eq!((vlc.status(), vlc.seeks()), ("Playing", vec![]));
        assert_eq!(spotify.status(), "Playing");
        // A player that quit and came back is not the one the watch told.
        let mut gone = start_of(&spotify, SPOTIFY, Some("/2"));
        gone.player.owner = ":9.99".into();
        assert_eq!(
            pause_at_start_on(&bus, &ours, &gone).unwrap(),
            PauseResult::Unable
        );
    });
}

#[test]
fn every_player_of_the_share_is_paused_and_only_the_one_that_moved_is_put_back() {
    with_bus(|address| {
        let moved = Fake::new(address, SPOTIFY, "Spotify", song("/2", "Two"));
        let other = Fake::new(
            address,
            "org.mpris.MediaPlayer2.spotify2",
            "Spotify",
            song("/7", "Seven"),
        );
        let vlc = Fake::new(address, VLC, "VLC media player", song("/1", "Vlc"));
        moved.with(playing_at(song("/2", "Two"), Some(-100_000), true));
        let (bus, ours) = ours(address);
        assert_eq!(ours.len(), 2);
        let start = start_of(&moved, SPOTIFY, Some("/2"));
        let PauseResult::Paused(paused) = pause_at_start_on(&bus, &ours, &start).unwrap() else {
            panic!("not paused");
        };
        assert_eq!(paused.players.len(), 2);
        assert_eq!((moved.status(), other.status()), ("Paused", "Paused"));
        assert_eq!(vlc.status(), "Playing");
        assert_eq!(moved.seeks(), [("/2".to_owned(), 0)]);
        assert!(other.seeks().is_empty());
    });
}

#[test]
fn a_seek_the_player_refuses_still_returns_the_pause() {
    with_bus(|address| {
        // An id that is no object path cannot be sought to.
        let odd = Song {
            id: Some(Id::Str("spotify:track:2")),
            ..song("", "Two")
        };
        let spotify = Fake::new(address, SPOTIFY, "Spotify", odd);
        spotify.with(|s| s.position_us = Some(-100_000));
        let (bus, ours) = ours(address);
        let start = start_of(&spotify, SPOTIFY, Some("spotify:track:2"));
        assert!(matches!(
            pause_at_start_on(&bus, &ours, &start).unwrap(),
            PauseResult::Paused(_)
        ));
        assert_eq!(spotify.status(), "Paused");
        assert!(spotify.seeks().is_empty());
    });
}
