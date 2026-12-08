//! "Show what's playing" in the app: the songs the room shows, and the switch on each of this
//! member's shares. See `docs/design/now-playing.md`.
//!
//! Every song came from a peer. Its text is drawn isolated, like every peer string, and its art
//! reaches the webview only after [`art::reencode`] decoded it as a small JPEG and encoded it
//! again here, as a `data:` URL. No song carries a URL or a path, so the webview never loads
//! anything a peer named.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mosh_core::ids::{SourceId, StreamKey};
use mosh_core::playing::{Playing, Shown};
use mosh_core::wire::MAX_SOURCES_PER_MEMBER;
use mosh_engine::Session;
use mosh_engine::playing::{System, Watcher, art};
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn, spawn_blocking};
use tauri::{AppHandle, Emitter, State};

use crate::commands::{AppState, Res, current_watcher};

/// What one share in the room plays, for the stage card.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SongView {
    pub member: u8,
    pub source: u8,
    pub title: String,
    /// Empty when the player names no artist.
    pub artist: String,
    /// A `data:image/jpeg;base64,` URL of art this app encoded, or `None`.
    pub art: Option<String>,
    /// The sharer's player holds the song paused.
    pub paused: bool,
}

/// One of this member's shares and its switch, for a reloaded UI.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct ShowView {
    pub source: u8,
    pub show: bool,
}

/// The watcher for a room the app just entered. It reads nothing until a share is tracked.
pub fn start(session: &Session) -> Arc<Watcher> {
    Arc::new(Watcher::new(Arc::new(System), session.announce_playing()))
}

/// The switches of this member's tracked shares, by source.
pub fn status(watcher: &Watcher) -> Vec<ShowView> {
    (0..MAX_SOURCES_PER_MEMBER as u8)
        .filter_map(|s| {
            watcher
                .show(SourceId(s))
                .map(|show| ShowView { source: s, show })
        })
        .collect()
}

/// A song as the webview sees it, with its art as `art_url` made it.
fn song_view(key: StreamKey, p: &Playing, art: Option<String>) -> SongView {
    SongView {
        member: key.member.0,
        source: key.source.0,
        title: p.title.clone(),
        artist: p.artist.clone(),
        art,
        paused: p.paused,
    }
}

/// The song's art as a `data:` URL. Art that does not decode as a small JPEG is left out.
fn art_url(p: &Playing) -> Option<String> {
    p.art
        .as_ref()
        .and_then(art::reencode)
        .map(|a| format!("data:image/jpeg;base64,{}", STANDARD.encode(&a.0)))
}

/// Builds the views for `shown`, encoding art only for songs that changed since `cache`.
pub(crate) struct Views {
    cache: BTreeMap<StreamKey, (Arc<Playing>, SongView)>,
}

impl Views {
    pub(crate) fn new() -> Self {
        Views {
            cache: BTreeMap::new(),
        }
    }

    pub(crate) fn update(&mut self, shown: &Shown) -> Vec<SongView> {
        self.cache.retain(|k, _| shown.contains_key(k));
        for (k, p) in shown {
            let art = match self.cache.get(k) {
                Some((old, _)) if Arc::ptr_eq(old, p) => continue,
                // A flip between paused and playing keeps the same art: no decode, and the page
                // gets the same URL, so its image does not reload.
                Some((old, view)) if old.art == p.art => view.art.clone(),
                _ => art_url(p),
            };
            self.cache.insert(*k, (p.clone(), song_view(*k, p, art)));
        }
        self.cache.values().map(|(_, v)| v.clone()).collect()
    }
}

/// Every song in `shown`, for a page that reloaded.
pub async fn current(shown: Shown) -> Vec<SongView> {
    spawn_blocking(move || Views::new().update(&shown))
        .await
        .unwrap_or_default()
}

/// The least time between two `room://playing` events. Each carries every song, so a host that
/// sends songs as fast as it can still reaches the page a few times a second, with the newest.
const EMIT_GAP: Duration = Duration::from_millis(250);

