//! Linux: the share's MPRIS players on the session bus, matched to the share as the hand-off
//! matches them.

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Value};

use super::{
    Answer, Meta, Now, PlayingError, Target, Timeline, first_playing, found, shows_paused,
};
use crate::control::ControlError;
use crate::control::linux::matched;
use crate::control::linux::mpris::{Bus, Late, ZBus};
use crate::control::players::PlayerInfo;

fn backend(e: ControlError) -> PlayingError {
    PlayingError::Backend(e.to_string())
}

pub fn read(target: &Target) -> Result<Option<Now>, PlayingError> {
    let bus = ZBus::session().map_err(backend)?;
    let all = bus.players().map_err(backend)?;
    let ours = matched(&all, target).map_err(backend)?;
    now_playing(&bus, &ours, shows_paused(target))
}

/// MPRIS players hand art over by URL, never as bytes.
pub fn script_art(_bundle: &str) -> Result<Vec<u8>, PlayingError> {
    Err(PlayingError::Unsupported)
}

/// The song of the first of `players`, by bus name, that plays and names a title, else of the
/// first that holds one paused, when `paused_shows`. When none plays, an error if one did not
/// answer in time or every one failed, as [`first_playing`] says.
fn now_playing(
    bus: &ZBus,
    players: &[&PlayerInfo],
    paused_shows: bool,
) -> Result<Option<Now>, PlayingError> {
    let mut players = players.to_vec();
    players.sort_by(|a, b| a.name.cmp(&b.name));
    first_playing(players.iter().map(|p| ask(bus, &p.name, paused_shows)))
}

/// A playing player's song and timeline, or a paused one's when `paused_shows`. MPRIS has three
/// states:
/// `Playing`, `Paused` and `Stopped`, which shows nothing, and so does anything else a player
/// says. A paused player keeps its track's metadata; one with no track names no title. A paused
/// player that does not show is quiet, unasked for its metadata.
fn ask(bus: &ZBus, name: &str, paused_shows: bool) -> Answer {
    let paused = match bus.player_property::<String>(name, "PlaybackStatus") {
        Err(Late) => return Answer::Late,
        Ok(Err(e)) => return Answer::Failed(e),
        Ok(Ok(status)) => match status.as_str() {
            "Playing" => false,
            "Paused" if paused_shows => true,
            _ => return Answer::Quiet,
        },
    };
    match bus.player_property::<HashMap<String, OwnedValue>>(name, "Metadata") {
        Err(Late) => Answer::Late,
        Ok(Err(e)) => Answer::Failed(e),
        Ok(Ok(m)) => match found(meta(&m), paused) {
            Some(song) => Answer::Song(Now {
                song,
                timeline: timeline(bus, name, &m),
            }),
            None => Answer::Quiet,
        },
    }
}

/// Where the player stands in its track: `Position`, a property MPRIS never signals, so read
/// each time; `mpris:length` from the metadata; both in microseconds; and `Rate`, 1 when the
/// player names none. `None` when the player does not say, or says what [`Timeline::new`]
/// refuses. A late or failed answer costs only the timeline, never the song.
fn timeline(bus: &ZBus, name: &str, m: &HashMap<String, OwnedValue>) -> Option<Timeline> {
    let length_us = m.get("mpris:length").and_then(|v| number(v))?;
    let number_of = |property| match bus.player_property::<OwnedValue>(name, property) {
        Ok(Ok(v)) => number(&v),
        _ => None,
    };
    let position_us = number_of("Position")?;
    let rate = number_of("Rate").unwrap_or(1.0);
    Timeline::new(position_us / 1_000.0, length_us / 1_000.0, rate)
}

/// A number of any of the kinds players send where MPRIS wants an `x` or a `d`.
fn number(v: &Value) -> Option<f64> {
    match unwrap(v) {
        Value::I64(n) => Some(*n as f64),
        Value::U64(n) => Some(*n as f64),
        Value::I32(n) => Some(f64::from(*n)),
        Value::U32(n) => Some(f64::from(*n)),
        Value::F64(n) => Some(*n),
        _ => None,
    }
}

/// A value, out of the variant some players wrap it in.
fn unwrap<'v>(v: &'v Value<'v>) -> &'v Value<'v> {
    match v {
        Value::Value(inner) => inner,
        v => v,
    }
}

fn text(v: &Value) -> Option<String> {
    match unwrap(v) {
        Value::Str(s) => Some(s.as_str().to_owned()),
        _ => None,
    }
}

