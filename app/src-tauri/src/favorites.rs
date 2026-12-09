//! Songs this member favorited: one JSON file in the app's config folder, beside `settings.json`.
//! A favorite is a song's title and artist, the link a download came from when this machine
//! queued it, and when it was favorited. Nothing is written into audio files: they may be the
//! user's own, and a live share has none.
//!
//! The file is read entry by entry and field by field, with the limits below, so a bad entry
//! costs only itself. A file that is not a JSON object, or that held anything that did not read,
//! is kept beside it under a new name before anything is saved over it, and the UI says so once.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mosh_core::ids::MemberIdx;
use mosh_core::love::{self, Play};
use mosh_core::playing::{Shown, shows_text};
use mosh_core::room::RoomState;
use mosh_core::wire::text_key;
use mosh_engine::Room;
use mosh_engine::fetch::MediaUrl;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State};

use crate::commands::{AppState, Res};
use crate::settings::{backup_path, file_name, write};

/// The most favorites kept. A full list refuses a new one until the user removes one.
pub const MAX_FAVORITES: usize = 500;
/// The most bytes read from the file: 500 favorites with the longest title, artist and link take
/// about 2.6 MiB.
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Separates the parts of a key. A title or artist that passes the room's text rules holds no
/// control character, so a key never reads two ways.
const SEP: char = '\u{1f}';

/// One favorite song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Favorite {
    /// 1 to 128 characters that show something, as a song's title on the wire.
    pub title: String,
    /// Empty, or as `title`. A queued track has none.
    pub artist: String,
    /// The http or https link a download came from, without its fragment, when this machine
    /// queued it. It stays on this machine: the webview shows only its host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// When it was favorited, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

/// The title and artist as they compare: folded by [`text_key`], so case, extra spaces and
/// invisible characters never make a second favorite of the same song.
pub fn song_key(title: &str, artist: &str) -> String {
    format!("{}{SEP}{}", text_key(title), text_key(artist))
}

impl Favorite {
    /// The favorite's identity: the song, plus its link when it has one, by [`link_id`] so the
    /// key the webview holds never carries the link.
    pub fn key(&self) -> String {
        format!(
            "{}{SEP}{}",
            song_key(&self.title, &self.artist),
            self.url.as_deref().map(link_id).unwrap_or_default()
        )
    }

    /// Whether this favorite is the song `title` by `artist`, from `url` when this machine knows
    /// its link. Two links of the same title are two songs, but a song seen without its link, as
    /// a friend's queued download always is, matches a favorite with one. The personal library
    /// marks its entries with this, over [`Favorites::list`].
    pub fn matches(&self, title: &str, artist: &str, url: Option<&str>) -> bool {
        song_key(&self.title, &self.artist) == song_key(title, artist)
            && match (self.url.as_deref(), url) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }
}

fn artist_ok(a: &str) -> bool {
    a.is_empty() || shows_text(a)
}

/// The link as a favorite keeps it, if it is one AudioMosh could have fetched.
fn url_ok(u: &str) -> Option<String> {
    MediaUrl::parse(u)
        .ok()
        .map(|m| m.origin())
        .filter(|o| o == u)
}

/// A song the UI asks to favorite. The title and artist are what the stage card showed, which
/// came from a peer: they are checked like any peer text.
pub fn checked(title: &str, artist: &str, url: Option<String>, at_ms: u64) -> Res<Favorite> {
    let (title, artist) = (title.trim(), artist.trim());
    if !shows_text(title) {
        return Err("That song has no title AudioMosh can keep.".into());
    }
    if !artist_ok(artist) {
        return Err("That song's artist is not one AudioMosh can keep.".into());
    }
    Ok(Favorite {
        title: title.to_owned(),
        artist: artist.to_owned(),
        url: url.and_then(|u| url_ok(&u)),
        at_ms,
    })
}

