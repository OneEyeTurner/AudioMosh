//! Linux: the share's MPRIS players on the session bus, matched to the share as the hand-off
//! matches them.

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Value};

use super::{Found, Meta, PlayingError, Target, found};
use crate::control::ControlError;
use crate::control::linux::matched;
use crate::control::linux::mpris::{Bus, Status, ZBus};
use crate::control::players::PlayerInfo;

fn backend(e: ControlError) -> PlayingError {
    PlayingError::Backend(e.to_string())
}

pub fn read(target: &Target) -> Result<Option<Found>, PlayingError> {
    let bus = ZBus::session().map_err(backend)?;
    let all = bus.players().map_err(backend)?;
    let ours = matched(&all, target).map_err(backend)?;
    Ok(now_playing(&bus, &ours))
}

/// MPRIS players hand art over by URL, never as bytes.
pub fn script_art(_bundle: &str) -> Result<Vec<u8>, PlayingError> {
    Err(PlayingError::Unsupported)
}

/// The song of the first of `players`, by bus name, that plays and names a title.
fn now_playing(bus: &ZBus, players: &[&PlayerInfo]) -> Option<Found> {
    let mut players = players.to_vec();
    players.sort_by(|a, b| a.name.cmp(&b.name));
    players
        .iter()
        .filter(|p| bus.status(&p.name) == Some(Status::Playing))
        .find_map(|p| found(meta(&bus.metadata(&p.name)?)))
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
    use crate::playing::ArtRef;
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
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            let title = self.0.lock().unwrap().title;
            song(title, &["Ann", "Bo"], "file:///tmp/mosh%20art.png")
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
            let a = Arc::new(Mutex::new(State {
                status: "Playing",
                title: "One",
            }));
            let b = Arc::new(Mutex::new(State {
                status: "Playing",
                title: "Not shared",
            }));
            let _a = serve(&address, "org.mpris.MediaPlayer2.mosh_a", &a);
            let _b = serve(&address, "org.mpris.MediaPlayer2.mosh_b", &b);
            let bus = ZBus::at(&address).unwrap();
            let all = bus.players().unwrap();
            let shared: Vec<&PlayerInfo> = all.iter().filter(|p| p.name.ends_with("_a")).collect();
            assert_eq!(shared.len(), 1, "{all:?}");

            let read = || now_playing(&bus, &shared);
            assert_eq!(
                read(),
                Some(Found {
                    title: "One".into(),
                    artist: "Ann, Bo".into(),
                    art: Some(ArtRef::File("/tmp/mosh art.png".into())),
                })
            );
            a.lock().unwrap().title = "Two";
            assert_eq!(read().unwrap().title, "Two", "a track change");
            // A paused shared player shows nothing, and the unshared one that plays never shows.
            a.lock().unwrap().status = "Paused";
            assert_eq!(read(), None);
            // With both, the first by bus name wins.
            a.lock().unwrap().status = "Playing";
            let both: Vec<&PlayerInfo> = all.iter().collect();
            assert_eq!(now_playing(&bus, &both).unwrap().title, "Two");
        });
    }
}