/// Sends the room's songs to the UI as `room://playing` each time they change.
pub fn forward(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    spawn(async move {
        let mut rx = session.room().playing();
        let mut views = Views::new();
        loop {
            let shown = rx.borrow_and_update().clone();
            // Decoding art takes a moment, so it stays off the async threads.
            let done = spawn_blocking(move || {
                let songs = views.update(&shown);
                (views, songs)
            })
            .await;
            match done {
                Ok((back, songs)) => {
                    views = back;
                    let _ = app.emit("room://playing", songs);
                }
                // A decode that panicked costs the cache, not the updates after it.
                Err(_) => views = Views::new(),
            }
            tokio::time::sleep(EMIT_GAP).await;
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
}

/// Turns "Show what's playing" on or off for one of this member's live shares. Off clears the
/// song for the room at once.
#[tauri::command]
pub async fn set_show_playing(state: State<'_, AppState>, source: u8, show: bool) -> Res<()> {
    if usize::from(source) >= MAX_SOURCES_PER_MEMBER {
        return Err("No such source.".into());
    }
    let watcher = current_watcher(&state).await?;
    if !watcher.set_show(SourceId(source), show) {
        return Err("This share has no player to show.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::MemberIdx;
    use mosh_core::playing::Art;

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    fn jpeg(side: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(side, side, |x, y| image::Rgb([x as u8, y as u8, 90]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
            .encode_image(&img)
            .unwrap();
        out
    }

    fn song(title: &str, art: Option<Vec<u8>>) -> Arc<Playing> {
        Arc::new(Playing {
            title: title.into(),
            artist: "Mosh".into(),
            art: art.map(Art),
            paused: false,
        })
    }

    #[test]
    fn a_song_reaches_the_page_with_its_art_encoded_again() {
        let mut shown = Shown::new();
        shown.insert(key(1, 2), song("One", Some(jpeg(64))));
        shown.insert(key(0, 1), song("Two", None));
        let views = Views::new().update(&shown);
        assert_eq!(views.len(), 2);
        assert_eq!(
            (views[0].member, views[0].source, views[0].title.as_str()),
            (0, 1, "Two")
        );
        assert_eq!(views[0].art, None);
        let url = views[1].art.as_deref().unwrap();
        let b64 = url.strip_prefix("data:image/jpeg;base64,").unwrap();
        let bytes = STANDARD.decode(b64).unwrap();
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (64, 64));
        assert_eq!(views[1].artist, "Mosh");
    }

    #[test]
    fn art_that_is_not_a_small_jpeg_is_left_out() {
        let mut shown = Shown::new();
        // Passes the wire's marker check only if it were one; here it is not even a JPEG.
        shown.insert(
            key(0, 1),
            song("Png", Some(b"\x89PNG\r\n\x1a\nxxxx".to_vec())),
        );
        let views = Views::new().update(&shown);
        assert_eq!(views[0].art, None);
        assert_eq!(views[0].title, "Png");
    }

    #[test]
    fn only_songs_that_changed_are_encoded_again_and_gone_ones_drop() {
        let mut views = Views::new();
        let one = song("One", Some(jpeg(32)));
        let mut shown = Shown::new();
        shown.insert(key(0, 1), one.clone());
        shown.insert(key(2, 3), song("Two", None));
        views.update(&shown);
        let cached = |v: &Views, k| v.cache.get(&k).map(|(p, _)| p.clone());
        assert!(Arc::ptr_eq(&cached(&views, key(0, 1)).unwrap(), &one));
        shown.remove(&key(2, 3));
        shown.insert(key(0, 1), song("One again", None));
        let out = views.update(&shown);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "One again");
        assert!(cached(&views, key(2, 3)).is_none());
    }

    #[test]
    fn a_flip_between_paused_and_playing_keeps_the_art_it_made() {
        let mut views = Views::new();
        let one = song("One", Some(jpeg(32)));
        let mut shown = Shown::new();
        shown.insert(key(0, 1), one.clone());
        let first = views.update(&shown);
        assert!(!first[0].paused && first[0].art.is_some());
        // Mark the cached view, so a decode would show.
        views.cache.get_mut(&key(0, 1)).unwrap().1.art = Some("data:kept".into());
        let held = Arc::new(Playing {
            paused: true,
            ..(*one).clone()
        });
        shown.insert(key(0, 1), held);
        let out = views.update(&shown);
        assert!(out[0].paused);
        assert_eq!(out[0].title, "One");
        assert_eq!(
            out[0].art.as_deref(),
            Some("data:kept"),
            "not decoded again"
        );
        // New art is decoded again.
        shown.insert(key(0, 1), song("One", Some(jpeg(16))));
        let out = views.update(&shown);
        assert!(!out[0].paused);
        assert!(
            out[0]
                .art
                .as_deref()
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
    }

    #[test]
    fn the_page_gets_camel_case_fields() {
        let v = SongView {
            member: 1,
            source: 2,
            title: "T".into(),
            artist: String::new(),
            art: None,
            paused: true,
        };
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"member":1,"source":2,"title":"T","artist":"","art":null,"paused":true}"#
        );
    }
}