/// One entry of the file, or None when its title does not read. Every other field that does not
/// read takes its default.
fn entry(v: &Value) -> Option<Favorite> {
    let obj = v.as_object()?;
    let text = |k: &str| obj.get(k).and_then(Value::as_str);
    let title = text("title").filter(|t| shows_text(t))?.to_owned();
    Some(Favorite {
        title,
        artist: text("artist")
            .filter(|a| artist_ok(a))
            .unwrap_or("")
            .to_owned(),
        url: text("url").and_then(url_ok),
        at_ms: obj.get("atMs").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// What a file held.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    /// The newest first, one per key, at most [`MAX_FAVORITES`].
    pub favorites: Vec<Favorite>,
    /// Entries that did not read, came twice, or went past the cap.
    pub left_out: usize,
}

/// Reads a favorites file. None when the text is not a JSON object at all.
pub fn parse(text: &str) -> Option<Parsed> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    Some(from_object(&obj))
}

fn from_object(obj: &Map<String, Value>) -> Parsed {
    let items = match obj.get("favorites") {
        Some(Value::Array(items)) => items.as_slice(),
        // A missing list is an empty one. Anything else under the name did not read.
        None => &[],
        Some(_) => {
            return Parsed {
                favorites: Vec::new(),
                left_out: 1,
            };
        }
    };
    let mut favorites: Vec<Favorite> = Vec::new();
    let mut keys = std::collections::HashSet::new();
    for f in items.iter().filter_map(entry) {
        if favorites.len() < MAX_FAVORITES && keys.insert(f.key()) {
            favorites.push(f);
        }
    }
    favorites.sort_by_key(|f| std::cmp::Reverse(f.at_ms));
    Parsed {
        left_out: items.len() - favorites.len(),
        favorites,
    }
}

#[derive(Serialize)]
struct File<'a> {
    favorites: &'a [Favorite],
}

/// The favorites in memory, and the file they are saved to.
pub struct Favorites {
    /// None when changes cannot be saved: no config folder, or a file that could not be read or
    /// kept aside, which saving would overwrite.
    path: Option<PathBuf>,
    list: Mutex<Vec<Favorite>>,
    /// What went wrong at load, for the UI to say once.
    notice: Mutex<Option<String>>,
}

