//! Songs this member favorited: one JSON file in the app's config folder, beside `settings.json`.
//! A favorite is a song's title and artist, the link a download came from when this machine
//! queued it, and when it was favorited. Nothing is written into audio files: they may be the
//! user's own, and a live share has none.
//!
//! Each favorite may keep a small cover, a JPEG in a folder beside the file (see [`covers_path`]).
//! The file never mentions it: a cover is named by its favorite's key, so a build that does not
//! know covers reads the same file, and the next build to load sweeps what it left behind.
//!
//! The file is read entry by entry and field by field, with the limits below, so a bad entry
//! costs only itself. A file that is not a JSON object, or that held anything that did not read,
//! is kept beside it under a new name before anything is saved over it, and the UI says so once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mosh_core::ids::MemberIdx;
use mosh_core::love::{self, Play};
use mosh_core::playing::{Art, Shown, shows_text};
use mosh_core::room::RoomState;
use mosh_core::wire::text_key;
use mosh_engine::Room;
use mosh_engine::fetch::MediaUrl;
use mosh_engine::playing::art::{self, MAX_COVER_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;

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
                (Some(a), Some(b)) => link_key(a) == link_key(b),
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
    covers: Option<PathBuf>,
    state: Mutex<Inner>,
    /// What went wrong at load, for the UI to say once.
    notice: Mutex<Option<String>>,
}

struct Inner {
    list: Vec<Favorite>,
    /// The last removal, with each favorite's cover, for Undo.
    removed: Vec<(Favorite, Option<Vec<u8>>)>,
}

struct Loaded {
    path: Option<PathBuf>,
    list: Vec<Favorite>,
    notice: Option<String>,
    may_sweep: bool,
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
    /// `now_secs` names the backup of a file that does not read in full. `sweep` lets the load
    /// delete covers no favorite names, as [`crate::files::owns_app_folders`] allows.
    pub fn load(
        path: Option<PathBuf>,
        covers: Option<PathBuf>,
        now_secs: u64,
        sweep: bool,
    ) -> Self {
        let read = match path {
            None => Loaded {
                path: None,
                list: Vec::new(),
                notice: Some(
                    "AudioMosh found no folder for its favorites, so new ones last until it closes."
                        .to_owned(),
                ),
                may_sweep: false,
            },
            Some(path) => Self::read(path, now_secs),
        };
        if let Some(n) = &read.notice {
            eprintln!("mosh: {n}");
        }
        let covers = match (&read.path, covers) {
            (Some(file), Some(covers)) => unlinked_covers_beside(covers, file),
            _ => None,
        };
        if let (Some(dir), Some(file)) = (covers.as_deref(), &read.path)
            && sweep
            && read.may_sweep
            && let Some(backed_up) = backup_covers_if_readable(file)
        {
            let mut wanted = wanted_covers(&read.list);
            wanted.extend(backed_up);
            sweep_covers(dir, &wanted);
        }
        Favorites {
            path: read.path,
            covers,
            state: Mutex::new(Inner {
                list: read.list,
                removed: Vec::new(),
            }),
            notice: Mutex::new(read.notice),
        }
    }