/// A list of strings, or one string from a player that sends one where MPRIS wants a list.
fn texts(v: &Value) -> Vec<String> {
    match unwrap(v) {
        Value::Array(a) => a.iter().filter_map(text).collect(),
        v => text(v).into_iter().collect(),
    }
}

fn meta(m: &HashMap<String, OwnedValue>) -> Meta {
    Meta {
        title: m.get("xesam:title").and_then(|v| text(v)),
        artists: m.get("xesam:artist").map(|v| texts(v)).unwrap_or_default(),
        art_url: m.get("mpris:artUrl").and_then(|v| text(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::linux::mpris::PATH;
    use crate::control::linux::testbus::{daemon, on_thread};
    use crate::playing::{ArtRef, Found};
    use std::sync::{Arc, Mutex};

    fn owned(v: Value) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }

    fn song(title: &str, artists: &[&str], art: &str) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        m.insert("xesam:title".into(), owned(Value::from(title)));
        m.insert("xesam:artist".into(), owned(Value::from(artists.to_vec())));
        m.insert("mpris:artUrl".into(), owned(Value::from(art)));
        m.insert("mpris:length".into(), owned(Value::from(180_000_000_i64)));
        m
    }

    #[test]
    fn metadata_reads_title_artists_and_art() {
        let m = meta(&song("Song", &["Ann", "Bo"], "https://i.scdn.co/image/ab"));
        assert_eq!(m.title.as_deref(), Some("Song"));
        assert_eq!(m.artists, ["Ann", "Bo"]);
        assert_eq!(m.art_url.as_deref(), Some("https://i.scdn.co/image/ab"));
    }

    #[test]
    fn numbers_read_in_every_kind_players_send() {
        assert_eq!(number(&Value::from(180_000_000_i64)), Some(180_000_000.0));
        assert_eq!(number(&Value::from(180_000_000_u64)), Some(180_000_000.0));
        assert_eq!(number(&Value::from(7_u32)), Some(7.0));
        assert_eq!(number(&Value::from(-7_i32)), Some(-7.0));
        assert_eq!(number(&Value::from(1.5_f64)), Some(1.5));
        assert_eq!(
            number(&Value::Value(Box::new(Value::from(3_i64)))),
            Some(3.0)
        );
        assert_eq!(number(&Value::from("180000000")), None);
    }

    #[test]
    fn metadata_that_bends_the_spec_still_reads() {
        let mut m = HashMap::new();
        // One string for the artist, and a title wrapped in a variant.
        m.insert("xesam:artist".into(), owned(Value::from("Ann")));
        m.insert(
            "xesam:title".into(),
            owned(Value::Value(Box::new(Value::from("Song")))),
        );
        m.insert("mpris:artUrl".into(), owned(Value::from(7_u32)));
        let m = meta(&m);
        assert_eq!(
            (m.title.as_deref(), m.artists.as_slice(), m.art_url),
            (Some("Song"), &["Ann".to_owned()][..], None)
        );
        assert_eq!(meta(&HashMap::new()), Meta::default());
    }

    struct State {
        status: &'static str,
        title: &'static str,
        position_us: i64,
        /// `None` for a player that has no `Rate`.
        rate: Option<f64>,
        /// `false` for a player whose metadata names no `mpris:length`.
        length: bool,
    }

    fn state(status: &'static str, title: &'static str) -> State {
        State {
            status,
            title,
            position_us: 72_000_000,
            rate: None,
            length: true,
        }
    }

    struct Root;

    #[zbus::interface(name = "org.mpris.MediaPlayer2")]
    impl Root {
        #[zbus(property)]
        fn identity(&self) -> String {
            "Mosh Test Player".into()
        }
    }

    struct Player(Arc<Mutex<State>>);

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Player {
        #[zbus(property)]
        fn playback_status(&self) -> String {
            self.0.lock().unwrap().status.into()
        }
        #[zbus(property)]
        fn position(&self) -> i64 {
            self.0.lock().unwrap().position_us
        }
        #[zbus(property)]
        fn rate(&self) -> zbus::fdo::Result<f64> {
            let rate = self.0.lock().unwrap().rate;
            rate.ok_or_else(|| zbus::fdo::Error::NotSupported("no rate".into()))
        }
        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            let title = self.0.lock().unwrap().title;
            if title.is_empty() {
                // No track loaded: Spotify and others send only a track id.
                let mut m = HashMap::new();
                let none = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
                let id = zbus::zvariant::ObjectPath::try_from(none).unwrap();
                m.insert("mpris:trackid".into(), owned(Value::from(id)));
                return m;
            }
            let mut m = song(title, &["Ann", "Bo"], "file:///tmp/mosh%20art.png");
            if !self.0.lock().unwrap().length {
                m.remove("mpris:length");
            }
            m
        }
    }

    fn serve(address: &str, name: &str, state: &Arc<Mutex<State>>) -> zbus::blocking::Connection {
        zbus::blocking::connection::Builder::address(address)
            .unwrap()
            .name(name.to_owned())
            .unwrap()
            .serve_at(PATH, Root)
            .unwrap()
            .serve_at(PATH, Player(state.clone()))
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn reads_the_song_of_a_player_on_a_private_bus() {
        let Some(daemon) = daemon() else {
            return;
        };
        let address = daemon.address.clone();
        on_thread(move || {
            let a = Arc::new(Mutex::new(state("Playing", "One")));
            let b = Arc::new(Mutex::new(state("Playing", "Not shared")));
            let _a = serve(&address, "org.mpris.MediaPlayer2.mosh_a", &a);
            let _b = serve(&address, "org.mpris.MediaPlayer2.mosh_b", &b);
            let bus = ZBus::at(&address).unwrap();
            let all = bus.players().unwrap();
            let shared: Vec<&PlayerInfo> = all.iter().filter(|p| p.name.ends_with("_a")).collect();
            assert_eq!(shared.len(), 1, "{all:?}");

            let read = || now_playing(&bus, &shared, true).unwrap().map(|n| n.song);
            let one = Found {
                title: "One".into(),
                artist: "Ann, Bo".into(),
                art: Some(ArtRef::File("/tmp/mosh art.png".into())),
                paused: false,
            };
            assert_eq!(read(), Some(one.clone()));
            // Where it stands: 72 s into 180 s, at its own speed when it names no rate.
            let timeline = || now_playing(&bus, &shared, true).unwrap().unwrap().timeline;
            let at = |position_ms, rate| Timeline {
                position_ms,
                length_ms: 180_000,
                rate,
            };
            assert_eq!(timeline(), Some(at(72_000, 1.0)));
            a.lock().unwrap().position_us = 90_500_000;
            a.lock().unwrap().rate = Some(1.5);
            assert_eq!(timeline(), Some(at(90_500, 1.5)), "Position is read anew");
            // A rate of 0, as some players say while paused, is the player's own speed, and a
            // rate it cannot play at costs the timeline, never the song.
            a.lock().unwrap().rate = Some(0.0);
            assert_eq!(timeline(), Some(at(90_500, 1.0)));
            a.lock().unwrap().rate = Some(-1.0);
            assert_eq!(timeline(), None);
            assert_eq!(read(), Some(one.clone()));
            a.lock().unwrap().rate = None;
            // Paused, the shared player shows its song, marked paused, and the unshared one that
            // plays never takes its place. A share of everything shows no paused song.
            a.lock().unwrap().status = "Paused";
            let held = Found {
                paused: true,
                ..one.clone()
            };
            assert_eq!(read(), Some(held));
            assert_eq!(now_playing(&bus, &shared, false).unwrap(), None);
            // Play brings back the same song, playing.
            a.lock().unwrap().status = "Playing";
            assert_eq!(read(), Some(one));
            a.lock().unwrap().title = "Two";
            assert_eq!(read().unwrap().title, "Two", "a track change");
            // Stopped, or paused with no track loaded, shows nothing.
            a.lock().unwrap().status = "Stopped";
            assert_eq!(read(), None);
            *a.lock().unwrap() = state("Paused", "");
            assert_eq!(read(), None);
            // Both shared: a playing player beats a paused one, whatever the order of their bus
            // names, and with both playing the first by bus name wins.
            let both: Vec<&PlayerInfo> = all.iter().collect();
            *a.lock().unwrap() = state("Paused", "Two");
            assert_eq!(
                now_playing(&bus, &both, true).unwrap().unwrap().song.title,
                "Not shared"
            );
            b.lock().unwrap().status = "Paused";
            let first = now_playing(&bus, &both, true).unwrap().unwrap().song;
            assert_eq!((first.title.as_str(), first.paused), ("Two", true));
            a.lock().unwrap().status = "Playing";
            b.lock().unwrap().status = "Playing";
            assert_eq!(
                now_playing(&bus, &both, true).unwrap().unwrap().song.title,
                "Two"
            );
        });
    }

    /// An Electron app such as Cider can own two players: its own, and Chromium's, whose bus name
    /// sorts first and which names no length when the page sets no position state. Both play the
    /// same song, and the one that says where it stands gives the timeline.
    #[test]
    fn of_two_players_with_one_song_the_timed_one_gives_the_timeline() {
        let Some(daemon) = daemon() else {
            return;
        };
        let address = daemon.address.clone();
        on_thread(move || {
            let chromium = Arc::new(Mutex::new(State {
                length: false,
                ..state("Playing", "One")
            }));
            let cider = Arc::new(Mutex::new(state("Playing", "One")));
            let _c = serve(
                &address,
                "org.mpris.MediaPlayer2.chromium.instance42",
                &chromium,
            );
            let _d = serve(&address, "org.mpris.MediaPlayer2.cider", &cider);
            let bus = ZBus::at(&address).unwrap();
            let all = bus.players().unwrap();
            let both: Vec<&PlayerInfo> = all.iter().collect();
            assert_eq!(both.len(), 2, "{all:?}");
            let now = now_playing(&bus, &both, true).unwrap().unwrap();
            assert_eq!(now.song.title, "One");
            assert_eq!(
                now.timeline,
                Some(Timeline {
                    position_ms: 72_000,
                    length_ms: 180_000,
                    rate: 1.0
                })
            );
        });
    }

    /// A player that never answers, or answers every property with an error, or says it is
    /// paused and never says what it holds.
    enum Odd {
        Late,
        Refusing,
        PausedLate,
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Odd {
        #[zbus(property)]
        async fn playback_status(&self) -> zbus::fdo::Result<String> {
            match self {
                Odd::Late => std::future::pending().await,
                Odd::Refusing => Err(zbus::fdo::Error::Failed("no".into())),
                Odd::PausedLate => Ok("Paused".into()),
            }
        }
        #[zbus(property)]
        async fn metadata(&self) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
            match self {
                Odd::Refusing => Err(zbus::fdo::Error::Failed("no".into())),
                Odd::Late | Odd::PausedLate => std::future::pending().await,
            }
        }
    }

    fn serve_odd(address: &str, name: &str, odd: Odd) -> zbus::blocking::Connection {
        zbus::blocking::connection::Builder::address(address)
            .unwrap()
            .name(name.to_owned())
            .unwrap()
            .serve_at(PATH, odd)
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn a_player_that_does_not_answer_keeps_the_song_that_shows() {
        let Some(daemon) = daemon() else {
            return;
        };
        let address = daemon.address.clone();
        on_thread(move || {
            let a = Arc::new(Mutex::new(state("Paused", "One")));
            let _a = serve(&address, "org.mpris.MediaPlayer2.mosh_a", &a);
            let _l = serve_odd(&address, "org.mpris.MediaPlayer2.mosh_l", Odd::Late);
            let _r = serve_odd(&address, "org.mpris.MediaPlayer2.mosh_r", Odd::Refusing);
            let _p = serve_odd(&address, "org.mpris.MediaPlayer2.mosh_p", Odd::PausedLate);
            let bus = ZBus::at(&address).unwrap();
            let all = bus.players().unwrap();
            let these = |ends: &[&str]| -> Vec<&PlayerInfo> {
                all.iter()
                    .filter(|p| ends.iter().any(|e| p.name.ends_with(e)))
                    .collect()
            };

            // A late player fails the read unless another one plays, even beside a paused one:
            // the late one may be the one that plays.
            assert!(now_playing(&bus, &these(&["_a", "_l"]), true).is_err());
            // Only failing players fail it too, but one that answered clears it, or shows its
            // paused song.
            assert!(now_playing(&bus, &these(&["_r"]), true).is_err());
            let held = now_playing(&bus, &these(&["_a", "_r"]), true)
                .unwrap()
                .unwrap();
            assert!(held.song.paused);
            // A share of everything never asks a paused player what it holds, so one that hangs
            // there clears the song like any player that does not play.
            assert!(now_playing(&bus, &these(&["_p"]), true).is_err());
            assert_eq!(now_playing(&bus, &these(&["_p"]), false).unwrap(), None);
            a.lock().unwrap().status = "Stopped";
            assert_eq!(
                now_playing(&bus, &these(&["_a", "_r"]), true).unwrap(),
                None
            );
            a.lock().unwrap().status = "Playing";
            let song = now_playing(&bus, &these(&["_a", "_l", "_r"]), true).unwrap();
            assert_eq!(song.unwrap().song.title, "One");
        });
    }
}