/// The file's bytes, or why they could not be read. A missing file reads as `Ok(None)`.
fn read_capped(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

impl Favorites {
    /// Loads `path`. `now_secs` names the backup of a file that does not read in full.
    pub fn load(path: Option<PathBuf>, now_secs: u64) -> Self {
        let (path, list, notice) = match path {
            None => (
                None,
                Vec::new(),
                Some(
                    "AudioMosh found no folder for its favorites, so new ones last until it closes."
                        .to_owned(),
                ),
            ),
            Some(path) => Self::read(path, now_secs),
        };
        if let Some(n) = &notice {
            eprintln!("mosh: {n}");
        }
        Favorites {
            path,
            list: Mutex::new(list),
            notice: Mutex::new(notice),
        }
    }

    fn read(path: PathBuf, now_secs: u64) -> (Option<PathBuf>, Vec<Favorite>, Option<String>) {
        let bytes = match read_capped(&path) {
            Ok(None) => return (Some(path), Vec::new(), None),
            Ok(Some(b)) => b,
            Err(e) => {
                return (
                    None,
                    Vec::new(),
                    Some(format!(
                        "AudioMosh could not open its favorites file ({e}), so new favorites last only until it closes."
                    )),
                );
            }
        };
        let parsed = (bytes.len() as u64 <= MAX_FILE)
            .then(|| std::str::from_utf8(&bytes).ok())
            .flatten()
            .and_then(parse);
        let (list, whole) = match parsed {
            Some(Parsed {
                favorites,
                left_out: 0,
            }) => return (Some(path), favorites, None),
            Some(p) => (p.favorites, false),
            None => (Vec::new(), true),
        };
        // Saving would drop what did not read, so the file is kept aside first: moved when none
        // of it read, copied when some did. The copy is the bytes read, written and flushed like
        // the file, before what read is written over the file, so the next launch does not copy
        // it again.
        let backup = backup_path(&path, now_secs);
        let kept = if whole {
            std::fs::rename(&path, &backup)
        } else {
            crate::files::write_atomic(&backup, &bytes)
        };
        if kept.is_ok() && !whole {
            let _ = write(&path, &File { favorites: &list });
        }
        match kept {
            Ok(()) => {
                let what = if whole {
                    "could not read its favorites file"
                } else {
                    "could not read every favorite in its file"
                };
                (
                    Some(path),
                    list,
                    Some(format!(
                        "AudioMosh {what}. The old file was kept as {}.",
                        file_name(&backup)
                    )),
                )
            }
            Err(e) => (
                None,
                list,
                Some(format!(
                    "AudioMosh could not read its favorites file or keep a copy ({e}), so new favorites last only until it closes."
                )),
            ),
        }
    }

    pub fn list(&self) -> Vec<Favorite> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Favorite>> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves `next` in place of `list`, or leaves both as they were.
    fn save(&self, list: &mut Vec<Favorite>, next: Vec<Favorite>) -> Res<Vec<Favorite>> {
        if let Some(path) = &self.path {
            write(path, &File { favorites: &next })
                .map_err(|e| format!("AudioMosh could not save your favorites: {e}"))?;
        }
        *list = next;
        Ok(list.clone())
    }

    /// Adds `f` first. When a favorite already is that song, it stays as it is and nothing is
    /// added, as the heart, which shows full then, would have it.
    pub fn add(&self, f: Favorite) -> Res<Vec<Favorite>> {
        let mut list = self.lock();
        if list
            .iter()
            .any(|x| x.matches(&f.title, &f.artist, f.url.as_deref()))
        {
            return Ok(list.clone());
        }
        if list.len() >= MAX_FAVORITES {
            return Err(format!(
                "You have {MAX_FAVORITES} favorites. Remove one in Settings to add another."
            ));
        }
        let mut next = Vec::with_capacity(list.len() + 1);
        next.push(f);
        next.extend(list.iter().cloned());
        self.save(&mut list, next)
    }

    /// Removes every favorite whose key is in `keys`.
    pub fn remove(&self, keys: &[String]) -> Res<Vec<Favorite>> {
        let mut list = self.lock();
        let next: Vec<Favorite> = list
            .iter()
            .filter(|f| !keys.contains(&f.key()))
            .cloned()
            .collect();
        if next.len() == list.len() {
            return Ok(list.clone());
        }
        self.save(&mut list, next)
    }

    fn take_notice(&self) -> Option<String> {
        self.notice.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

pub const FILE: &str = "favorites.json";

/// Beside the identity key, so two instances that each set `MOSH_IDENTITY` keep their own.
pub fn path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(app.path().app_config_dir(), FILE)
}

/// A favorite as the UI sees it: no link, only the link's host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteView {
    /// Names the favorite to `remove_favorites`.
    key: String,
    title: String,
    artist: String,
    /// Whether it came from a link this machine queued.
    link: Option<LinkView>,
    at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    /// The link's host, to show where the song came from.
    host: String,
    /// The same for the same link and nothing else, for the heart: [`link_id`].
    id: String,
}

/// A short name for a link that the webview can compare without holding the link, whose query
/// can carry a token. FNV-1a over the link, so it is the same in every build.
pub fn link_id(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn link_view(url: &str) -> LinkView {
    LinkView {
        host: MediaUrl::parse(url)
            .map(|m| m.host().to_owned())
            .unwrap_or_default(),
        id: link_id(url),
    }
}

fn views(list: Vec<Favorite>) -> Vec<FavoriteView> {
    list.into_iter()
        .map(|f| FavoriteView {
            key: f.key(),
            link: f.url.as_deref().map(link_view),
            title: f.title,
            artist: f.artist,
            at_ms: f.at_ms,
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoritesView {
    favorites: Vec<FavoriteView>,
    /// What went wrong when the file loaded, once.
    notice: Option<String>,
}

#[tauri::command]
pub fn favorites(store: State<'_, Favorites>) -> FavoritesView {
    FavoritesView {
        favorites: views(store.list()),
        notice: store.take_notice(),
    }
}

/// The song on the stage card the user favorited. `entry` is the queue entry when the stage
/// plays a queued track: if this machine queued it from a link, the favorite keeps the link.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongIn {
    pub title: String,
    pub artist: String,
    pub entry: Option<u32>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Favorites the song on stage on this machine.
#[tauri::command]
pub async fn add_favorite(
    state: State<'_, AppState>,
    store: State<'_, Favorites>,
    song: SongIn,
) -> Res<Vec<FavoriteView>> {
    let session = crate::commands::current_session(&state).await.ok();
    let url = song.entry.and_then(|id| session.as_ref()?.entry_origin(id));
    let f = checked(&song.title, &song.artist, url, now_ms())?;
    let list = store.add(f).map(views)?;
    if let Some(session) = session {
        love_on_stage(session.room(), &song);
    }
    Ok(list)
}

/// Tells the owner of the song on stage, through the host, that this member favorited it, when
/// it is the song the UI favorited and another member's. Favoriting my own track only saves it
/// here. The host forwards one love per member and play, so favoriting again says nothing.
fn love_on_stage(room: &Room, song: &SongIn) {
    let state = room.state().borrow().clone();
    let play = names_play(&state, &room.playing().borrow(), room.me(), song);
    if let Some(play) = play {
        room.love(play);
    }
}

/// Tells the room whether the song on stage is one of this member's favorites, so every member
/// sees this member cheer for it: `song` is the stage song whose heart the UI shows full, or None.
/// The host keeps the flag for the play on stage only.
#[tauri::command]
pub async fn set_loves_current(state: State<'_, AppState>, song: Option<SongIn>) -> Res<()> {
    let Ok(session) = crate::commands::current_session(&state).await else {
        return Ok(());
    };
    let room = session.room();
    let play = song.and_then(|song| {
        let state = room.state().borrow().clone();
        stage_play_of(&state, &room.playing().borrow(), &song)
    });
    if room.love_current(play) {
        Ok(())
    } else {
        Err("the room is busy".into())
    }
}

/// The play on stage, when `song` is it and it is not `me`'s. See [`stage_play_of`].
fn names_play(state: &RoomState, shown: &Shown, me: MemberIdx, song: &SongIn) -> Option<Play> {
    let play = stage_play_of(state, shown, song)?;
    (love::owner(state, play) != Some(me)).then_some(play)
}

/// The play on stage, when `song` is it: the same queue entry, or a live song with the same
/// folded title and artist.
fn stage_play_of(state: &RoomState, shown: &Shown, song: &SongIn) -> Option<Play> {
    let on_stage = love::stage_song(state, shown);
    let play = love::current_play(state, on_stage)?;
    let same = match play {
        Play::Queued { entry } => song.entry == Some(entry),
        Play::Live { .. } => {
            song.entry.is_none()
                && on_stage.is_some_and(|p| {
                    text_key(&p.title) == text_key(&song.title)
                        && text_key(&p.artist) == text_key(&song.artist)
                })
        }
    };
    same.then_some(play)
}

/// Removes favorites by the keys `favorites` gave them.
#[tauri::command]
pub async fn remove_favorites(
    store: State<'_, Favorites>,
    keys: Vec<String>,
) -> Res<Vec<FavoriteView>> {
    if keys.len() > MAX_FAVORITES {
        return Err("Too many favorites at once.".into());
    }
    store.remove(&keys).map(views)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use mosh_core::ids::{PeerAddr, PeerId, SourceId, StreamKey};
    use mosh_core::playing::Playing;
    use mosh_core::room::{Intent, ModeKind, SourceInfo, SourceKind, apply, join};

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(test: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("mosh-favorites-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn fav(title: &str, artist: &str, url: Option<&str>, at_ms: u64) -> Favorite {
        Favorite {
            title: title.into(),
            artist: artist.into(),
            url: url.map(Into::into),
            at_ms,
        }
    }

    #[test]
    fn text_folds_as_the_ui_folds_it() {
        let cases: Value =
            serde_json::from_str(include_str!("../../src/lib/favorites.cases.json")).unwrap();
        let texts = cases["texts"].as_array().unwrap();
        assert!(texts.len() > 10);
        for pair in texts {
            let (text, folded) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
            assert_eq!(text_key(text), folded, "{text:?}");
        }
    }

    #[test]
    fn the_same_song_matches_however_it_is_written() {
        let f = fav("Night Drive", "Mosh Test", None, 1);
        assert!(f.matches("night  drive", "MOSH TEST", None));
        assert!(f.matches(" Night\u{200b} Drive ", "Mosh Test", None));
        assert!(!f.matches("Night Drive", "", None), "another artist");
        assert!(!f.matches("Night Drives", "Mosh Test", None));
        // The separator keeps title and artist apart.
        assert_ne!(song_key("a b", "c"), song_key("a", "b c"));
    }

    #[test]
    fn two_links_with_one_title_are_two_songs_and_an_unknown_link_matches_either() {
        let a = fav("audio", "", Some("https://a.test/audio.mp3"), 1);
        let b = fav("audio", "", Some("https://b.test/audio.mp3"), 2);
        assert_ne!(a.key(), b.key());
        assert!(a.matches("audio", "", Some("https://a.test/audio.mp3")));
        assert!(!a.matches("audio", "", Some("https://b.test/audio.mp3")));
        // A friend's queued download: the room carries the title alone.
        assert!(a.matches("audio", "", None));
        assert!(fav("audio", "", None, 3).matches("audio", "", Some("https://a.test/audio.mp3")));
    }

    #[test]
    fn checked_keeps_only_text_the_room_allows() {
        let f = checked("  Night Drive ", " Ann ", None, 7).unwrap();
        assert_eq!(f, fav("Night Drive", "Ann", None, 7));
        assert!(checked("", "", None, 0).is_err());
        assert!(checked("\u{200b}", "", None, 0).is_err(), "nothing visible");
        assert!(checked(&"x".repeat(129), "", None, 0).is_err());
        assert!(checked("ok", &"x".repeat(129), None, 0).is_err());
        assert!(
            checked("a\u{202e}b", "", None, 0).is_err(),
            "a bidi override"
        );
        assert!(checked("a\nb", "", None, 0).is_err());
        assert!(checked(&"é".repeat(128), &"é".repeat(128), None, 0).is_ok());
    }

    #[test]
    fn a_link_is_kept_only_as_a_fetchable_link_without_its_fragment() {
        let u = |s: &str| checked("t", "", Some(s.into()), 0).unwrap().url;
        assert_eq!(
            u("https://www.youtube.com/watch?v=abc"),
            Some("https://www.youtube.com/watch?v=abc".into())
        );
        assert_eq!(
            u("https://a.test/x.mp3#t=3"),
            None,
            "not in its origin form"
        );
        assert_eq!(u("file:///etc/passwd"), None);
        assert_eq!(u("/home/me/song.mp3"), None);
        assert_eq!(u("https://user:pw@a.test/x.mp3"), None);
    }

    #[test]
    fn a_saved_file_reads_back_the_same() {
        let list = vec![
            fav("Second Wind", "Mosh Test", None, 20),
            fav("audio", "", Some("https://a.test/audio.mp3"), 10),
        ];
        let text = serde_json::to_string(&File { favorites: &list }).unwrap();
        assert_eq!(
            parse(&text),
            Some(Parsed {
                favorites: list,
                left_out: 0
            })
        );
        assert_eq!(
            parse("{}"),
            Some(Parsed {
                favorites: vec![],
                left_out: 0
            })
        );
    }

    #[test]
    fn each_entry_reads_field_by_field_and_a_bad_one_costs_only_itself() {
        let text = r#"{"favorites":[
            {"title":"Good","artist":"Ann","atMs":5,"future":true},
            {"title":"No artist","artist":7,"atMs":"soon"},
            {"title":"Bad link","url":"file:///etc/passwd","atMs":4},
            {"title":"","artist":"Ann"},
            {"artist":"Ann"},
            {"title":"a\u202eb"},
            {"title":"good","artist":"ANN","atMs":1},
            "not an object",
            {"title":"x\u0000"}
        ]}"#;
        let p = parse(text).unwrap();
        assert_eq!(
            p.favorites,
            vec![
                fav("Good", "Ann", None, 5),
                fav("Bad link", "", None, 4),
                fav("No artist", "", None, 0),
            ]
        );
        // Four that did not read, and one that came twice.
        assert_eq!(p.left_out, 6);
    }

    #[test]
    fn the_list_is_capped() {
        let many: Vec<String> = (0..MAX_FAVORITES + 20)
            .map(|i| format!(r#"{{"title":"t{i}","atMs":{i}}}"#))
            .collect();
        let p = parse(&format!(r#"{{"favorites":[{}]}}"#, many.join(","))).unwrap();
        assert_eq!(p.favorites.len(), MAX_FAVORITES);
        assert_eq!(p.left_out, 20);
        assert_eq!(p.favorites[0].title, format!("t{}", MAX_FAVORITES - 1));
    }

    #[test]
    fn the_last_stable_release_reads_the_favorites_this_build_writes() {
        let d = dir("downgrade");
        let path = d.0.join(FILE);
        let store = Favorites::load(Some(path.clone()), 1);
        let now = 1_800_000_000_000;
        store
            .add(fav("Night Drive", "Mosh Test", None, now - 60_000))
            .unwrap();
        store
            .add(fav("audio", "", Some("https://a.test/audio.mp3"), now))
            .unwrap();
        crate::files::downgrade_fixture(FILE, &std::fs::read(&path).unwrap());
    }

    #[test]
    fn text_that_is_not_an_object_is_corrupt() {
        for text in ["", "[]", "null", "not json", r#"{"favorites":"#] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert_eq!(parse(r#"{"favorites":{}}"#).unwrap().left_out, 1);
    }

    #[test]
    fn a_missing_file_is_written_on_the_first_favorite_and_reads_back() {
        let d = dir("missing");
        let path = d.0.join("favorites.json");
        let store = Favorites::load(Some(path.clone()), 1);
        assert_eq!(store.take_notice(), None);
        assert!(store.list().is_empty() && !path.exists());
        store.add(fav("Night Drive", "Mosh Test", None, 1)).unwrap();
        store
            .add(fav("audio", "", Some("https://a.test/audio.mp3"), 2))
            .unwrap();
        let back = Favorites::load(Some(path), 2);
        assert_eq!(back.take_notice(), None);
        assert_eq!(
            back.list(),
            vec![
                fav("audio", "", Some("https://a.test/audio.mp3"), 2),
                fav("Night Drive", "Mosh Test", None, 1),
            ]
        );
        let names: Vec<_> = std::fs::read_dir(&d.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["favorites.json"], "no temporary file left");
    }

    #[test]
    fn adding_the_same_song_twice_keeps_one_and_removing_takes_it_out() {
        let d = dir("twice");
        let path = d.0.join("favorites.json");
        let store = Favorites::load(Some(path.clone()), 1);
        store.add(fav("Night Drive", "Ann", None, 1)).unwrap();
        let list = store.add(fav("night drive", "ANN", None, 2)).unwrap();
        assert_eq!(list, vec![fav("Night Drive", "Ann", None, 1)]);
        // The same song from a link is the favorite already made without one.
        let list = store
            .add(fav("Night Drive", "Ann", Some("https://a.test/n.mp3"), 3))
            .unwrap();
        assert_eq!(list.len(), 1);
        let key = list[0].key();
        assert!(store.remove(&[key]).unwrap().is_empty());
        assert!(Favorites::load(Some(path), 2).list().is_empty());
    }

    #[test]
    fn a_full_list_refuses_one_more() {
        let store = Favorites::load(None, 1);
        for i in 0..MAX_FAVORITES {
            store.add(fav(&format!("t{i}"), "", None, 0)).unwrap();
        }
        let e = store.add(fav("one more", "", None, 0)).unwrap_err();
        assert!(e.contains("500 favorites"), "{e}");
        assert_eq!(store.list().len(), MAX_FAVORITES);
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_reported_once() {
        let d = dir("corrupt");
        let path = d.0.join("favorites.json");
        std::fs::write(&path, "{ not json").unwrap();
        let store = Favorites::load(Some(path.clone()), 1700000000);
        assert!(store.list().is_empty());
        let backup = d.0.join("favorites.bad-1700000000.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{ not json");
        let notice = store.take_notice().unwrap();
        assert!(notice.contains("favorites.bad-1700000000.json"), "{notice}");
        assert!(!notice.contains(&*d.0.to_string_lossy()), "no full path");
        assert_eq!(store.take_notice(), None);
        store.add(fav("t", "", None, 1)).unwrap();
        assert_eq!(Favorites::load(Some(path), 2).list().len(), 1);
        assert!(backup.exists());
    }

    #[test]
    fn a_file_with_entries_that_do_not_read_is_copied_once_and_written_again() {
        let d = dir("partly");
        let path = d.0.join("favorites.json");
        let text = r#"{"favorites":[{"title":"Good","atMs":1},{"title":""}]}"#;
        std::fs::write(&path, text).unwrap();
        let store = Favorites::load(Some(path.clone()), 9);
        assert_eq!(store.list(), vec![fav("Good", "", None, 1)]);
        assert!(
            store
                .take_notice()
                .unwrap()
                .contains("favorites.bad-9.json")
        );
        assert_eq!(
            std::fs::read_to_string(d.0.join("favorites.bad-9.json")).unwrap(),
            text
        );
        // The file holds what read, so the next launch reads it whole and copies nothing.
        let again = Favorites::load(Some(path.clone()), 10);
        assert_eq!(again.list(), store.list());
        assert_eq!(again.take_notice(), None);
        assert!(!d.0.join("favorites.bad-10.json").exists());
    }

    /// A file written before the app kept it private, or copied in by hand, can be readable by
    /// others. The copy kept aside holds the same links, so only its user reads it either way.
    #[cfg(unix)]
    #[test]
    fn a_copy_kept_aside_is_private_even_when_the_file_was_not() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("copy-mode");
        let path = d.0.join("favorites.json");
        let text = r#"{"favorites":[{"title":"Good","atMs":1,"url":"https://a.test/t.mp3?token=x"},{"title":""}]}"#;
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        Favorites::load(Some(path.clone()), 9);
        let backup = d.0.join("favorites.bad-9.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), text);
        let mode = std::fs::metadata(&backup).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "the copy kept aside is {:o}",
            mode & 0o777
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_its_user_reads_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("mode");
        let path = d.0.join("favorites.json");
        let store = Favorites::load(Some(path.clone()), 1);
        store
            .add(fav("t", "", Some("https://a.test/t.mp3?token=x"), 1))
            .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_file_over_the_cap_or_not_utf8_is_kept_aside() {
        let d = dir("big");
        let path = d.0.join("favorites.json");
        std::fs::write(&path, vec![b' '; MAX_FILE as usize + 1]).unwrap();
        let store = Favorites::load(Some(path.clone()), 3);
        assert!(store.list().is_empty() && store.take_notice().is_some());
        assert!(d.0.join("favorites.bad-3.json").exists() && !path.exists());
        std::fs::write(&path, [0xff, 0xfe, b'{']).unwrap();
        Favorites::load(Some(path), 4);
        assert!(d.0.join("favorites.bad-4.json").exists());
    }

    #[test]
    fn an_identity_override_keeps_its_own_file() {
        let d = dir("identity");
        let path = d.0.join("alt.favorites.json");
        std::fs::write(&path, "[]").unwrap();
        Favorites::load(Some(path), 5);
        assert!(d.0.join("alt.favorites.bad-5.json").exists());
    }

    #[test]
    fn without_a_folder_favorites_live_in_memory() {
        let store = Favorites::load(None, 1);
        assert!(store.take_notice().is_some());
        store.add(fav("t", "", None, 1)).unwrap();
        assert!(store.list()[0].matches("T", "", None));
    }

    #[test]
    fn the_webview_sees_a_link_by_its_host_and_an_id_never_the_link() {
        let v = views(vec![fav(
            "audio",
            "",
            Some("https://cdn.a.test/audio.mp3?token=s3cret"),
            1,
        )]);
        let json = serde_json::to_string(&v).unwrap();
        assert!(
            !json.contains("s3cret") && !json.contains("audio.mp3"),
            "{json}"
        );
        assert!(json.contains("cdn.a.test"));
        assert_eq!(
            link_id("https://cdn.a.test/audio.mp3?token=s3cret"),
            link_id("https://cdn.a.test/audio.mp3?token=s3cret")
        );
        assert_ne!(link_id("https://a.test/1"), link_id("https://a.test/2"));
        // Pinned, so an update never changes what an id names.
        assert_eq!(link_id(""), "cbf29ce484222325");
        assert_eq!(link_id("a"), "af63dc4c8601ec8c");
    }

    fn song_in(title: &str, artist: &str, entry: Option<u32>) -> SongIn {
        SongIn {
            title: title.into(),
            artist: artist.into(),
            entry,
        }
    }

    /// Members 0 (the host) and 1, with member 1's live share on stage showing `song`.
    fn live_room(song: &str) -> (RoomState, Shown) {
        let mut s = RoomState::default();
        for i in 0..2 {
            join(
                &mut s,
                PeerId([i; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        let info = SourceInfo {
            label: "mpv".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        let key = StreamKey {
            member: MemberIdx(1),
            source: SourceId(1),
        };
        apply(&mut s, MemberIdx(1), Intent::Publish(SourceId(1), info), 0).unwrap();
        apply(&mut s, MemberIdx(1), Intent::TakeStage(key), 0).unwrap();
        let playing = Playing {
            title: song.into(),
            artist: "Mosh Test".into(),
            art: None,
            paused: false,
        };
        (s, Shown::from([(key, Arc::new(playing))]))
    }

    #[test]
    fn a_love_names_the_play_on_stage_only_for_the_song_the_ui_favorited() {
        let (s, shown) = live_room("Night Drive");
        let play = love::current_play(&s, love::stage_song(&s, &shown));
        assert!(play.is_some());
        let me = MemberIdx(0);
        let same = song_in("night  DRIVE", "Mosh Test", None);
        assert_eq!(names_play(&s, &shown, me, &same), play);
        let other = song_in("Second Wind", "Mosh Test", None);
        assert_eq!(
            names_play(&s, &shown, me, &other),
            None,
            "the song moved on"
        );
        let artist = song_in("Night Drive", "Someone", None);
        assert_eq!(names_play(&s, &shown, me, &artist), None);
        let queued = song_in("Night Drive", "Mosh Test", Some(0));
        assert_eq!(
            names_play(&s, &shown, me, &queued),
            None,
            "not a queue entry"
        );
        assert_eq!(
            names_play(&s, &shown, MemberIdx(1), &same),
            None,
            "my own song"
        );
        assert_eq!(
            stage_play_of(&s, &shown, &same),
            play,
            "which I may still cheer for"
        );
        assert_eq!(
            names_play(&s, &Shown::new(), me, &same),
            None,
            "no song on stage"
        );
    }

    #[test]
    fn a_love_for_a_queued_track_names_its_entry() {
        let (mut s, _) = live_room("x");
        apply(&mut s, MemberIdx(1), Intent::Unpublish(SourceId(1)), 0).unwrap();
        apply(&mut s, MemberIdx(0), Intent::SetMode(ModeKind::Queue), 0).unwrap();
        let title = "Queued".into();
        let enqueue = Intent::Enqueue {
            title,
            duration_ms: None,
        };
        apply(&mut s, MemberIdx(1), enqueue, 0).unwrap();
        let info = SourceInfo {
            label: "queue".into(),
            kind: SourceKind::File,
            remote: Default::default(),
        };
        apply(
            &mut s,
            MemberIdx(1),
            Intent::Publish(SourceId::QUEUE, info),
            0,
        )
        .unwrap();
        let entry = s.queue[0].id;
        let me = MemberIdx(0);
        let shown = Shown::new();
        let named = names_play(&s, &shown, me, &song_in("Queued", "", Some(entry)));
        assert_eq!(named, Some(Play::Queued { entry }));
        let stale = song_in("Queued", "", Some(entry + 1));
        assert_eq!(names_play(&s, &shown, me, &stale), None);
        let mine = song_in("Queued", "", Some(entry));
        assert_eq!(names_play(&s, &shown, MemberIdx(1), &mine), None);
    }
}