    fn read(path: PathBuf, now_secs: u64) -> Loaded {
        let unsaved = |list, notice| Loaded {
            path: None,
            list,
            notice: Some(notice),
            may_sweep: false,
        };
        let bytes = match read_capped(&path) {
            Ok(None) => {
                return Loaded {
                    path: Some(path),
                    list: Vec::new(),
                    notice: None,
                    may_sweep: true,
                };
            }
            Ok(Some(b)) => b,
            Err(e) => {
                return unsaved(
                    Vec::new(),
                    format!(
                        "AudioMosh could not open its favorites file ({e}), so new favorites last only until it closes."
                    ),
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
            }) => {
                return Loaded {
                    path: Some(path),
                    list: favorites,
                    notice: None,
                    may_sweep: true,
                };
            }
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
                Loaded {
                    path: Some(path),
                    list,
                    notice: Some(format!(
                        "AudioMosh {what}. The old file was kept as {}.",
                        file_name(&backup)
                    )),
                    may_sweep: false,
                }
            }
            Err(e) => unsaved(
                list,
                format!(
                    "AudioMosh could not read its favorites file or keep a copy ({e}), so new favorites last only until it closes."
                ),
            ),
        }
    }

    pub fn list(&self) -> Vec<Favorite> {
        self.lock().list.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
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

    /// Adds `f` first, with its `cover` when it has one. When a favorite already is that song, it
    /// stays as it is and nothing is added, as the heart, which shows full then, would have it. A
    /// cover that cannot be written leaves the favorite without one.
    pub fn add(&self, f: Favorite, cover: Option<Vec<u8>>) -> Res<Vec<Favorite>> {
        let mut state = self.lock();
        if already(&state.list, &f) {
            return Ok(state.list.clone());
        }
        if state.list.len() >= MAX_FAVORITES {
            return Err(format!(
                "You have {MAX_FAVORITES} favorites. Remove one to add another."
            ));
        }
        let mut next = Vec::with_capacity(state.list.len() + 1);
        next.push(f.clone());
        next.extend(state.list.iter().cloned());
        let saved = self.save(&mut state.list, next)?;
        if let Some(cover) = cover {
            self.write_cover(&f, &cover);
        }
        Ok(saved)
    }

    /// Removes every favorite whose key is in `keys`, deletes their covers, and keeps them and
    /// their covers in memory for [`Favorites::undo_remove`], in place of the last removal's.
    pub fn remove(&self, keys: &[String]) -> Res<Vec<Favorite>> {
        let mut state = self.lock();
        let (gone, next): (Vec<Favorite>, Vec<Favorite>) = state
            .list
            .iter()
            .cloned()
            .partition(|f| keys.contains(&f.key()));
        if gone.is_empty() {
            return Ok(state.list.clone());
        }
        let saved = self.save(&mut state.list, next)?;
        state.removed = gone
            .into_iter()
            .map(|f| {
                let cover = self.read_cover(&f);
                self.delete_cover(&f);
                (f, cover)
            })
            .collect();
        Ok(saved)
    }

    /// Puts the last removal back, with its covers. Refuses, keeping it, when the list would pass
    /// [`MAX_FAVORITES`]. With nothing to put back the list stays as it is.
    pub fn undo_remove(&self) -> Res<Vec<Favorite>> {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.removed.is_empty() {
            return Ok(state.list.clone());
        }
        let next = merge_removed(&state.list, &state.removed)?;
        let back: Vec<_> = (state.removed.iter())
            .filter(|(f, _)| !already(&state.list, f))
            .collect();
        let saved = self.save(&mut state.list, next);
        if saved.is_ok() {
            for (f, cover) in back {
                if let Some(cover) = cover {
                    self.write_cover(f, cover);
                }
            }
            state.removed.clear();
        }
        saved
    }

    /// Drops the last removal, as the manager does when it closes.
    pub fn forget_removed(&self) {
        self.lock().removed.clear();
    }

    /// The favorite named by `key`.
    pub fn get(&self, key: &str) -> Option<Favorite> {
        self.lock().list.iter().find(|f| f.key() == key).cloned()
    }

    /// The key and cover of every favorite whose cover file reads and is a cover.
    pub fn covers(&self) -> Vec<(String, Vec<u8>)> {
        let list = self.list();
        list.iter()
            .filter_map(|f| Some((f.key(), self.read_cover(f)?)))
            .collect()
    }

    fn cover_path(&self, f: &Favorite) -> Option<PathBuf> {
        Some(self.covers.as_ref()?.join(cover_name(&f.key())))
    }

    fn write_cover(&self, f: &Favorite, cover: &[u8]) {
        let Some(path) = self.cover_path(f).filter(|_| art::is_cover(cover)) else {
            return;
        };
        if let Err(e) = crate::files::write_private(&path, cover) {
            eprintln!("mosh: could not keep a favorite's cover: {e}");
        }
    }

    fn read_cover(&self, f: &Favorite) -> Option<Vec<u8>> {
        let bytes = read_cover_file(&self.cover_path(f)?)?;
        art::is_cover(&bytes).then_some(bytes)
    }

    fn delete_cover(&self, f: &Favorite) {
        if let Some(path) = self.cover_path(f) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The list after `f` was added, and the cover kept for it, for the save's toast.
    fn added(&self, f: &Favorite, list: Vec<Favorite>) -> Added {
        Added {
            favorites: views(list),
            cover: self.read_cover(f).map(|b| cover_url(&b)),
        }
    }

    fn take_notice(&self) -> Option<String> {
        self.notice.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

pub const FILE: &str = "favorites.json";
/// The folder of covers, named as [`FILE`] is.
pub const COVERS: &str = "favorite-covers";

/// Beside the identity key, so two instances that each set `MOSH_IDENTITY` keep their own.
pub fn path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(app.path().app_config_dir(), FILE)
}

/// The folder of covers, beside the favorites file.
pub fn covers_path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(app.path().app_config_dir(), COVERS)
}

fn cover_name(key: &str) -> String {
    format!("{}.jpg", link_id(key))
}

fn wanted_covers(list: &[Favorite]) -> HashSet<String> {
    list.iter().map(|f| cover_name(&f.key())).collect()
}

fn backup_covers_if_readable(file: &Path) -> Option<HashSet<String>> {
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    let prefix = format!("{stem}.bad-");
    let folder = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut wanted = HashSet::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(&prefix) && name.ends_with(".json")) {
            continue;
        }
        let bytes = read_capped(&entry.path()).ok()??;
        let text = std::str::from_utf8(&bytes).ok()?;
        let parsed = (bytes.len() as u64 <= MAX_FILE)
            .then(|| parse(text))
            .flatten()?;
        wanted.extend(wanted_covers(&parsed.favorites));
    }
    Some(wanted)
}

fn already(list: &[Favorite], f: &Favorite) -> bool {
    list.iter()
        .any(|x| x.matches(&f.title, &f.artist, f.url.as_deref()))
}

fn unlinked_covers_beside(covers: PathBuf, file: &Path) -> Option<PathBuf> {
    let beside = covers.parent().is_some() && covers.parent() == file.parent();
    let dir_or_absent = match std::fs::symlink_metadata(&covers) {
        Ok(meta) => meta.is_dir(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if beside && dir_or_absent {
        return Some(covers);
    }
    eprintln!(
        "mosh: favorites keep no covers: their folder is a link or is not beside the favorites file."
    );
    None
}

fn keeps_cover(name: &str, len: u64, bytes: Option<&[u8]>, wanted: &HashSet<String>) -> bool {
    wanted.contains(name) && len <= MAX_COVER_BYTES as u64 && bytes.is_some_and(art::is_cover)
}

fn read_cover_file(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_COVER_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_COVER_BYTES).then_some(bytes)
}

fn sweep_covers(dir: &Path, wanted: &HashSet<String>) {
    let Some(folder) = held::Folder::open(dir) else {
        return;
    };
    for file in folder.files() {
        let bytes = (file.len <= MAX_COVER_BYTES as u64)
            .then(|| folder.read(&file))
            .flatten();
        if keeps_cover(file.name(), file.len, bytes.as_deref(), wanted) {
            continue;
        }
        if let Err(e) = folder.remove(&file) {
            eprintln!("mosh: could not remove a stray file from the covers folder: {e}");
        }
    }
}

/// The covers folder as one sweep holds it: opened once, never through a link, so a link swapped
/// in for the folder after the check is never followed.
#[cfg(unix)]
mod held {
    use std::ffi::CString;
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::path::Path;

    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};

    use super::MAX_COVER_BYTES;

    pub struct Folder(OwnedFd);

    pub struct File {
        name: CString,
        pub len: u64,
    }

    impl File {
        pub fn name(&self) -> &str {
            self.name.to_str().unwrap_or_default()
        }
    }

    impl Folder {
        pub fn open(dir: &Path) -> Option<Self> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            rustix::fs::open(dir, flags, Mode::empty()).ok().map(Self)
        }

        pub fn files(&self) -> Vec<File> {
            let Ok(dir) = Dir::read_from(&self.0) else {
                return Vec::new();
            };
            dir.filter_map(Result::ok)
                .filter_map(|e| {
                    let st = rustix::fs::statat(&self.0, e.file_name(), AtFlags::SYMLINK_NOFOLLOW)
                        .ok()?;
                    (FileType::from_raw_mode(st.st_mode) == FileType::RegularFile).then(|| File {
                        name: e.file_name().to_owned(),
                        len: u64::try_from(st.st_size).unwrap_or(u64::MAX),
                    })
                })
                .collect()
        }

        pub fn read(&self, file: &File) -> Option<Vec<u8>> {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let opened = std::fs::File::from(
                rustix::fs::openat(&self.0, file.name.as_c_str(), flags, Mode::empty()).ok()?,
            );
            if !opened.metadata().ok()?.is_file() {
                return None;
            }
            let mut bytes = Vec::new();
            opened
                .take(MAX_COVER_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() <= MAX_COVER_BYTES).then_some(bytes)
        }

        pub fn remove(&self, file: &File) -> std::io::Result<()> {
            Ok(rustix::fs::unlinkat(
                &self.0,
                file.name.as_c_str(),
                AtFlags::empty(),
            )?)
        }
    }
}

/// The covers folder as one sweep holds it: open without sharing delete, so nothing can rename
/// it or put a junction in its place until the sweep ends, and refused if it is a link itself.
#[cfg(windows)]
mod held {
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    pub struct Folder {
        dir: PathBuf,
        _held: std::fs::File,
    }

    pub struct File {
        path: PathBuf,
        pub len: u64,
    }

    impl File {
        pub fn name(&self) -> &str {
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
        }
    }

    impl Folder {
        pub fn open(dir: &Path) -> Option<Self> {
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(dir)
                .ok()?;
            held.metadata().ok()?.is_dir().then(|| Self {
                dir: dir.to_owned(),
                _held: held,
            })
        }

        pub fn files(&self) -> Vec<File> {
            let Ok(entries) = std::fs::read_dir(&self.dir) else {
                return Vec::new();
            };
            entries
                .flatten()
                .filter_map(|e| {
                    let path = e.path();
                    let meta = std::fs::symlink_metadata(&path).ok()?;
                    meta.is_file().then_some(File {
                        path,
                        len: meta.len(),
                    })
                })
                .collect()
        }

        pub fn read(&self, file: &File) -> Option<Vec<u8>> {
            super::read_cover_file(&file.path)
        }

        pub fn remove(&self, file: &File) -> std::io::Result<()> {
            std::fs::remove_file(&file.path)
        }
    }
}

fn merge_removed(list: &[Favorite], removed: &[(Favorite, Option<Vec<u8>>)]) -> Res<Vec<Favorite>> {
    let mut next = list.to_vec();
    next.extend(
        removed
            .iter()
            .filter(|(f, _)| !already(list, f))
            .map(|(f, _)| f.clone()),
    );
    if next.len() > MAX_FAVORITES {
        return Err(format!(
            "Undo would pass {MAX_FAVORITES} favorites. Remove some first."
        ));
    }
    next.sort_by_key(|f| std::cmp::Reverse(f.at_ms));
    Ok(next)
}

fn copy_text(list: &[Favorite], keys: &[String]) -> String {
    keys.iter()
        .filter_map(|k| list.iter().find(|f| f.key() == *k))
        .map(|f| match f.artist.as_str() {
            "" => f.title.clone(),
            artist => format!("{} by {artist}", f.title),
        })
        .collect::<Vec<_>>()
        .join("\n")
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
    id: LinkKey,
}

/// A short name for a link that the webview can compare without holding the link, whose query
/// can carry a token. FNV-1a over the link, so it is the same in every build.
fn link_id(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct LinkKey(String);

pub fn link_key(url: &str) -> LinkKey {
    LinkKey(link_id(
        &MediaUrl::parse(url)
            .map(|m| m.library_key())
            .unwrap_or_else(|_| url.to_owned()),
    ))
}

fn link_view(url: &str) -> LinkView {
    LinkView {
        host: MediaUrl::parse(url)
            .map(|m| m.host().to_owned())
            .unwrap_or_default(),
        id: link_key(url),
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
) -> Res<Added> {
    let session = crate::commands::current_session(&state).await.ok();
    let url = song.entry.and_then(|id| session.as_ref()?.entry_origin(id));
    let f = checked(&song.title, &song.artist, url, now_ms())?;
    let art = session.as_ref().and_then(|s| {
        let room = s.room();
        let state = room.state().borrow().clone();
        stage_art(&state, &room.playing().borrow(), &song)
    });
    let cover = match art {
        Some(art) => tauri::async_runtime::spawn_blocking(move || art::cover(&art))
            .await
            .ok()
            .flatten(),
        None => None,
    };
    let list = store.add(f.clone(), cover)?;
    if let Some(session) = session {
        love_on_stage(session.room(), &song);
    }
    Ok(store.added(&f, list))
}

/// Favorites the Library entry `id`. Rust reads its title, artist and link, so the page never
/// sends a link. It keeps no cover: the library has none.
#[tauri::command]
pub async fn add_library_favorite(
    library: State<'_, crate::library::Library>,
    store: State<'_, Favorites>,
    id: u64,
) -> Res<Added> {
    let library = library.inner().clone();
    let song = crate::library::blocking(move || library.song(id))
        .await?
        .ok_or("That song is no longer in your library.")?;
    let f = checked(&song.title, &song.artist, song.url, now_ms())?;
    let list = store.add(f.clone(), None)?;
    Ok(store.added(&f, list))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    favorites: Vec<FavoriteView>,
    /// The cover kept for the song, as a `data:` URL, when it has one.
    cover: Option<String>,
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

fn stage_art(state: &RoomState, shown: &Shown, song: &SongIn) -> Option<Art> {
    match stage_play_of(state, shown, song)? {
        Play::Live { key, .. } => shown.get(&key)?.art.clone(),
        Play::Queued { .. } => None,
    }
}

/// The play on stage, when `song` is it and it is not `me`'s. See [`stage_play_of`].
fn names_play(state: &RoomState, shown: &Shown, me: MemberIdx, song: &SongIn) -> Option<Play> {
    let play = stage_play_of(state, shown, song)?;
    (love::owner(state, play) != Some(me)).then_some(play)
}

/// The play on any seat, when `song` is it: the same queue entry, or a live song with the same
/// folded title and artist.
fn stage_play_of(state: &RoomState, shown: &Shown, song: &SongIn) -> Option<Play> {
    love::stage_plays(state, shown)
        .into_iter()
        .find(|play| match *play {
            Play::Queued { entry } => song.entry == Some(entry),
            Play::Live { key, .. } => {
                song.entry.is_none()
                    && shown.get(&key).is_some_and(|p| {
                        text_key(&p.title) == text_key(&song.title)
                            && text_key(&p.artist) == text_key(&song.artist)
                    })
            }
        })
}

fn check_keys(keys: &[String]) -> Res<()> {
    if keys.len() > MAX_FAVORITES {
        return Err("Too many favorites at once.".into());
    }
    Ok(())
}

/// Removes favorites by the keys `favorites` gave them, and keeps them for Undo.
#[tauri::command]
pub async fn remove_favorites(
    store: State<'_, Favorites>,
    keys: Vec<String>,
) -> Res<Vec<FavoriteView>> {
    check_keys(&keys)?;
    store.remove(&keys).map(views)
}

fn cover_url(bytes: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn cover_urls(covers: Vec<(String, Vec<u8>)>) -> HashMap<String, String> {
    covers
        .into_iter()
        .map(|(key, bytes)| (key, cover_url(&bytes)))
        .collect()
}

/// The cover of every favorite that has one, by key.
#[tauri::command]
pub async fn favorite_covers(app: AppHandle) -> Res<HashMap<String, String>> {
    tauri::async_runtime::spawn_blocking(move || cover_urls(app.state::<Favorites>().covers()))
        .await
        .map_err(|e| e.to_string())
}

/// Queues the favorite's own saved link, as pasting it would.
#[tauri::command]
pub async fn queue_favorite(
    app: AppHandle,
    state: State<'_, AppState>,
    tools: State<'_, crate::tools::ManagedTools>,
    library: State<'_, crate::library::Library>,
    store: State<'_, Favorites>,
    key: String,
) -> Res<String> {
    let url = store
        .get(&key)
        .and_then(|f| f.url)
        .ok_or("That favorite has no link to queue.")?;
    crate::commands::queue_link(&app, &state, &tools, &library, &url).await
}

/// Opens the favorite's own saved link in the default browser.
#[tauri::command]
pub async fn open_favorite_link(
    app: AppHandle,
    store: State<'_, Favorites>,
    key: String,
) -> Res<()> {
    let url = store
        .get(&key)
        .and_then(|f| f.url)
        .ok_or("That favorite has no link to open.")?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| format!("AudioMosh could not open your browser: {e}"))
}

/// Copies "title by artist" for each favorite in `keys`, a line each in that order. Returns how
/// many lines.
#[tauri::command]
pub async fn copy_favorites(
    app: AppHandle,
    store: State<'_, Favorites>,
    keys: Vec<String>,
) -> Res<usize> {
    check_keys(&keys)?;
    let text = copy_text(&store.list(), &keys);
    if text.is_empty() {
        return Ok(0);
    }
    let lines = text.lines().count();
    app.clipboard()
        .write_text(text)
        .map_err(|_| "Could not copy to the clipboard.".to_string())?;
    Ok(lines)
}

/// Puts back the favorites the last removal took out.
#[tauri::command]
pub async fn undo_remove_favorites(store: State<'_, Favorites>) -> Res<Vec<FavoriteView>> {
    store.undo_remove().map(views)
}

/// Drops what Undo would put back, when the manager closes.
#[tauri::command]
pub async fn forget_removed_favorites(store: State<'_, Favorites>) -> Res<()> {
    store.forget_removed();
    Ok(())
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
        let store = Favorites::load(Some(path.clone()), None, 1, true);
        let now = 1_800_000_000_000;
        store
            .add(fav("Night Drive", "Mosh Test", None, now - 60_000), None)
            .unwrap();
        store
            .add(
                fav("audio", "", Some("https://a.test/audio.mp3"), now),
                None,
            )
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
        let store = Favorites::load(Some(path.clone()), None, 1, true);
        assert_eq!(store.take_notice(), None);
        assert!(store.list().is_empty() && !path.exists());
        store
            .add(fav("Night Drive", "Mosh Test", None, 1), None)
            .unwrap();
        store
            .add(fav("audio", "", Some("https://a.test/audio.mp3"), 2), None)
            .unwrap();
        let back = Favorites::load(Some(path), None, 2, true);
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
        let store = Favorites::load(Some(path.clone()), None, 1, true);
        store.add(fav("Night Drive", "Ann", None, 1), None).unwrap();
        let list = store.add(fav("night drive", "ANN", None, 2), None).unwrap();
        assert_eq!(list, vec![fav("Night Drive", "Ann", None, 1)]);
        // The same song from a link is the favorite already made without one.
        let list = store
            .add(
                fav("Night Drive", "Ann", Some("https://a.test/n.mp3"), 3),
                None,
            )
            .unwrap();
        assert_eq!(list.len(), 1);
        let key = list[0].key();
        assert!(store.remove(&[key]).unwrap().is_empty());
        assert!(Favorites::load(Some(path), None, 2, true).list().is_empty());
    }

    #[test]
    fn a_full_list_refuses_one_more() {
        let store = Favorites::load(None, None, 1, true);
        for i in 0..MAX_FAVORITES {
            store.add(fav(&format!("t{i}"), "", None, 0), None).unwrap();
        }
        let e = store.add(fav("one more", "", None, 0), None).unwrap_err();
        assert!(e.contains("500 favorites"), "{e}");
        assert_eq!(store.list().len(), MAX_FAVORITES);
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_reported_once() {
        let d = dir("corrupt");
        let path = d.0.join("favorites.json");
        std::fs::write(&path, "{ not json").unwrap();
        let store = Favorites::load(Some(path.clone()), None, 1700000000, true);
        assert!(store.list().is_empty());
        let backup = d.0.join("favorites.bad-1700000000.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{ not json");
        let notice = store.take_notice().unwrap();
        assert!(notice.contains("favorites.bad-1700000000.json"), "{notice}");
        assert!(!notice.contains(&*d.0.to_string_lossy()), "no full path");
        assert_eq!(store.take_notice(), None);
        store.add(fav("t", "", None, 1), None).unwrap();
        assert_eq!(Favorites::load(Some(path), None, 2, true).list().len(), 1);
        assert!(backup.exists());
    }

    #[test]
    fn a_file_with_entries_that_do_not_read_is_copied_once_and_written_again() {
        let d = dir("partly");
        let path = d.0.join("favorites.json");
        let text = r#"{"favorites":[{"title":"Good","atMs":1},{"title":""}]}"#;
        std::fs::write(&path, text).unwrap();
        let store = Favorites::load(Some(path.clone()), None, 9, true);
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
        let again = Favorites::load(Some(path.clone()), None, 10, true);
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
        Favorites::load(Some(path.clone()), None, 9, true);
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
        let store = Favorites::load(Some(path.clone()), None, 1, true);
        store
            .add(fav("t", "", Some("https://a.test/t.mp3?token=x"), 1), None)
            .unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_file_over_the_cap_or_not_utf8_is_kept_aside() {
        let d = dir("big");
        let path = d.0.join("favorites.json");
        std::fs::write(&path, vec![b' '; MAX_FILE as usize + 1]).unwrap();
        let store = Favorites::load(Some(path.clone()), None, 3, true);
        assert!(store.list().is_empty() && store.take_notice().is_some());
        assert!(d.0.join("favorites.bad-3.json").exists() && !path.exists());
        std::fs::write(&path, [0xff, 0xfe, b'{']).unwrap();
        Favorites::load(Some(path), None, 4, true);
        assert!(d.0.join("favorites.bad-4.json").exists());
    }

    #[test]
    fn an_identity_override_keeps_its_own_file() {
        let d = dir("identity");
        let path = d.0.join("alt.favorites.json");
        std::fs::write(&path, "[]").unwrap();
        Favorites::load(Some(path), None, 5, true);
        assert!(d.0.join("alt.favorites.bad-5.json").exists());
    }

    #[test]
    fn without_a_folder_favorites_live_in_memory() {
        let store = Favorites::load(None, None, 1, true);
        assert!(store.take_notice().is_some());
        store.add(fav("t", "", None, 1), None).unwrap();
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

    #[test]
    fn a_youtube_favorite_has_the_id_the_library_gives_its_video_in_any_form() {
        let share = "https://youtu.be/dQw4w9WgXcQ";
        let watch = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let f = fav("Song", "", Some(share), 1);
        assert_eq!(
            views(vec![f.clone()])[0].link.as_ref().unwrap().id,
            link_key(watch)
        );
        assert_eq!(link_key(share), link_key(watch));
        assert!(f.matches("Song", "", Some(watch)));
        assert!(!f.matches("Song", "", Some("https://youtu.be/aaaaaaaaaaa")));
        assert_eq!(
            f.key(),
            format!("{}{SEP}{}", song_key("Song", ""), link_id(share))
        );
        let mp3 = "https://cdn.a.test/audio.mp3?token=s3cret";
        assert_eq!(link_key(mp3).0, link_id(mp3));
    }

    #[test]
    fn an_add_reports_the_cover_it_kept_for_its_toast() {
        let d = dir("added-cover");
        let store = Favorites::load(Some(d.0.join(FILE)), Some(d.0.join(COVERS)), 1, true);
        let (a, b) = (fav("a", "", None, 1), fav("b", "", None, 2));
        let list = store.add(a.clone(), Some(cover(1))).unwrap();
        let url = store.added(&a, list).cover.unwrap();
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"), "{url}");
        let list = store.add(b.clone(), None).unwrap();
        let added = store.added(&b, list);
        assert_eq!(added.cover, None);
        assert_eq!(added.favorites.len(), 2);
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
        live_room_with_art(song, None)
    }

    fn live_room_with_art(song: &str, art: Option<Art>) -> (RoomState, Shown) {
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
            art,
            paused: false,
        };
        (s, Shown::from([(key, Arc::new(playing))]))
    }

    #[test]
    fn a_love_names_the_play_on_stage_only_for_the_song_the_ui_favorited() {
        let (s, shown) = live_room("Night Drive");
        let play = love::stage_plays(&s, &shown).into_iter().next();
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

    fn jpeg(side: u32, seed: u8) -> Vec<u8> {
        let img = image::RgbImage::from_fn(side, side, |x, y| {
            image::Rgb([(x * 3) as u8 ^ seed, (y * 5) as u8, seed.wrapping_mul(7)])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
            .encode_image(&img)
            .unwrap();
        out
    }

    fn cover(seed: u8) -> Vec<u8> {
        art::cover(&Art(jpeg(128, seed))).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn with_covers(d: &Dir) -> (Favorites, PathBuf) {
        let covers = d.0.join(COVERS);
        let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, true);
        (store, covers)
    }

    #[test]
    fn a_favorite_added_with_a_cover_keeps_one_file_named_by_its_key() {
        let d = dir("cover-add");
        let (store, covers) = with_covers(&d);
        let f = fav("Night Drive", "Mosh Test", None, 1);
        let bytes = cover(1);
        store.add(f.clone(), Some(bytes.clone())).unwrap();
        let name = names(&covers);
        assert_eq!(name, [format!("{}.jpg", link_id(&f.key()))]);
        let stem = name[0].strip_suffix(".jpg").unwrap();
        assert!(stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!name[0].to_lowercase().contains("night"));
        assert_eq!(std::fs::read(covers.join(&name[0])).unwrap(), bytes);
    }

    #[test]
    fn a_favorite_added_without_art_writes_no_file() {
        let d = dir("cover-none");
        let (store, covers) = with_covers(&d);
        store.add(fav("Queued", "", None, 1), None).unwrap();
        assert_eq!(names(&covers), Vec::<String>::new());
        assert!(store.covers().is_empty());
    }

    #[test]
    fn a_cover_that_is_not_one_is_not_kept() {
        let d = dir("cover-bad");
        let (store, covers) = with_covers(&d);
        store
            .add(fav("a", "", None, 1), Some(jpeg(128, 1)))
            .unwrap();
        store
            .add(fav("b", "", None, 2), Some(b"not a jpeg".to_vec()))
            .unwrap();
        assert_eq!(names(&covers), Vec::<String>::new());
        assert_eq!(store.list().len(), 2, "the favorites are kept");
    }

    #[test]
    fn adding_a_song_already_there_changes_no_cover() {
        let d = dir("cover-again");
        let (store, covers) = with_covers(&d);
        store.add(fav("a", "", None, 1), Some(cover(1))).unwrap();
        store.add(fav("A", "", None, 2), Some(cover(2))).unwrap();
        assert_eq!(store.covers()[0].1, cover(1));
        assert_eq!(names(&covers).len(), 1);
    }

    #[test]
    fn removing_a_favorite_deletes_its_cover() {
        let d = dir("cover-remove");
        let (store, covers) = with_covers(&d);
        let (a, b) = (fav("a", "", None, 1), fav("b", "", None, 2));
        store.add(a.clone(), Some(cover(1))).unwrap();
        store.add(b.clone(), Some(cover(2))).unwrap();
        store.remove(&[a.key()]).unwrap();
        assert_eq!(names(&covers), [cover_name(&b.key())]);
        assert_eq!(
            Favorites::load(Some(d.0.join(FILE)), Some(covers), 2, true).list(),
            vec![b]
        );
    }

    #[test]
    fn undo_puts_back_the_favorites_and_their_covers_byte_for_byte() {
        let d = dir("cover-undo");
        let (store, covers) = with_covers(&d);
        let (a, b, c) = (
            fav("a", "", None, 1),
            fav("b", "B", None, 2),
            fav("c", "", None, 3),
        );
        store.add(a.clone(), Some(cover(1))).unwrap();
        store.add(b.clone(), None).unwrap();
        store.add(c.clone(), Some(cover(3))).unwrap();
        store.remove(&[a.key(), b.key()]).unwrap();
        assert_eq!(names(&covers), [cover_name(&c.key())]);
        let back = store.undo_remove().unwrap();
        assert_eq!(back, vec![c.clone(), b.clone(), a.clone()], "newest first");
        assert_eq!(
            Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 2, true).list(),
            back,
            "saved"
        );
        let mut got = store.covers();
        got.sort();
        let mut want = vec![(a.key(), cover(1)), (c.key(), cover(3))];
        want.sort();
        assert_eq!(got, want, "b never had one");
        assert_eq!(names(&covers).len(), 2);
        assert_eq!(store.undo_remove().unwrap(), back);
    }

    #[test]
    fn a_second_removal_replaces_what_undo_would_put_back() {
        let d = dir("cover-replace");
        let (store, covers) = with_covers(&d);
        let (a, b) = (fav("a", "", None, 1), fav("b", "", None, 2));
        store.add(a.clone(), Some(cover(1))).unwrap();
        store.add(b.clone(), Some(cover(2))).unwrap();
        store.remove(&[a.key()]).unwrap();
        store.remove(&[b.key()]).unwrap();
        assert_eq!(store.undo_remove().unwrap(), vec![b.clone()]);
        assert_eq!(names(&covers), [cover_name(&b.key())]);
        assert_eq!(store.covers(), vec![(b.key(), cover(2))]);
    }

    #[test]
    fn forgetting_the_removal_leaves_nothing_to_undo() {
        let store = Favorites::load(None, None, 1, true);
        let a = fav("a", "", None, 1);
        store.add(a.clone(), None).unwrap();
        store.remove(&[a.key()]).unwrap();
        store.forget_removed();
        assert!(store.undo_remove().unwrap().is_empty());
    }

    #[test]
    fn undo_refuses_when_the_list_would_pass_the_cap_and_keeps_what_it_holds() {
        let d = dir("cover-cap");
        let (store, covers) = with_covers(&d);
        let a = fav("a", "", None, 1);
        store.add(a.clone(), Some(cover(1))).unwrap();
        store.remove(&[a.key()]).unwrap();
        for i in 0..MAX_FAVORITES {
            store
                .add(fav(&format!("t{i}"), "", None, 10), None)
                .unwrap();
        }
        let e = store.undo_remove().unwrap_err();
        assert!(e.contains("500"), "{e}");
        assert_eq!(store.list().len(), MAX_FAVORITES);
        assert_eq!(names(&covers), Vec::<String>::new());
        assert_eq!(store.lock().removed.len(), 1, "kept for when there is room");
    }

    #[test]
    fn merging_the_removal_back_skips_a_song_that_is_there_again() {
        let (a, b) = (fav("a", "", None, 1), fav("b", "", None, 5));
        let list = vec![fav("A", "", None, 9)];
        let removed = vec![(a, None), (b.clone(), None)];
        assert_eq!(
            merge_removed(&list, &removed).unwrap(),
            vec![list[0].clone(), b]
        );
        assert_eq!(merge_removed(&list, &[]).unwrap(), list);
    }

    fn cover_dir(d: &Dir, store_names: &[&Favorite]) -> PathBuf {
        let covers = d.0.join(COVERS);
        std::fs::create_dir_all(&covers).unwrap();
        for f in store_names {
            std::fs::write(covers.join(cover_name(&f.key())), cover(1)).unwrap();
        }
        covers
    }

    #[test]
    fn the_sweep_keeps_a_file_by_name_size_and_bytes() {
        let wanted: HashSet<String> = ["a.jpg".to_owned()].into();
        let good = cover(1);
        let keep = |name, len, bytes: Option<&[u8]>| keeps_cover(name, len, bytes, &wanted);
        assert!(keep("a.jpg", good.len() as u64, Some(&good)));
        assert!(!keep("b.jpg", good.len() as u64, Some(&good)));
        assert!(!keep("a.jpg", MAX_COVER_BYTES as u64 + 1, None));
        assert!(!keep("a.jpg", 5, Some(b"hello")));
        assert!(!keep("a.jpg", 5, None), "unreadable");
        let big = jpeg(128, 1);
        assert!(!keep("a.jpg", big.len() as u64, Some(&big)));
    }

    #[test]
    fn the_sweep_deletes_only_files_that_are_not_a_cover_of_a_favorite() {
        let d = dir("sweep");
        let list: Vec<Favorite> = (0..6).map(|i| fav(&format!("t{i}"), "", None, i)).collect();
        let json = serde_json::to_string(&File { favorites: &list }).unwrap();
        std::fs::write(d.0.join(FILE), json).unwrap();
        let covers = d.0.join(COVERS);
        std::fs::create_dir_all(&covers).unwrap();
        let name = |i: usize| covers.join(cover_name(&list[i].key()));
        let valid = cover(1);
        std::fs::write(name(0), &valid).unwrap();
        std::fs::write(covers.join("0123456789abcdef.jpg"), &valid).unwrap();
        let mut oversize = valid.clone();
        oversize.resize(MAX_COVER_BYTES + 1, 0);
        std::fs::write(name(1), oversize).unwrap();
        std::fs::write(name(2), b"GIF89a not a jpeg").unwrap();
        std::fs::write(name(3), jpeg(128, 2)).unwrap();
        std::fs::create_dir_all(covers.join("folder")).unwrap();
        std::fs::write(covers.join("folder").join("x.jpg"), &valid).unwrap();
        std::fs::create_dir_all(name(4)).unwrap();
        std::fs::write(covers.join("left.jpg.1234.tmp"), &valid).unwrap();
        let outside = d.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.jpg"), &valid).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.jpg"), name(5)).unwrap();
            std::os::unix::fs::symlink(&outside, covers.join("dirlink")).unwrap();
        }
        let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, true);
        assert_eq!(store.take_notice(), None);
        let base = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        let mut left = vec![cover_name(&list[0].key()), "folder".into(), base(name(4))];
        #[cfg(unix)]
        left.extend(["dirlink".to_owned(), base(name(5))]);
        left.sort();
        assert_eq!(names(&covers), left, "folders and links stay, unfollowed");
        assert_eq!(
            names(&covers.join("folder")),
            ["x.jpg"],
            "never descended into"
        );
        assert_eq!(std::fs::read(name(0)).unwrap(), valid);
        assert_eq!(names(&outside), ["secret.jpg"]);
        let covers_read: Vec<String> = store.covers().into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            covers_read,
            [list[0].key()],
            "a link is never read as a cover"
        );
    }

    fn tree(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(at) = todo.pop() {
            for e in std::fs::read_dir(&at).unwrap() {
                let p = e.unwrap().path();
                out.push(p.strip_prefix(dir).unwrap().to_string_lossy().into_owned());
                if std::fs::symlink_metadata(&p).unwrap().is_dir() {
                    todo.push(p);
                }
            }
        }
        out.sort();
        out
    }

    fn sweep_bait(d: &Dir) -> PathBuf {
        let out = d.0.join("outside");
        std::fs::create_dir_all(out.join("sub")).unwrap();
        std::fs::write(out.join("notes.txt"), b"mine").unwrap();
        std::fs::write(out.join("0123456789abcdef.jpg"), cover(1)).unwrap();
        std::fs::write(out.join("sub").join("photo.jpg"), jpeg(128, 3)).unwrap();
        out
    }

    #[cfg(unix)]
    #[test]
    fn a_covers_folder_that_is_a_link_is_refused_and_nothing_outside_is_removed() {
        let d = dir("covers-link");
        let out = sweep_bait(&d);
        let before = tree(&out);
        let covers = d.0.join(COVERS);
        std::os::unix::fs::symlink(&out, &covers).unwrap();
        let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, true);
        assert_eq!(
            tree(&out),
            before,
            "the sweep never reaches through the link"
        );
        let a = fav("a", "", None, 1);
        store.add(a.clone(), Some(cover(2))).unwrap();
        assert_eq!(tree(&out), before, "no cover is written through it");
        assert!(store.covers().is_empty());
        store.remove(&[a.key()]).unwrap();
        assert_eq!(tree(&out), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_swapped_in_for_the_folder_during_load_is_never_followed() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let d = dir("covers-race");
        let out = sweep_bait(&d);
        let before = tree(&out);
        let covers = d.0.join(COVERS);
        std::fs::create_dir(&covers).unwrap();
        std::fs::write(d.0.join(FILE), r#"{"favorites":[]}"#).unwrap();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let swapper = {
            let (covers, aside, out) = (covers.clone(), d.0.join("aside"), out.clone());
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut swaps = 0u32;
                while !stop.load(Ordering::Relaxed) {
                    std::fs::rename(&covers, &aside).unwrap();
                    std::os::unix::fs::symlink(&out, &covers).unwrap();
                    std::fs::remove_file(&covers).unwrap();
                    std::fs::rename(&aside, &covers).unwrap();
                    swaps += 1;
                }
                swaps
            })
        };
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut loads = 0;
        while std::time::Instant::now() < end {
            Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), loads, true);
            loads += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let swaps = swapper.join().unwrap();
        assert!(loads > 100 && swaps > 100, "{loads} loads, {swaps} swaps");
        assert_eq!(tree(&out), before, "{loads} loads during {swaps} swaps");
    }

    #[cfg(windows)]
    #[test]
    fn a_covers_folder_that_is_a_junction_is_refused_and_nothing_outside_is_removed() {
        let d = dir("covers-junction");
        let out = sweep_bait(&d);
        let before = tree(&out);
        let covers = d.0.join(COVERS);
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&covers)
            .arg(&out)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, true);
        assert_eq!(tree(&out), before, "the sweep never reaches through it");
        let a = fav("a", "", None, 1);
        store.add(a.clone(), Some(cover(2))).unwrap();
        assert_eq!(tree(&out), before, "no cover is written through it");
        assert!(store.covers().is_empty());
        assert!(held::Folder::open(&covers).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_covers_folder_the_sweep_holds_cannot_be_moved_aside() {
        let d = dir("covers-held");
        let covers = d.0.join(COVERS);
        std::fs::create_dir(&covers).unwrap();
        let folder = held::Folder::open(&covers).unwrap();
        assert!(std::fs::rename(&covers, d.0.join("aside")).is_err());
        drop(folder);
        std::fs::rename(&covers, d.0.join("aside")).unwrap();
    }

    #[test]
    fn a_covers_folder_that_is_not_beside_the_file_is_refused() {
        let d = dir("covers-elsewhere");
        let out = sweep_bait(&d);
        let before = tree(&out);
        let store = Favorites::load(Some(d.0.join("app").join(FILE)), Some(out.clone()), 1, true);
        assert_eq!(tree(&out), before);
        store.add(fav("a", "", None, 1), Some(cover(2))).unwrap();
        assert_eq!(tree(&out), before);
    }

    #[test]
    fn the_sweep_runs_when_the_file_is_missing() {
        let d = dir("sweep-missing");
        let covers = cover_dir(&d, &[&fav("a", "", None, 1)]);
        Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, true);
        assert_eq!(names(&covers), Vec::<String>::new());
        std::fs::remove_dir_all(&covers).unwrap();
        Favorites::load(Some(d.0.join(FILE)), Some(covers), 2, true);
    }

    #[test]
    fn a_load_that_may_not_sweep_keeps_a_cover_no_favorite_names() {
        let d = dir("sweep-off");
        let covers = cover_dir(&d, &[&fav("a", "", None, 1)]);
        let before = names(&covers);
        assert_eq!(before.len(), 1);
        let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 1, false);
        assert!(store.list().is_empty());
        assert_eq!(names(&covers), before);
    }

    #[test]
    fn the_sweep_is_skipped_when_the_file_did_not_read_in_full() {
        let a = fav("a", "", None, 1);
        for text in [
            "{ not json",
            r#"{"favorites":[{"title":"Good","atMs":1},{"title":""}]}"#,
        ] {
            let d = dir("sweep-skipped");
            let covers = cover_dir(&d, &[&a]);
            std::fs::write(d.0.join(FILE), text).unwrap();
            let store = Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), 7, true);
            assert!(
                store
                    .take_notice()
                    .unwrap()
                    .contains("favorites.bad-7.json")
            );
            assert_eq!(names(&covers), [cover_name(&a.key())], "{text}");
        }
    }

    #[test]
    fn a_backup_keeps_its_covers_on_every_later_launch() {
        let d = dir("sweep-backup");
        let (a, b) = (fav("a", "", None, 1), fav("b", "", None, 2));
        let covers = cover_dir(&d, &[&a, &b]);
        std::fs::write(covers.join("0123456789abcdef.jpg"), cover(1)).unwrap();
        let backup = serde_json::to_string(&File {
            favorites: std::slice::from_ref(&a),
        })
        .unwrap();
        std::fs::write(d.0.join("favorites.bad-5.json"), backup).unwrap();
        let file = serde_json::to_string(&File {
            favorites: std::slice::from_ref(&b),
        })
        .unwrap();
        std::fs::write(d.0.join(FILE), file).unwrap();
        for launch in 1..=2 {
            Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), launch, true);
            let mut want = vec![cover_name(&a.key()), cover_name(&b.key())];
            want.sort();
            assert_eq!(names(&covers), want, "launch {launch}");
        }
    }

    #[test]
    fn a_backup_that_does_not_read_stops_the_sweep() {
        let d = dir("sweep-bad-backup");
        let a = fav("a", "", None, 1);
        let covers = cover_dir(&d, &[&a]);
        std::fs::write(covers.join("0123456789abcdef.jpg"), cover(1)).unwrap();
        std::fs::write(d.0.join(FILE), "{ not json").unwrap();
        for launch in 1..=3 {
            Favorites::load(Some(d.0.join(FILE)), Some(covers.clone()), launch, true);
            assert_eq!(names(&covers).len(), 2, "launch {launch}");
        }
        assert!(d.0.join("favorites.bad-1.json").exists() && !d.0.join(FILE).exists());
    }

    #[test]
    fn a_file_that_cannot_be_saved_has_no_covers() {
        let d = dir("sweep-nosave");
        let covers = cover_dir(&d, &[&fav("a", "", None, 1)]);
        let store = Favorites::load(None, Some(covers.clone()), 1, true);
        store.add(fav("b", "", None, 2), Some(cover(1))).unwrap();
        assert_eq!(names(&covers).len(), 1, "nothing swept, nothing written");
        assert!(store.covers().is_empty());
    }

    #[test]
    fn only_favorites_with_a_good_cover_file_have_a_cover() {
        let d = dir("covers-list");
        let (store, covers) = with_covers(&d);
        let (good, none, bad) = (
            fav("good", "", None, 1),
            fav("none", "", None, 2),
            fav("bad", "", None, 3),
        );
        store.add(good.clone(), Some(cover(1))).unwrap();
        store.add(none, None).unwrap();
        store.add(bad.clone(), Some(cover(2))).unwrap();
        std::fs::write(covers.join(cover_name(&bad.key())), jpeg(128, 3)).unwrap();
        assert_eq!(store.covers(), vec![(good.key(), cover(1))]);
        let urls = cover_urls(store.covers());
        let url = &urls[&good.key()];
        assert!(url.starts_with("data:image/jpeg;base64,/9j/"), "{url}");
    }

    #[test]
    fn copy_text_has_a_line_a_favorite_in_the_order_given() {
        let list = vec![
            fav("Night Drive", "Mosh Test", None, 3),
            fav("audio", "", None, 2),
            fav("Second Wind", "Ann", None, 1),
        ];
        let key = |i: usize| list[i].key();
        assert_eq!(
            copy_text(&list, &[key(2), key(1), key(0)]),
            "Second Wind by Ann\naudio\nNight Drive by Mosh Test"
        );
        assert_eq!(copy_text(&list, &[key(1), "nope".into()]), "audio");
        assert_eq!(copy_text(&list, &[]), "");
    }

    #[test]
    fn the_stage_gives_art_only_for_the_live_song_the_ui_favorited() {
        let art = Art(vec![1, 2, 3]);
        let (s, shown) = live_room_with_art("Night Drive", Some(art.clone()));
        let same = song_in("night  DRIVE", "Mosh Test", None);
        assert_eq!(stage_art(&s, &shown, &same), Some(art));
        let moved_on = song_in("Second Wind", "Mosh Test", None);
        assert_eq!(stage_art(&s, &shown, &moved_on), None);
        let queued = song_in("Night Drive", "Mosh Test", Some(0));
        assert_eq!(stage_art(&s, &shown, &queued), None, "not a queue entry");
        assert_eq!(stage_art(&s, &Shown::new(), &same), None, "nothing shown");
        let (s, shown) = live_room("Night Drive");
        assert_eq!(stage_art(&s, &shown, &same), None, "a song with no art");
    }
}
