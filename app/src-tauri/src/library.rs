//! The user's library: songs AudioMosh downloaded for them, kept after they play, and audio files
//! on this computer that they added. One JSON index and one folder of kept downloads, both in the
//! app's local data folder. Nothing here goes on the wire, and no path in it comes from a peer:
//! local paths come from the user's file dialog, downloads from links the user pasted.
//!
//! Loading reads the index entry by entry, as `settings.rs` reads its fields: an entry that fails
//! a check is dropped alone, and a file that held one is kept aside under a new name, never
//! deleted. A kept download's file is deleted only when the user removes its entry, and only once
//! the queue and its playback have let go of it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use mosh_audio::file::FileSource;
use mosh_core::wire::{MAX_TITLE_CHARS, clean_text};
use mosh_engine::fetch::{Fetched, MediaUrl, copy_kept, is_media_ext};
use mosh_engine::{KeptTrack, TrackHold};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{MAX_PATH_CHARS, Res, file_name, local_file};
use crate::files::{beside_identity, owns_app_folders, write_private};

/// More songs than anyone keeps, and few enough that a listing stays quick.
pub const MAX_ENTRIES: usize = 5000;
/// The index is at most this big on disk. A typical entry takes about 400 bytes.
pub const MAX_FILE: usize = 8 * 1024 * 1024;
/// A kept download's file name: a random hex stem and a media extension.
const MAX_FILE_NAME: usize = 64;
/// At most this many files are added in one call.
pub const MAX_ADD: usize = 1000;
const INDEX_VERSION: u32 = 1;
/// Ids stay exact as JavaScript numbers, which the panel sends back.
const MAX_ID: u64 = (1 << 53) - 1;

/// Where an entry's audio lives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
    /// A download AudioMosh kept: `file` is a bare name in the library folder, and `url` the
    /// link it came from, kept on this machine only to find it again.
    Download { file: String, url: String },
    /// A file the local user picked, by its absolute path. Never copied, never deleted.
    Local { path: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<u32>,
    /// The size when the entry was added. Listings read the file's size again.
    pub bytes: u64,
    pub added_ms: u64,
    pub played_ms: Option<u64>,
    pub source: Source,
}

#[derive(Serialize)]
struct Index<'a> {
    v: u32,
    entries: &'a [Entry],
}

/// A title or an artist as the index keeps it: cleaned for the wire, at most 128 characters,
/// with no space at either end (a cut can leave one). None when nothing is left.
fn text(s: &str) -> Option<String> {
    let t = clean_text(s, MAX_TITLE_CHARS);
    let t = t.trim_end();
    (!t.is_empty()).then(|| t.to_owned())
}

/// A title or an artist that [`text`] leaves unchanged.
fn text_ok(s: &str) -> bool {
    text(s).as_deref() == Some(s)
}

/// A name `keep` gives a kept download: 16 hex digits and a media extension.
fn kept_name(name: &str) -> bool {
    file_name_ok(name)
        && name.split_once('.').is_some_and(|(stem, _)| {
            stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// A kept download's name in the library folder: ASCII letters, digits, `-` and `_`, then one
/// `.` and a media extension. Never a path, so a removal cannot reach outside the folder.
pub fn file_name_ok(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    name.len() <= MAX_FILE_NAME
        && !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && is_media_ext(ext)
}

fn local_path_ok(path: &str) -> bool {
    !path.is_empty()
        && path.chars().count() <= MAX_PATH_CHARS
        && !path.contains('\0')
        && Path::new(path).is_absolute()
}

fn url_ok(url: &str) -> bool {
    MediaUrl::parse(url).is_ok()
}

/// One entry of the index, or None when a field it needs fails its check. Optional fields that
/// fail take their default, so an odd length costs only the length.
fn entry(v: &Value) -> Option<Entry> {
    let o = v.as_object()?;
    let text = |k: &str| o.get(k).and_then(Value::as_str).filter(|t| text_ok(t));
    let source = o.get("source")?.as_object()?;
    let field = |k: &str| source.get(k).and_then(Value::as_str);
    let source = match field("kind")? {
        "download" => Source::Download {
            file: field("file").filter(|f| file_name_ok(f))?.to_owned(),
            url: field("url").filter(|u| url_ok(u))?.to_owned(),
        },
        "local" => Source::Local {
            path: field("path").filter(|p| local_path_ok(p))?.to_owned(),
        },
        _ => return None,
    };
    Some(Entry {
        id: o
            .get("id")?
            .as_u64()
            .filter(|id| (1..=MAX_ID).contains(id))?,
        title: text("title")?.to_owned(),
        artist: text("artist").map(str::to_owned),
        duration_ms: o
            .get("durationMs")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0),
        bytes: o.get("bytes").and_then(Value::as_u64).unwrap_or(0),
        added_ms: o.get("addedMs").and_then(Value::as_u64).unwrap_or(0),
        played_ms: o.get("playedMs").and_then(Value::as_u64),
        source,
    })
}

/// Whether `e` reads back from the index as it is: the app never saves an entry its own load
/// would drop.
fn loads_back(e: &Entry) -> bool {
    serde_json::to_value(e)
        .ok()
        .and_then(|v| entry(&v))
        .is_some_and(|back| back == *e)
}

/// What a read of the index kept, and how many entries it could not keep.
#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    pub dropped: usize,
}

/// Reads an index. None when the text is not a JSON object at all. Entries that fail a check, or
/// repeat an id, a kept file or a local path, or come after the first [`MAX_ENTRIES`], are
/// dropped and counted. Unknown fields are ignored.
pub fn parse(text: &str) -> Option<Parsed> {
    // Some editors start a UTF-8 file with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let items: &[Value] = match obj.get("entries") {
        None => &[],
        Some(Value::Array(a)) => a,
        // A list that is not a list holds entries that cannot be read.
        Some(_) => {
            return Some(Parsed {
                entries: Vec::new(),
                dropped: 1,
            });
        }
    };
    let (mut ids, mut files, mut paths) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut entries = Vec::new();
    for e in items.iter().filter_map(entry) {
        if entries.len() == MAX_ENTRIES || !ids.insert(e.id) {
            continue;
        }
        let unique = match &e.source {
            Source::Download { file, .. } => files.insert(file.clone()),
            Source::Local { path } => paths.insert(path.clone()),
        };
        if unique {
            entries.push(e);
        } else {
            ids.remove(&e.id);
        }
    }
    let dropped = items.len() - entries.len();
    Some(Parsed { entries, dropped })
}

/// The index as it is saved, or why it cannot be.
fn encode(entries: &[Entry]) -> Res<Vec<u8>> {
    if entries.len() > MAX_ENTRIES {
        return Err(format!(
            "Your library is full: it holds at most {MAX_ENTRIES} songs."
        ));
    }
    let bytes = serde_json::to_vec_pretty(&Index {
        v: INDEX_VERSION,
        entries,
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE {
        return Err("Your library is full. Remove some songs to add more.".into());
    }
    Ok(bytes)
}

/// A free name beside `path` for an index it could not read: `library.bad-<secs>.json`, with a
/// count after the time if that name is taken, so one backup never replaces another.
fn backup_path(path: &Path, now_secs: u64) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "library".into());
    (1..)
        .map(|n| {
            let tail = if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            };
            path.with_file_name(format!("{stem}.bad-{now_secs}{tail}.json"))
        })
        .find(|p| !p.exists())
        .expect("some count is free")
}

/// The file's bytes, unless it holds more than [`MAX_FILE`].
fn read_capped(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() <= MAX_FILE).then_some(bytes))
}

/// What a file is now: its size when it is a regular file, else None. Follows links.
fn regular_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

/// Keeps a queued library file alive. One per entry, shared by every queued copy of it: when the
/// last one drops and the entry was removed meanwhile, a kept download's file goes with it.
struct Hold {
    id: u64,
    /// The kept download's file. None for a local file, which is never deleted.
    file: Option<PathBuf>,
    removed: AtomicBool,
    library: Weak<Shared>,
}

impl TrackHold for Hold {
    /// Records the time on a blocking thread: the queue task that calls this must not wait for
    /// the disk.
    fn playing(&self) {
        let (library, id) = (self.library.clone(), self.id);
        let record = move || {
            if let Some(l) = library.upgrade() {
                l.played(id, crate::recent::now_ms());
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => drop(rt.spawn_blocking(record)),
            Err(_) => drop(std::thread::spawn(record)),
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if self.removed.load(Ordering::Acquire)
            && let Some(f) = &self.file
        {
            let _ = std::fs::remove_file(f);
        }
    }
}

struct Inner {
    entries: Vec<Entry>,
    /// Counts the changes saved since the app started, so the panel can tell an older list from
    /// a newer one whatever order they arrive in.
    generation: u64,
    next_id: u64,
    holds: HashMap<u64, Weak<Hold>>,
}

struct Shared {
    /// None when changes cannot be saved: no data folder, or an index that could not be read or
    /// kept aside, which a save would overwrite.
    index: Option<PathBuf>,
    /// Where kept downloads go. None whenever `index` is None, so no file is kept that the index
    /// cannot name.
    dir: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// What went wrong at load, or a download that could not be kept, for the panel to say once.
    notice: Mutex<Option<String>>,
    /// Tells an open panel to list again after a change it did not ask for.
    changed: Box<dyn Fn() + Send + Sync>,
}

/// The library, shared by the commands, the link fetch and the queue's holds.
#[derive(Clone)]
pub struct Library(Arc<Shared>);

/// What became of a download the library was asked to keep.
pub enum Kept {
    /// Kept: queue this.
    Track(KeptTrack),
    /// Not kept, still temporary: queue it as before.
    Temporary(Fetched),
    /// Kept, but it does not play, so it was deleted again. The message says why.
    Failed(String),
}

/// One entry as the panel shows it. A local file shows its own name, never its folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    pub id: u64,
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<u32>,
    /// The size on disk now, else the size last seen.
    pub bytes: u64,
    pub added_ms: u64,
    pub played_ms: Option<u64>,
    /// "download" or "local".
    pub kind: &'static str,
    /// "YouTube", a link's host, or "File".
    pub source: String,
    /// A local file's own name.
    pub file_name: Option<String>,
    /// The file is gone, or is no longer a regular file.
    pub missing: bool,
    /// For a download: its link's id (`favorites::link_key`), never the link, so a queue row can
    /// tell whether its link is here. None for a local file.
    pub link_key: Option<crate::favorites::LinkKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    /// The newest first.
    pub entries: Vec<EntryView>,
    /// Every entry whose file is there.
    pub total_bytes: u64,
    /// The kept downloads whose file is there: what a limit counts.
    pub download_bytes: u64,
    /// Whether downloads can be kept at all: there is a folder and the index saves.
    pub can_keep: bool,
    /// What went wrong, once.
    pub notice: Option<String>,
    /// The changes saved before this list was taken: a list with a lower number is older.
    pub generation: u64,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn say(&self, notice: String) {
        eprintln!("mosh: {notice}");
        *self.notice.lock().unwrap_or_else(|e| e.into_inner()) = Some(notice);
    }

    /// Applies `f` to a copy of the entries and saves it. A change that would not fit, or a
    /// failed save, changes nothing.
    fn change<R>(&self, inner: &mut Inner, f: impl FnOnce(&mut Vec<Entry>) -> R) -> Res<R> {
        let mut entries = inner.entries.clone();
        let r = f(&mut entries);
        let bytes = encode(&entries)?;
        if let Some(path) = &self.index {
            write_private(path, &bytes)
                .map_err(|e| format!("AudioMosh could not save your library: {e}"))?;
        }
        inner.entries = entries;
        inner.generation += 1;
        Ok(r)
    }

    fn played(&self, id: u64, now_ms: u64) {
        let mut inner = self.lock();
        // A loop starts its entry again every play, as often as once a second for a short clip:
        // the index is saved and the panel lists again at most once a minute per entry.
        // A removed entry still loops until the queue lets go of it: there is nothing to record.
        let Some(entry) = inner.entries.iter().find(|e| e.id == id) else {
            return;
        };
        let ago = entry.played_ms.and_then(|t| now_ms.checked_sub(t));
        if ago.is_some_and(|ago| ago < PLAYED_EVERY_MS) {
            return;
        }
        let r = self.change(&mut inner, |entries| {
            if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
                e.played_ms = Some(now_ms);
            }
        });
        drop(inner);
        match r {
            Ok(()) => (self.changed)(),
            Err(e) => eprintln!("mosh: {e}"),
        }
    }

    /// Whether `e` is a download of the link `key` whose file is there.
    fn holds_link(&self, e: &Entry, key: &str) -> bool {
        matches!(&e.source, Source::Download { url, .. } if same_key(url, key))
            && self
                .path_of(&e.source)
                .and_then(|p| regular_size(&p))
                .is_some()
    }

    fn path_of(&self, source: &Source) -> Option<PathBuf> {
        match source {
            Source::Download { file, .. } => self.dir.as_ref().map(|d| d.join(file)),
            Source::Local { path } => Some(PathBuf::from(path)),
        }
    }

    /// The entry's one hold, made when no queued copy holds it yet.
    fn hold(self: &Arc<Self>, inner: &mut Inner, entry: &Entry) -> Arc<Hold> {
        inner.holds.retain(|_, h| h.strong_count() > 0);
        if let Some(h) = inner.holds.get(&entry.id).and_then(Weak::upgrade) {
            return h;
        }
        let file = match &entry.source {
            Source::Download { .. } => self.path_of(&entry.source),
            Source::Local { .. } => None,
        };
        let h = Arc::new(Hold {
            id: entry.id,
            file,
            removed: AtomicBool::new(false),
            library: Arc::downgrade(self),
        });
        inner.holds.insert(entry.id, Arc::downgrade(&h));
        h
    }

    fn track(self: &Arc<Self>, inner: &mut Inner, entry: &Entry, path: PathBuf) -> KeptTrack {
        KeptTrack {
            path,
            title: Some(entry.title.clone()),
            duration_ms: entry.duration_ms,
            hold: self.hold(inner, entry),
            origin: origin(entry),
        }
    }
}

impl Library {
    /// Loads the index at `index` and keeps downloads in `dir`. `now_secs` names the backup of
    /// an index that cannot be read. With `sweep`, deletes the kept files nothing names (see
    /// [`sweep`]). `changed` runs after a change the panel did not ask for.
    pub fn open(
        index: Option<PathBuf>,
        dir: Option<PathBuf>,
        now_secs: u64,
        sweep: bool,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Library {
        let (index, entries, notice) = load(index, now_secs);
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let dir = dir.filter(|_| index.is_some());
        if let (true, Some(d), Some(i)) = (sweep, &dir, &index) {
            self::sweep(d, i, &entries);
        }
        if let Some(n) = &notice {
            eprintln!("mosh: {n}");
        }
        Library(Arc::new(Shared {
            index,
            dir,
            inner: Mutex::new(Inner {
                entries,
                generation: 0,
                next_id,
                holds: HashMap::new(),
            }),
            notice: Mutex::new(notice),
            changed: Box::new(changed),
        }))
    }

    fn take_notice(&self) -> Option<String> {
        self.0
            .notice
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Every entry, the newest first, with each file's size read again. Blocks on the file
    /// system.
    pub fn list(&self) -> LibraryView {
        let (entries, generation) = {
            let inner = self.0.lock();
            (inner.entries.clone(), inner.generation)
        };
        let mut view = LibraryView {
            entries: Vec::with_capacity(entries.len()),
            total_bytes: 0,
            download_bytes: 0,
            can_keep: self.0.dir.is_some(),
            notice: self.take_notice(),
            generation,
        };
        for e in entries.into_iter().rev() {
            let size = self.0.path_of(&e.source).and_then(|p| regular_size(&p));
            let (kind, source, name, link_key) = match &e.source {
                Source::Download { url, .. } => {
                    let parsed = MediaUrl::parse(url);
                    (
                        "download",
                        parsed
                            .as_ref()
                            .map_or_else(|_| "Link".into(), |u| u.source_name()),
                        None,
                        parsed.is_ok().then(|| crate::favorites::link_key(url)),
                    )
                }
                Source::Local { path } => (
                    "local",
                    "File".into(),
                    Some(file_name(Path::new(path))),
                    None,
                ),
            };
            if let Some(n) = size {
                view.total_bytes += n;
                if kind == "download" {
                    view.download_bytes += n;
                }
            }
            view.entries.push(EntryView {
                id: e.id,
                title: e.title,
                artist: e.artist,
                duration_ms: e.duration_ms,
                bytes: size.unwrap_or(e.bytes),
                added_ms: e.added_ms,
                played_ms: e.played_ms,
                kind,
                source,
                file_name: name,
                missing: size.is_none(),
                link_key,
            });
        }
        view
    }

    /// The kept download of `url`, when one is in the library and its file is there. Blocks on
    /// the file system.
    pub fn find_link(&self, url: &MediaUrl) -> Option<KeptTrack> {
        let key = url.library_key();
        let mut inner = self.0.lock();
        let entry = inner
            .entries
            .iter()
            .rev()
            .filter(|e| matches!(&e.source, Source::Download { url, .. } if same_key(url, &key)))
            .find(|e| {
                self.0
                    .path_of(&e.source)
                    .is_some_and(|p| regular_size(&p).is_some())
            })
            .cloned()?;
        let path = self.0.path_of(&entry.source)?;
        Some(self.0.track(&mut inner, &entry, path))
    }

    /// Keeps a download of `url`: moves it into the library folder, checks that it plays, and
    /// adds its entry, which replaces one of the same link whose file is gone. A link listed in
    /// the meantime gives that entry's file, and the new one goes. Blocks on the file system.
    pub fn keep(&self, fetched: Fetched, url: &MediaUrl, now_ms: u64) -> Kept {
        let Some(dir) = self.0.dir.clone() else {
            return Kept::Temporary(fetched);
        };
        // A link that percent-encodes past the limit cannot be stored to find it again.
        let stored = url_string(url);
        if !url_ok(&stored) {
            return Kept::Temporary(fetched);
        }
        let full = {
            let inner = self.0.lock();
            inner.entries.len() >= MAX_ENTRIES || inner.next_id > MAX_ID
        };
        if full {
            self.0.say(format!(
                "Your library is full, so a download was not kept. It holds at most {MAX_ENTRIES} songs."
            ));
            return Kept::Temporary(fetched);
        }
        let (title, artist, fallback, duration_ms) = (
            fetched.title().map(str::to_owned),
            fetched.artist().map(str::to_owned),
            fetched.fallback_title().to_owned(),
            fetched.duration_ms(),
        );
        let path = match fetched.keep_in(&dir) {
            Ok(p) => p,
            Err(back) => {
                let (fetched, e) = *back;
                if e.kind() != std::io::ErrorKind::InvalidData {
                    eprintln!("mosh: cannot keep a download: {e}");
                }
                return Kept::Temporary(fetched);
            }
        };
        let key = url.library_key();
        let meta = Fresh {
            path: &path,
            url: stored,
            key: &key,
            artist,
            duration_ms,
            now_ms,
        };
        let shared = &self.0;
        let title = |file: &FileSource| {
            [
                title,
                tagged_title(file),
                Some(fallback),
                Some(file.title()),
            ]
            .into_iter()
            .flatten()
            .find_map(|t| text(&t))
        };
        match self.add_download(meta, title) {
            Added::Unplayable(why) => Kept::Failed(why),
            Added::Already(entry, mut inner) => {
                let _ = std::fs::remove_file(&path);
                let held = shared
                    .path_of(&entry.source)
                    .expect("a listed download has a path");
                Kept::Track(shared.track(&mut inner, &entry, held))
            }
            Added::Listed(entry, mut inner) => {
                let track = shared.track(&mut inner, &entry, path);
                drop(inner);
                (shared.changed)();
                Kept::Track(track)
            }
            Added::Refused(entry, e) => {
                shared.say(format!("{e} The download was not kept."));
                // Still queued, then deleted once the queue lets go, like a temporary file.
                let hold = Arc::new(Hold {
                    id: entry.id,
                    file: Some(path.clone()),
                    removed: AtomicBool::new(true),
                    library: Weak::new(),
                });
                Kept::Track(KeptTrack {
                    path,
                    origin: origin(&entry),
                    title: Some(entry.title),
                    duration_ms: entry.duration_ms,
                    hold,
                })
            }
        }
    }

    /// Lists the new file `fresh.path`, a download of `fresh.url`: checks that it plays (else
    /// deletes it), makes its entry and saves it, replacing an entry of the same link whose
    /// file is gone. `title` picks the title from the file's tags and what the caller knows. The
    /// file stays where it is on a refusal: the caller decides what becomes of it. Blocks on the
    /// file system.
    fn add_download(
        &self,
        fresh: Fresh<'_>,
        title: impl FnOnce(&FileSource) -> Option<String>,
    ) -> Added<'_> {
        let file = match FileSource::open(fresh.path) {
            Ok(f) => f,
            Err(e) => {
                let _ = std::fs::remove_file(fresh.path);
                return Added::Unplayable(e.to_string());
            }
        };
        let name = fresh
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = title(&file).unwrap_or_else(|| UNTITLED.into());
        let artist = fresh
            .artist
            .or_else(|| file.artist().map(str::to_owned))
            .and_then(|a| text(&a));
        let duration_ms = fresh
            .duration_ms
            .or(file.duration_ms())
            .filter(|&ms| ms > 0);
        drop(file);
        let mut inner = self.0.lock();
        // Another keep or a paste may have listed the link while the file was copied.
        if let Some(held) = inner
            .entries
            .iter()
            .find(|e| self.0.holds_link(e, fresh.key))
            .cloned()
        {
            return Added::Already(held, inner);
        }
        let id = inner.next_id;
        let entry = Entry {
            id,
            title,
            artist,
            duration_ms,
            bytes: regular_size(fresh.path).unwrap_or(0),
            added_ms: fresh.now_ms,
            played_ms: None,
            source: Source::Download {
                file: name,
                url: fresh.url,
            },
        };
        let shared = &self.0;
        let added = if !loads_back(&entry) {
            Err("This download cannot be listed.".to_owned())
        } else {
            shared.change(&mut inner, |entries| {
                // An entry of the same link whose file is gone gives way to the new download.
                entries.retain(|e| match &e.source {
                    Source::Download { url, .. } if same_key(url, fresh.key) => {
                        shared.holds_link(e, fresh.key)
                    }
                    _ => true,
                });
                entries.push(entry.clone());
            })
        };
        match added {
            Ok(()) => {
                inner.next_id += 1;
                Added::Listed(entry, inner)
            }
            Err(e) => Added::Refused(entry, e),
        }
    }

    /// Keeps a copy of my queued download. Copies, because the playback thread holds the original
    /// open and Windows cannot rename an open file. A link the library already holds is a success
    /// that adds nothing. Refusals name no path and no link. Blocks on the file system.
    pub fn keep_queued(&self, d: &DownloadToKeep<'_>, now_ms: u64) -> Res<()> {
        let Some(dir) = self.0.dir.clone() else {
            return Err("Your library cannot be saved on this computer.".into());
        };
        let url = MediaUrl::parse(d.origin).map_err(|_| "That link cannot be kept.")?;
        // A link that percent-encodes past the limit cannot be stored to find it again.
        let stored = url_string(&url);
        if !url_ok(&stored) {
            return Err("That link is too long to keep.".into());
        }
        let key = url.library_key();
        {
            let inner = self.0.lock();
            if inner.entries.iter().any(|e| self.0.holds_link(e, &key)) {
                return Ok(());
            }
            if inner.entries.len() >= MAX_ENTRIES || inner.next_id > MAX_ID {
                return Err(format!(
                    "Your library is full. It holds at most {MAX_ENTRIES} songs."
                ));
            }
        }
        let path = copy_kept(d.path, d.ext, &dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData {
                "AudioMosh cannot tell what format this song is, so it cannot keep it.".to_owned()
            } else {
                format!("AudioMosh could not copy the song ({}).", e.kind())
            }
        })?;
        let fresh = Fresh {
            path: &path,
            url: stored,
            key: &key,
            artist: d.artist.map(str::to_owned),
            duration_ms: d.duration_ms,
            now_ms,
        };
        let title = |file: &FileSource| {
            [Some(d.title.to_owned()), tagged_title(file)]
                .into_iter()
                .flatten()
                .find_map(|t| text(&t))
        };
        match self.add_download(fresh, title) {
            Added::Listed(_, inner) => {
                drop(inner);
                (self.0.changed)();
                Ok(())
            }
            Added::Already(_, inner) => {
                drop(inner);
                let _ = std::fs::remove_file(&path);
                Ok(())
            }
            Added::Unplayable(why) => Err(format!("The copy does not play: {why}")),
            Added::Refused(_, why) => {
                let _ = std::fs::remove_file(&path);
                Err(why)
            }
        }
    }

    /// Adds files from this machine that the local user picked. Returns one readable line per
    /// file that was not added; each names the file, never its folder. Blocks on the file system.
    pub fn add_files(&self, paths: Vec<String>, now_ms: u64) -> Res<Vec<String>> {
        if paths.len() > MAX_ADD {
            return Err(format!("Add at most {MAX_ADD} files at a time."));
        }
        let mut failed = Vec::new();
        let mut new: Vec<(String, Entry)> = Vec::new();
        let mut picked = HashSet::new();
        for raw in paths {
            let path = match local_file(&raw) {
                Ok(p) => p,
                Err(line) => {
                    failed.push(line);
                    continue;
                }
            };
            let name = file_name(&path);
            // `local_file` checked the length, NUL and that it is absolute.
            if !picked.insert(raw.clone()) {
                failed.push(format!("{name} is already in your library."));
                continue;
            }
            let file = match FileSource::open(&path) {
                Ok(f) => f,
                Err(e) => {
                    failed.push(format!("{name}: {e}"));
                    continue;
                }
            };
            let e = Entry {
                id: 1,
                title: text(&file.title())
                    .or_else(|| text(&name))
                    .unwrap_or_else(|| UNTITLED.into()),
                artist: file.artist().and_then(text),
                duration_ms: file.duration_ms().filter(|&ms| ms > 0),
                bytes: regular_size(&path).unwrap_or(0),
                added_ms: now_ms,
                played_ms: None,
                source: Source::Local { path: raw },
            };
            if loads_back(&e) {
                new.push((name, e));
            } else {
                failed.push(format!("{name} cannot be listed."));
            }
        }
        if new.is_empty() {
            return Ok(failed);
        }
        // Checked under the lock that the save holds, so two adds at once never list a file twice.
        let mut inner = self.0.lock();
        let have: HashSet<&str> = inner
            .entries
            .iter()
            .filter_map(|e| match &e.source {
                Source::Local { path } => Some(path.as_str()),
                Source::Download { .. } => None,
            })
            .collect();
        let mut fresh = Vec::new();
        for (name, e) in new {
            match &e.source {
                Source::Local { path } if have.contains(path.as_str()) => {
                    failed.push(format!("{name} is already in your library."));
                }
                _ => fresh.push(e),
            }
        }
        drop(have);
        if fresh.is_empty() {
            return Ok(failed);
        }
        let first = inner.next_id;
        let count = fresh.len() as u64;
        if first + count - 1 > MAX_ID {
            return Err(format!(
                "Your library is full: it holds at most {MAX_ENTRIES} songs."
            ));
        }
        for (n, e) in fresh.iter_mut().enumerate() {
            e.id = first + n as u64;
        }
        self.0.change(&mut inner, |entries| entries.extend(fresh))?;
        inner.next_id += count;
        Ok(failed)
    }

    /// Removes entries. A kept download's file is deleted, at once or, while the queue holds it,
    /// when the queue lets go. A local file is only forgotten. The index is saved first, so a
    /// failed save deletes nothing. Blocks on the file system.
    pub fn remove(&self, ids: &[u64]) -> Res<usize> {
        let ids: HashSet<u64> = ids.iter().copied().collect();
        let mut inner = self.0.lock();
        let gone = self.0.change(&mut inner, |entries| {
            let (gone, kept): (Vec<_>, Vec<_>) =
                entries.drain(..).partition(|e| ids.contains(&e.id));
            *entries = kept;
            gone
        })?;
        for e in &gone {
            let Source::Download { .. } = e.source else {
                continue;
            };
            match inner.holds.get(&e.id).and_then(Weak::upgrade) {
                Some(h) => h.removed.store(true, Ordering::Release),
                None => {
                    if let Some(p) = self.0.path_of(&e.source) {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }
        Ok(gone.len())
    }

    /// The entry `id` to queue, or a readable line when it cannot be. Blocks on the file system.
    pub fn track(&self, id: u64) -> Result<KeptTrack, String> {
        let mut inner = self.0.lock();
        let entry = inner
            .entries
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or("That song is no longer in your library.")?;
        let path = self
            .0
            .path_of(&entry.source)
            .filter(|p| regular_size(p).is_some())
            .ok_or_else(|| format!("{}: the file is missing.", entry.title))?;
        Ok(self.0.track(&mut inner, &entry, path))
    }

    /// The titles of the entries `ids` names, for lines that say they were not queued. Blocks
    /// while a save holds the library.
    pub fn titles(&self, ids: &[u64]) -> HashMap<u64, String> {
        let inner = self.0.lock();
        inner
            .entries
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| (e.id, e.title.clone()))
            .collect()
    }

    /// The entry `id` as a favorite takes it: its link only when it is a download. Blocks while a
    /// save holds the library.
    pub fn song(&self, id: u64) -> Option<Song> {
        let inner = self.0.lock();
        let e = inner.entries.iter().find(|e| e.id == id)?;
        let url = match &e.source {
            Source::Download { url, .. } => Some(url.clone()),
            Source::Local { .. } => None,
        };
        Some(Song {
            title: e.title.clone(),
            artist: e.artist.clone().unwrap_or_default(),
            url,
        })
    }
}

#[derive(Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub url: Option<String>,
}

/// The file's own `TrackTitle` tag, not its name.
fn tagged_title(file: &FileSource) -> Option<String> {
    file.titled_by_tag().then(|| file.title())
}

/// What [`Library::add_download`] needs to list a new file.
struct Fresh<'a> {
    path: &'a Path,
    /// The link as the index stores it.
    url: String,
    /// The link's library key.
    key: &'a str,
    artist: Option<String>,
    duration_ms: Option<u32>,
    now_ms: u64,
}

enum Added<'a> {
    /// The file does not play, and was deleted.
    Unplayable(String),
    /// The link is listed already, with its file there: that entry, and the library's lock. The
    /// new file is the caller's to delete.
    Already(Entry, std::sync::MutexGuard<'a, Inner>),
    /// Listed and saved. The guard is the library's lock, so the caller can queue the entry
    /// before anything removes it.
    Listed(Entry, std::sync::MutexGuard<'a, Inner>),
    /// Not saved, and why. The file is the caller's.
    Refused(Entry, String),
}

/// A queued download to keep a copy of, as plain borrowed data.
pub struct DownloadToKeep<'a> {
    pub path: &'a Path,
    /// The decoder hint: the media's own extension.
    pub ext: Option<&'a str>,
    /// The link, as `MediaUrl::origin` gives it.
    pub origin: &'a str,
    pub title: &'a str,
    pub artist: Option<&'a str>,
    pub duration_ms: Option<u32>,
}

/// The title of a song with no title anywhere.
const UNTITLED: &str = "Untitled";

/// Deletes the files in the library folder that only `keep` could have made and that neither an
/// entry nor a kept-aside index names: a crash between keeping a file and saving its entry, a
/// removed file the queue still held when the app ended. Nothing could list, queue or remove
/// them. A file a backup of the index names stays, so restoring the backup by hand finds it. Any
/// other file is left alone, and a backup that cannot be read stops the sweep.
fn sweep(dir: &Path, index: &Path, entries: &[Entry]) {
    let Some(mut named) = backed_up_names(index) else {
        return;
    };
    named.extend(entries.iter().filter_map(|e| match &e.source {
        Source::Download { file, .. } => Some(file.clone()),
        Source::Local { .. } => None,
    }));
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    for f in files.flatten() {
        let name = f.file_name();
        let Some(name) = name.to_str() else { continue };
        if kept_name(name) && !named.contains(name) && f.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// The index's name, and the folder of saved downloads beside it. A build that reads them reads
/// them only under these names (ARCHITECTURE.md, Persisted files).
pub const FILE: &str = "library.json";
pub const DIR: &str = "library";

/// How long after a recorded play another start of the same entry saves nothing.
const PLAYED_EVERY_MS: u64 = 60_000;

/// A backup bigger than this stops the sweep rather than be read.
const MAX_BACKUP: u64 = 64 * 1024 * 1024;

/// Every kept-file name that the index's backups beside it (`library.bad-*.json`) mention,
/// read as raw bytes so a backup that is not JSON still counts. None when one cannot be read.
fn backed_up_names(index: &Path) -> Option<HashSet<String>> {
    let mut names = HashSet::new();
    let stem = index.file_stem()?;
    // A relative `MOSH_IDENTITY` puts the index in the current folder.
    let folder = index
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let prefix = format!("{}.bad-", stem.to_string_lossy());
    let files = match std::fs::read_dir(folder) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(names),
        // A folder that cannot be listed may hold a backup.
        Err(_) => return None,
    };
    for f in files.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(&prefix) && name.ends_with(".json")) {
            continue;
        }
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(f.path())
            .and_then(|file| file.take(MAX_BACKUP + 1).read_to_end(&mut bytes))
            .ok()?;
        if bytes.len() as u64 > MAX_BACKUP {
            return None;
        }
        let token = |b: &u8| b.is_ascii_alphanumeric() || *b == b'.';
        for word in bytes.split(|b| !token(b)) {
            if let Ok(w) = std::str::from_utf8(word)
                && kept_name(w)
            {
                names.insert(w.to_owned());
            }
        }
    }
    Some(names)
}

/// Whether a stored link names the same audio as `key`.
fn same_key(url: &str, key: &str) -> bool {
    MediaUrl::parse(url).is_ok_and(|u| u.library_key() == key)
}

/// The link as it is stored: the form `MediaUrl` parsed, query included.
fn url_string(url: &MediaUrl) -> String {
    url.stored()
}

/// The link a saved download came from, without its fragment, for a favorite of its queue entry.
/// None for a local file.
fn origin(entry: &Entry) -> Option<String> {
    match &entry.source {
        Source::Download { url, .. } => MediaUrl::parse(url).ok().map(|u| u.origin()),
        Source::Local { .. } => None,
    }
}

/// Reads the index, keeping aside a file that cannot be read or lost entries.
fn load(path: Option<PathBuf>, now_secs: u64) -> (Option<PathBuf>, Vec<Entry>, Option<String>) {
    let Some(path) = path else {
        return (
            None,
            Vec::new(),
            Some("AudioMosh found no folder for its library, so it keeps no downloads and forgets your library when it closes.".into()),
        );
    };
    let bytes = match read_capped(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Some(path), Vec::new(), None);
        }
        Err(e) => {
            return (
                None,
                Vec::new(),
                Some(format!(
                    "AudioMosh could not open its library ({}), so it keeps no downloads and forgets changes when it closes.",
                    e.kind()
                )),
            );
        }
        Ok(b) => b,
    };
    // Bytes that are not UTF-8 are as damaged as text that is not JSON.
    let parsed = bytes
        .as_deref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(parse);
    let (entries, lost) = match parsed {
        Some(p) if p.dropped == 0 => return (Some(path), p.entries, None),
        Some(p) => (p.entries, Some(p.dropped)),
        None => (Vec::new(), None),
    };
    // Saving would drop what did not read, so the file is kept aside first: moved when none of
    // it read, copied when some did. The copy is the bytes read, written and flushed like the
    // index, before what read is written over the index; until that write succeeds the next
    // start finds the index as it was.
    let backup = backup_path(&path, now_secs);
    let aside = match (lost, bytes.as_deref()) {
        (Some(_), Some(read)) => write_private(&backup, read),
        _ => std::fs::rename(&path, &backup),
    };
    if aside.is_ok() && lost.is_some() {
        let _ = encode(&entries).and_then(|b| write_private(&path, &b).map_err(|e| e.to_string()));
    }
    if let Err(e) = aside {
        return (
            None,
            entries,
            Some(format!(
                "AudioMosh could not read part of its library or keep it aside ({}), so it keeps no downloads and forgets changes when it closes.",
                e.kind()
            )),
        );
    }
    let kept = file_name(&backup);
    let notice = match lost {
        Some(n) => {
            let songs = if n == 1 { "1 song" } else { "some songs" };
            format!(
                "AudioMosh could not read {songs} in your library. The old file was kept as {kept}."
            )
        }
        None => format!(
            "AudioMosh could not read your library, so it starts empty. The old file was kept as {kept}."
        ),
    };
    (Some(path), entries, Some(notice))
}

/// `library.json` and the `library` folder in the app's local data folder, or beside the
/// identity key when `MOSH_IDENTITY` names one, so two instances keep their own.
pub fn paths(app: &AppHandle) -> (Option<PathBuf>, Option<PathBuf>) {
    let index = beside_identity(app.path().app_local_data_dir(), FILE);
    let dir = beside_identity(app.path().app_local_data_dir(), DIR);
    (index, dir)
}

pub fn setup(app: &AppHandle) {
    let (index, dir) = paths(app);
    let sweep = owns_app_folders();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let emitter = app.clone();
    app.manage(Library::open(index, dir, now, sweep, move || {
        let _ = emitter.emit("library://changed", ());
    }));
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn library_list(library: State<'_, Library>) -> Res<LibraryView> {
    let library = library.inner().clone();
    blocking(move || library.list()).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedView {
    /// One line per file that was not added.
    failed: Vec<String>,
    library: LibraryView,
}

/// Adds files the local user picked in the file dialog.
#[tauri::command]
pub async fn library_add_files(library: State<'_, Library>, paths: Vec<String>) -> Res<AddedView> {
    let library = library.inner().clone();
    blocking(move || {
        let failed = library.add_files(paths, crate::recent::now_ms())?;
        Ok(AddedView {
            failed,
            library: library.list(),
        })
    })
    .await?
}

#[tauri::command]
pub async fn library_remove(library: State<'_, Library>, ids: Vec<u64>) -> Res<LibraryView> {
    if ids.len() > MAX_ENTRIES {
        return Err(format!("Remove at most {MAX_ENTRIES} songs at a time."));
    }
    let library = library.inner().clone();
    blocking(move || {
        library.remove(&ids)?;
        Ok(library.list())
    })
    .await?
}

/// Queues entries, one at a time, in the order given, like `enqueue_files`. Returns one readable
/// line per entry that did not queue.
#[tauri::command]
pub async fn library_queue(
    state: State<'_, crate::commands::AppState>,
    library: State<'_, Library>,
    ids: Vec<u64>,
) -> Res<Vec<String>> {
    crate::commands::enqueue_library(&state, library.inner(), ids).await
}

/// Keeps a copy of my queued download in the library. Refuses anything but a download of mine
/// that is still queued, and does nothing for one the library already holds.
#[tauri::command]
pub async fn keep_queued(
    state: State<'_, crate::commands::AppState>,
    library: State<'_, Library>,
    entry: u32,
) -> Res<LibraryView> {
    let session = crate::commands::current_session(&state).await?;
    let library = library.inner().clone();
    blocking(move || {
        let download = session.queued_download(entry).ok_or_else(|| {
            let queued = session
                .room()
                .state()
                .borrow()
                .queue
                .iter()
                .any(|e| e.id == entry);
            if queued {
                "Only a song from a link you pasted can be kept."
            } else {
                "That song has left the queue."
            }
        })?;
        library.keep_queued(
            &DownloadToKeep {
                path: download.path(),
                ext: download.ext(),
                origin: download.origin(),
                title: &download.title,
                artist: download.artist(),
                duration_ms: download.duration_ms,
            },
            crate::recent::now_ms(),
        )?;
        Ok(library.list())
    })
    .await?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Dir(pub PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    pub(crate) fn dir(test: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("mosh-library-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    /// A library in `d`, with its index and its folder.
    pub(crate) fn open(d: &Dir, now_secs: u64) -> Library {
        Library::open(
            Some(d.0.join("library.json")),
            Some(d.0.join("library")),
            now_secs,
            true,
            || {},
        )
    }

    fn download(id: u64, file: &str, url: &str) -> Entry {
        Entry {
            id,
            title: format!("Song {id}"),
            artist: None,
            duration_ms: Some(1000),
            bytes: 10,
            added_ms: id,
            played_ms: None,
            source: Source::Download {
                file: file.into(),
                url: url.into(),
            },
        }
    }

    fn local(id: u64, path: &str) -> Entry {
        Entry {
            source: Source::Local { path: path.into() },
            ..download(id, "x.mp3", "https://example.com/")
        }
    }

    fn json(entries: &[Entry]) -> String {
        String::from_utf8(encode(entries).unwrap()).unwrap()
    }

    #[cfg(unix)]
    const ABS: &str = "/music/a.flac";
    #[cfg(windows)]
    const ABS: &str = "C:\\music\\a.flac";

    #[test]
    fn the_last_stable_release_reads_the_library_this_build_writes() {
        let d = dir("downgrade");
        let lib = Library::open(Some(d.0.join(FILE)), Some(d.0.join(DIR)), 1, false, || {});
        let mut inner = lib.0.lock();
        lib.0
            .change(&mut inner, |entries| {
                entries.push(Entry {
                    id: 1,
                    title: "Night Drive".into(),
                    artist: Some("Mosh Test".into()),
                    duration_ms: Some(215_000),
                    bytes: 3_456_789,
                    added_ms: 1_799_999_940_000,
                    played_ms: Some(1_800_000_000_000),
                    source: Source::Download {
                        file: "0123456789abcdef.m4a".into(),
                        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                    },
                });
                entries.push(Entry {
                    id: 2,
                    title: "Field Recording".into(),
                    artist: None,
                    duration_ms: None,
                    bytes: 1_234,
                    added_ms: 1_800_000_000_000,
                    played_ms: None,
                    source: Source::Local {
                        path: "/music/field-recording.flac".into(),
                    },
                });
            })
            .unwrap();
        crate::files::downgrade_fixture(FILE, &std::fs::read(d.0.join(FILE)).unwrap());
    }

    #[test]
    fn a_saved_index_reads_back_the_same() {
        let entries = vec![
            Entry {
                artist: Some("The Band".into()),
                played_ms: Some(99),
                ..download(1, "0123abcd.m4a", "https://youtu.be/dQw4w9WgXcQ?si=x")
            },
            local(2, ABS),
        ];
        let p = parse(&json(&entries)).unwrap();
        assert_eq!(
            p,
            Parsed {
                entries,
                dropped: 0
            }
        );
    }

    #[test]
    fn unknown_fields_are_ignored_and_odd_optional_fields_take_defaults() {
        let text = r#"{"v": 9, "future": [1], "entries": [
            {"id": 3, "title": "A", "artist": 7, "durationMs": -1, "bytes": "big", "addedMs": null,
             "playedMs": "now", "shiny": true,
             "source": {"kind": "download", "file": "a1.mp3", "url": "https://example.com/a.mp3", "x": 1}}
        ]}"#;
        let p = parse(text).unwrap();
        assert_eq!(p.dropped, 0);
        let e = &p.entries[0];
        assert_eq!((e.id, e.title.as_str()), (3, "A"));
        assert_eq!((e.artist.clone(), e.duration_ms, e.bytes), (None, None, 0));
        assert_eq!((e.added_ms, e.played_ms), (0, None));
        assert_eq!(
            parse("{}").unwrap(),
            Parsed {
                entries: vec![],
                dropped: 0
            }
        );
    }

    #[test]
    fn an_entry_that_fails_a_check_is_dropped_alone() {
        let good = download(1, "ok.mp3", "https://example.com/a.mp3");
        let bad = [
            // Names that would reach outside the folder, or are not media.
            download(2, "../x.mp3", "https://example.com/a.mp3"),
            download(3, "/etc/passwd", "https://example.com/a.mp3"),
            download(4, "a.exe", "https://example.com/a.mp3"),
            download(5, "a.b.mp3", "https://example.com/a.mp3"),
            download(6, ".mp3", "https://example.com/a.mp3"),
            download(
                7,
                &format!("{}.mp3", "a".repeat(61)),
                "https://example.com/a.mp3",
            ),
            download(8, "c.mp3", "file:///etc/passwd"),
            download(9, "d.mp3", "not a link"),
            local(10, "relative/a.flac"),
            local(11, ""),
            Entry {
                title: "bad\u{202e}title".into(),
                ..download(12, "e.mp3", "https://example.com/a.mp3")
            },
            Entry {
                title: "x".repeat(129),
                ..download(13, "f.mp3", "https://example.com/a.mp3")
            },
            Entry {
                title: String::new(),
                ..download(14, "g.mp3", "https://example.com/a.mp3")
            },
        ];
        let mut all = vec![good.clone()];
        all.extend(bad.iter().cloned());
        let p = parse(&json(&all)).unwrap();
        assert_eq!(p.entries, [good]);
        assert_eq!(p.dropped, bad.len());
        // Not an entry at all, and a source of a kind this build does not know.
        let p = parse(r#"{"entries": [7, {"id": 1, "title": "A", "source": {"kind": "cloud"}}]}"#)
            .unwrap();
        assert_eq!((p.entries.len(), p.dropped), (0, 2));
        let p = parse(r#"{"entries": "all of them"}"#).unwrap();
        assert_eq!((p.entries.len(), p.dropped), (0, 1));
    }

    #[test]
    fn ids_files_and_local_paths_are_unique() {
        let p = parse(&json(&[
            download(1, "a.mp3", "https://example.com/a.mp3"),
            download(1, "b.mp3", "https://example.com/b.mp3"),
            download(2, "a.mp3", "https://example.com/c.mp3"),
            local(3, ABS),
            local(4, ABS),
            download(5, "e.mp3", "https://example.com/a.mp3"),
        ]))
        .unwrap();
        let ids: Vec<u64> = p.entries.iter().map(|e| e.id).collect();
        assert_eq!(ids, [1, 3, 5], "the same link twice is allowed");
        assert_eq!(p.dropped, 3);
    }

    #[test]
    fn the_index_holds_at_most_5000_entries_and_8_mib() {
        let many: Vec<Entry> = (0..MAX_ENTRIES as u64 + 3)
            .map(|i| download(i, &format!("f{i}.mp3"), "https://example.com/a.mp3"))
            .collect();
        let text = serde_json::to_string(&Index {
            v: 1,
            entries: &many,
        })
        .unwrap();
        let p = parse(&text).unwrap();
        assert_eq!((p.entries.len(), p.dropped), (MAX_ENTRIES, 3));
        assert!(encode(&many[..MAX_ENTRIES]).is_ok());
        assert!(encode(&many).unwrap_err().contains("full"));
        let long = format!("https://example.com/{}.mp3", "a".repeat(4000));
        let big: Vec<Entry> = (0..2100)
            .map(|i| download(i, &format!("f{i}.mp3"), &long))
            .collect();
        assert!(encode(&big).unwrap_err().contains("full"));
    }

    #[test]
    fn text_that_is_not_an_object_is_damaged() {
        for text in ["", "not json", "[]", "null", r#"{"entries": ["#, "\u{feff}"] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert!(parse("\u{feff}{}").is_some());
    }

    #[test]
    fn a_damaged_index_is_kept_aside_and_reported_once() {
        let d = dir("damaged");
        let path = d.0.join("library.json");
        std::fs::write(&path, "{ not json").unwrap();
        let lib = open(&d, 1_700_000_000);
        let view = lib.list();
        assert!(view.entries.is_empty() && view.can_keep);
        let notice = view.notice.unwrap();
        assert!(notice.contains("library.bad-1700000000.json"), "{notice}");
        assert!(
            !notice.contains(&*d.0.to_string_lossy()),
            "no full path: {notice}"
        );
        assert_eq!(lib.list().notice, None, "once");
        assert_eq!(
            std::fs::read_to_string(d.0.join("library.bad-1700000000.json")).unwrap(),
            "{ not json"
        );
        // The same second again takes a count, and the first backup stays.
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        open(&d, 1_700_000_000);
        assert_eq!(
            std::fs::read(d.0.join("library.bad-1700000000-2.json")).unwrap(),
            [0xff, 0xfe]
        );
        assert!(d.0.join("library.bad-1700000000.json").exists());
        // Too big to be an index.
        std::fs::write(&path, vec![b' '; MAX_FILE + 1]).unwrap();
        open(&d, 5);
        assert!(d.0.join("library.bad-5.json").exists());
    }

    #[test]
    fn a_failed_write_back_leaves_the_library_for_the_next_launch() {
        let d = dir("failed-writeback");
        let path = d.0.join("library.json");
        let good = local(1, ABS);
        // One song reads, one does not (a relative path), as after a rule changed between builds.
        let index = json(&[good.clone(), local(2, "relative")]);
        std::fs::write(&path, &index).unwrap();
        // The write-back fails, as on a full disk: a folder sits where its temporary file goes.
        let tmp = d.0.join(format!("library.json.{}.tmp", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let lib = open(&d, 7);
        let first = lib.list();
        assert_eq!(
            first.entries.len(),
            1,
            "this launch lists the song that read"
        );
        drop(lib);
        // On the bug library.json is gone; the assertion below catches that.
        if path.exists() {
            let left = std::fs::read_to_string(&path).unwrap();
            assert_eq!(
                left, index,
                "the write-back failed, so library.json is as it was"
            );
        }
        std::fs::remove_dir(&tmp).unwrap(); // the disk has room again
        let next = open(&d, 8).list();
        assert_eq!(
            next.entries.len(),
            1,
            "the next launch lost the song that read, with notice {:?}",
            next.notice
        );
    }

    /// Part of the index reads and its copy cannot be kept: this launch lists what read and saves
    /// nothing, so the next launch finds the index as it was and keeps it aside then.
    #[test]
    fn an_index_whose_copy_cannot_be_kept_stays_as_it_was() {
        let d = dir("no-copy");
        let path = d.0.join("library.json");
        let index = json(&[local(1, ABS), local(2, "relative")]);
        std::fs::write(&path, &index).unwrap();
        // The copy fails, as on a full disk: a folder sits where its temporary file goes.
        let tmp =
            d.0.join(format!("library.bad-7.json.{}.tmp", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let lib = open(&d, 7);
        let first = lib.list();
        assert_eq!(
            first.entries.len(),
            1,
            "this launch lists the song that read"
        );
        let notice = first.notice.unwrap_or_default();
        assert!(notice.contains("keep it aside"), "{notice}");
        // Without an index a change lasts until the app closes.
        assert!(lib.remove(&[1]).is_ok());
        assert!(lib.list().entries.is_empty());
        drop(lib);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), index);
        assert!(!d.0.join("library.bad-7.json").exists());
        std::fs::remove_dir(&tmp).unwrap(); // the disk has room again
        let next = open(&d, 8).list();
        assert_eq!(next.entries.len(), 1, "notice {:?}", next.notice);
        assert!(d.0.join("library.bad-8.json").exists());
    }

    #[test]
    fn an_index_that_lost_entries_is_kept_aside_and_the_rest_written_back() {
        let d = dir("lost");
        let path = d.0.join("library.json");
        let good = local(1, ABS);
        let text = json(&[good.clone(), local(2, "relative")]);
        std::fs::write(&path, &text).unwrap();
        let lib = open(&d, 7);
        assert!(lib.list().notice.unwrap().contains("library.bad-7.json"));
        assert_eq!(
            std::fs::read_to_string(d.0.join("library.bad-7.json")).unwrap(),
            text
        );
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            Parsed {
                entries: vec![good],
                dropped: 0
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_index_that_cannot_be_read_is_never_overwritten() {
        let d = dir("unreadable");
        let path = d.0.join("library.json");
        // A folder where the index should be: it cannot be read, or moved aside by a save.
        std::fs::create_dir(&path).unwrap();
        let lib = open(&d, 1);
        let view = lib.list();
        assert!(!view.can_keep);
        assert!(view.notice.is_some());
        assert!(path.is_dir());
    }

    #[test]
    fn a_save_leaves_no_temporary_file() {
        let d = dir("tmp");
        let lib = open(&d, 1);
        let wav = d.0.join("song.wav");
        std::fs::write(&wav, silence()).unwrap();
        assert!(
            lib.add_files(vec![wav.display().to_string()], 5)
                .unwrap()
                .is_empty()
        );
        let mut names: Vec<_> = std::fs::read_dir(&d.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["library.json", "song.wav"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.0.join("library.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "only the user reads the index");
        }
    }

    /// 0.1 s of mono silence as a WAV.
    pub(crate) fn silence() -> Vec<u8> {
        let data = [0u8; 9600];
        let mut wav = Vec::new();
        for part in [
            b"RIFF".as_slice(),
            &(36 + data.len() as u32).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
            &1u16.to_le_bytes(),
            &1u16.to_le_bytes(),
            &48_000u32.to_le_bytes(),
            &96_000u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            &16u16.to_le_bytes(),
            b"data",
            &(data.len() as u32).to_le_bytes(),
            &data,
        ] {
            wav.extend_from_slice(part);
        }
        wav
    }

    #[test]
    fn local_files_are_added_once_and_never_copied() {
        let d = dir("local");
        let lib = open(&d, 1);
        let wav = d.0.join("My Song.wav");
        std::fs::write(&wav, silence()).unwrap();
        let notes = d.0.join("notes.txt");
        std::fs::write(&notes, "hello").unwrap();
        let w = wav.display().to_string();
        let failed = lib
            .add_files(
                vec![
                    w.clone(),
                    w.clone(),
                    d.0.display().to_string(),
                    notes.display().to_string(),
                    "relative.wav".into(),
                    d.0.join("gone.wav").display().to_string(),
                ],
                42,
            )
            .unwrap();
        assert_eq!(failed.len(), 5, "{failed:?}");
        assert!(failed[0].contains("already in your library"), "{failed:?}");
        assert!(failed[1].contains("folder"), "{failed:?}");
        assert!(failed[2].starts_with("notes.txt: "), "{failed:?}");
        let dir_text = d.0.to_string_lossy();
        assert!(
            failed.iter().all(|l| !l.contains(&*dir_text)),
            "no folder in a line: {failed:?}"
        );
        let view = lib.list();
        assert_eq!(view.entries.len(), 1);
        let e = &view.entries[0];
        assert_eq!(
            (e.title.as_str(), e.kind, e.source.as_str()),
            ("My Song", "local", "File")
        );
        assert_eq!(e.file_name.as_deref(), Some("My Song.wav"));
        assert_eq!(
            (e.bytes, e.added_ms, e.missing),
            (silence().len() as u64, 42, false)
        );
        assert_eq!(e.duration_ms, Some(100));
        let song = lib.song(e.id).unwrap();
        assert_eq!(
            (song.title.as_str(), song.url),
            ("My Song", None),
            "a file has no link"
        );
        assert_eq!((view.total_bytes, view.download_bytes), (e.bytes, 0));
        assert!(!d.0.join("library").exists(), "nothing was copied");
        // Added again in a later call.
        assert!(lib.add_files(vec![w], 43).unwrap()[0].contains("already"));
        assert!(lib.add_files(vec![String::new(); MAX_ADD + 1], 1).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_or_a_device_is_refused() {
        let d = dir("fifo");
        let lib = open(&d, 1);
        let fifo = d.0.join("pipe.wav");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let failed = lib
            .add_files(vec![fifo.display().to_string(), "/dev/null".into()], 1)
            .unwrap();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert!(
            failed.iter().all(|l| l.contains("not a regular file")),
            "{failed:?}"
        );
    }

    #[test]
    fn a_missing_local_file_is_reported_and_cannot_be_queued() {
        let d = dir("missing");
        let lib = open(&d, 1);
        let wav = d.0.join("song.wav");
        std::fs::write(&wav, silence()).unwrap();
        lib.add_files(vec![wav.display().to_string()], 1).unwrap();
        std::fs::remove_file(&wav).unwrap();
        let view = lib.list();
        let e = &view.entries[0];
        assert!(e.missing);
        assert_eq!(e.bytes, silence().len() as u64, "the size last seen");
        assert_eq!(view.total_bytes, 0, "a missing file counts for nothing");
        let line = lib.track(e.id).err().unwrap();
        assert_eq!(line, "song: the file is missing.");
        // Back in place, it plays again.
        std::fs::write(&wav, silence()).unwrap();
        assert!(!lib.list().entries[0].missing);
        assert!(lib.track(e.id).is_ok());
    }

    /// A kept download, as `keep` leaves one, without a fetch.
    fn kept(lib: &Library, d: &Dir, name: &str, url: &str, bytes: usize) -> u64 {
        let folder = d.0.join("library");
        std::fs::create_dir_all(&folder).unwrap();
        let mut wav = silence();
        wav.resize(bytes.max(wav.len()), 0);
        std::fs::write(folder.join(name), wav).unwrap();
        let mut inner = lib.0.lock();
        let id = inner.next_id;
        inner.next_id += 1;
        lib.0
            .change(&mut inner, |e| {
                e.push(Entry {
                    id,
                    added_ms: id,
                    ..download(id, name, url)
                })
            })
            .unwrap();
        id
    }

    #[test]
    fn totals_count_files_that_are_there_and_downloads_apart() {
        let d = dir("totals");
        let lib = open(&d, 1);
        kept(&lib, &d, "a1.wav", "https://example.com/a.wav", 20_000);
        kept(&lib, &d, "b2.wav", "https://youtu.be/dQw4w9WgXcQ", 30_000);
        let wav = d.0.join("local.wav");
        std::fs::write(&wav, silence()).unwrap();
        lib.add_files(vec![wav.display().to_string()], 9).unwrap();
        let view = lib.list();
        let sources: Vec<&str> = view.entries.iter().map(|e| e.source.as_str()).collect();
        assert_eq!(
            sources,
            ["File", "YouTube", "example.com"],
            "the newest first"
        );
        let local = silence().len() as u64;
        assert_eq!(view.download_bytes, 50_000);
        assert_eq!(view.total_bytes, 50_000 + local);
        std::fs::remove_file(d.0.join("library").join("a1.wav")).unwrap();
        let view = lib.list();
        assert_eq!(
            (view.download_bytes, view.total_bytes),
            (30_000, 30_000 + local)
        );
        assert!(view.entries[2].missing);
    }

    /// A cache file as a download leaves one: a WAV under a name with no extension.
    fn cached(d: &Dir, bytes: &[u8]) -> PathBuf {
        let cache = d.0.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let path = cache.join("download-1");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn to_keep<'a>(path: &'a Path, origin: &'a str) -> DownloadToKeep<'a> {
        DownloadToKeep {
            path,
            ext: Some("wav"),
            origin,
            title: "Queued Song",
            artist: Some("Ann"),
            duration_ms: Some(100),
        }
    }

    fn library_files(d: &Dir) -> Vec<PathBuf> {
        std::fs::read_dir(d.0.join("library"))
            .map(|r| r.map(|f| f.unwrap().path()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_queued_download_is_copied_into_the_library_and_the_original_stays() {
        let d = dir("keep-queued");
        let lib = open(&d, 1);
        let cache = cached(&d, &silence());
        let link = "https://example.com/music/a.wav?id=7";
        lib.keep_queued(&to_keep(&cache, link), 5).unwrap();
        let view = lib.list();
        assert_eq!(view.entries.len(), 1);
        let e = &view.entries[0];
        assert_eq!(
            lib.song(e.id),
            Some(Song {
                title: "Queued Song".into(),
                artist: "Ann".into(),
                url: Some(link.into())
            })
        );
        assert_eq!(lib.song(e.id + 1), None);
        assert_eq!(
            (e.title.as_str(), e.artist.as_deref(), e.duration_ms),
            ("Queued Song", Some("Ann"), Some(100))
        );
        assert_eq!((e.kind, e.added_ms, e.missing), ("download", 5, false));
        assert_eq!(e.link_key, Some(crate::favorites::link_key(link)));
        let files = library_files(&d);
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(kept_name(&name) && name.ends_with(".wav"), "{name}");
        assert_eq!(std::fs::read(&files[0]).unwrap(), silence());
        assert_eq!(
            std::fs::read(&cache).unwrap(),
            silence(),
            "the cache file stays"
        );
        // The index says so after a restart, and the song queues from the library.
        let again = open(&d, 2);
        assert_eq!(again.list().entries.len(), 1);
        let found = again.find_link(&MediaUrl::parse(link).unwrap()).unwrap();
        assert_eq!(found.path, files[0]);
    }

    #[test]
    fn a_copy_is_made_while_the_playback_thread_holds_the_file() {
        let d = dir("keep-queued-playing");
        let lib = open(&d, 1);
        let cache = cached(&d, &silence());
        // The playback thread's handle, with the shared lock the queue's download holds too.
        let playing = std::fs::File::open(&cache).unwrap();
        playing.lock_shared().unwrap();
        lib.keep_queued(&to_keep(&cache, "https://example.com/a.wav"), 5)
            .unwrap();
        assert_eq!(library_files(&d).len(), 1);
        assert_eq!(std::fs::read(&cache).unwrap(), silence());
        drop(playing);
    }

    #[test]
    fn keeping_a_link_twice_keeps_it_once() {
        let d = dir("keep-queued-twice");
        let lib = open(&d, 1);
        let cache = cached(&d, &silence());
        let first = to_keep(&cache, "https://example.com/a.wav?x=1#t=3");
        lib.keep_queued(&first, 5).unwrap();
        let generation = lib.list().generation;
        // The same link under another fragment is the same song.
        lib.keep_queued(&to_keep(&cache, "https://example.com/a.wav?x=1"), 6)
            .unwrap();
        assert_eq!(lib.list().entries.len(), 1);
        assert_eq!(library_files(&d).len(), 1);
        assert_eq!(lib.list().generation, generation, "nothing was saved");
        // A song whose file is gone is kept again, and its old entry gives way.
        std::fs::remove_file(&library_files(&d)[0]).unwrap();
        lib.keep_queued(&first, 7).unwrap();
        let view = lib.list();
        assert_eq!(view.entries.len(), 1);
        assert!(!view.entries[0].missing);
        assert_eq!(library_files(&d).len(), 1);
    }

    #[test]
    fn a_full_library_refuses_before_any_copy() {
        let d = dir("keep-queued-full");
        let lib = open(&d, 1);
        {
            let mut inner = lib.0.lock();
            for id in 1..=MAX_ENTRIES as u64 {
                let e = download(id, "a.wav", &format!("https://example.com/{id}.wav"));
                inner.entries.push(e);
            }
            inner.next_id = MAX_ENTRIES as u64 + 1;
        }
        let cache = cached(&d, &silence());
        let e = lib
            .keep_queued(&to_keep(&cache, "https://example.com/new.wav"), 5)
            .unwrap_err();
        assert!(e.contains("full"), "{e}");
        assert!(library_files(&d).is_empty());
        assert!(
            !d.0.join("library").exists(),
            "not even the folder was made"
        );
        assert!(cache.exists());
    }

    #[test]
    fn an_index_too_big_to_save_refuses_and_deletes_its_copy() {
        let d = dir("keep-queued-big");
        let lib = open(&d, 1);
        {
            let mut inner = lib.0.lock();
            // Under the entry limit, over the size limit.
            for id in 1..=2200u64 {
                let url = format!("https://example.com/{}.wav?{id}", "a".repeat(3800));
                inner.entries.push(download(id, "a.wav", &url));
            }
            inner.next_id = 2201;
        }
        let cache = cached(&d, &silence());
        let e = lib
            .keep_queued(&to_keep(&cache, "https://example.com/new.wav"), 5)
            .unwrap_err();
        assert!(e.contains("full"), "{e}");
        assert!(library_files(&d).is_empty(), "the copy is deleted");
        assert_eq!(lib.list().entries.len(), 2200);
        assert!(cache.exists());
    }

    #[test]
    fn a_download_that_cannot_be_kept_says_why_without_a_path_or_a_link() {
        let d = dir("keep-queued-refused");
        let lib = open(&d, 1);
        let secret = "https://example.com/a.wav?token=s3cret";
        let mut errors = Vec::new();
        // Not audio: a format AudioMosh cannot tell.
        let junk = cached(&d, b"<html>not audio</html>");
        let e = lib.keep_queued(&to_keep(&junk, secret), 5).unwrap_err();
        assert!(e.contains("format"), "{e}");
        errors.push(e);
        // Audio by its extension but not by its bytes: the copy does not play and goes.
        let fake = cached(&d, b"RIFF but not really audio at all");
        let e = lib.keep_queued(&to_keep(&fake, secret), 5).unwrap_err();
        assert!(e.contains("does not play"), "{e}");
        errors.push(e);
        assert!(library_files(&d).is_empty());
        let wav = cached(&d, &silence());
        // Not a link.
        errors.push(
            lib.keep_queued(&to_keep(&wav, "/home/me/a.wav"), 5)
                .unwrap_err(),
        );
        // No folder to keep it in.
        let none = Library::open(None, None, 1, false, || {});
        errors.push(none.keep_queued(&to_keep(&wav, secret), 5).unwrap_err());
        for e in errors {
            let root = d.0.to_str().unwrap();
            assert!(
                !e.contains("s3cret") && !e.contains(root) && !e.contains("/home"),
                "{e}"
            );
        }
        assert!(lib.list().entries.is_empty());
    }

    #[test]
    fn a_link_finds_its_kept_download_by_its_key() {
        let d = dir("dedupe");
        let lib = open(&d, 1);
        let url = |s: &str| MediaUrl::parse(s).unwrap();
        let id = kept(
            &lib,
            &d,
            "abc.wav",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1",
            0,
        );
        let found = lib
            .find_link(&url("https://youtu.be/dQw4w9WgXcQ?si=other"))
            .unwrap();
        assert_eq!(found.title.as_deref(), Some(format!("Song {id}").as_str()));
        assert_eq!(found.path, d.0.join("library").join("abc.wav"));
        assert!(
            lib.find_link(&url("https://youtu.be/aaaaaaaaaaa"))
                .is_none()
        );
        kept(&lib, &d, "def.wav", "https://example.com/a.wav?id=1", 0);
        assert!(
            lib.find_link(&url("https://example.com/a.wav?id=1#t=4"))
                .is_some()
        );
        assert!(
            lib.find_link(&url("https://example.com/a.wav?id=2"))
                .is_none()
        );
        // A kept file that is gone downloads again.
        std::fs::remove_file(d.0.join("library").join("abc.wav")).unwrap();
        assert!(
            lib.find_link(&url("https://youtu.be/dQw4w9WgXcQ"))
                .is_none()
        );
        // A local file is never found by a link.
        let wav = d.0.join("dQw4w9WgXcQ.wav");
        std::fs::write(&wav, silence()).unwrap();
        lib.add_files(vec![wav.display().to_string()], 1).unwrap();
        assert!(
            lib.find_link(&url("https://youtu.be/dQw4w9WgXcQ"))
                .is_none()
        );
    }

    #[test]
    fn removal_deletes_a_download_but_never_a_local_file() {
        let d = dir("remove");
        let lib = open(&d, 1);
        let dl = kept(&lib, &d, "abc.wav", "https://example.com/a.wav", 0);
        let wav = d.0.join("mine.wav");
        std::fs::write(&wav, silence()).unwrap();
        lib.add_files(vec![wav.display().to_string()], 1).unwrap();
        let mine = lib.list().entries[0].id;
        let generation = lib.list().generation;
        assert_eq!(lib.remove(&[dl, mine, 999]).unwrap(), 2);
        assert_eq!(
            lib.list().generation,
            generation + 1,
            "one change, one count"
        );
        assert!(!d.0.join("library").join("abc.wav").exists());
        assert!(wav.exists(), "a local file is only forgotten");
        assert!(lib.list().entries.is_empty());
        // The index says so after a restart.
        assert!(open(&d, 2).list().entries.is_empty());
    }

    #[test]
    fn a_queued_download_is_deleted_only_once_the_queue_lets_go() {
        let d = dir("held");
        let lib = open(&d, 1);
        let id = kept(&lib, &d, "abc.wav", "https://example.com/a.wav", 0);
        let file = d.0.join("library").join("abc.wav");
        // Queued twice: both copies share the entry's one hold.
        let a = lib.track(id).unwrap();
        let b = lib.track(id).unwrap();
        assert!(Arc::ptr_eq(&a.hold, &b.hold));
        lib.remove(&[id]).unwrap();
        assert!(file.exists(), "still queued");
        drop(a);
        assert!(file.exists(), "still queued once");
        drop(b);
        assert!(!file.exists());
        // A hold that lets go of an entry still in the library deletes nothing.
        let id = kept(&lib, &d, "def.wav", "https://example.com/b.wav", 0);
        drop(lib.track(id).unwrap());
        assert!(d.0.join("library").join("def.wav").exists());
    }

    #[tokio::test]
    async fn playing_records_the_time_without_blocking_the_caller() {
        let d = dir("played");
        let lib = open(&d, 1);
        let id = kept(&lib, &d, "abc.wav", "https://example.com/a.wav", 0);
        let track = lib.track(id).unwrap();
        track.hold.playing();
        let started = std::time::Instant::now();
        while lib.list().entries[0].played_ms.is_none() {
            assert!(started.elapsed().as_secs() < 5, "never recorded");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let saved = parse(&std::fs::read_to_string(d.0.join("library.json")).unwrap()).unwrap();
        assert!(saved.entries[0].played_ms.is_some(), "saved too");
    }

    #[test]
    fn a_loop_saves_its_last_played_time_at_most_once_a_minute() {
        let d = dir("played-loop");
        let saves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = saves.clone();
        let lib = Library::open(
            Some(d.0.join("library.json")),
            Some(d.0.join("library")),
            1,
            true,
            move || {
                counted.fetch_add(1, Ordering::Relaxed);
            },
        );
        let id = kept(&lib, &d, "abc.wav", "https://example.com/a.wav", 0);
        let index = d.0.join("library.json");
        let before = (
            saves.load(Ordering::Relaxed),
            std::fs::read(&index).unwrap(),
        );
        let generation = lib.list().generation;
        lib.0.played(id, 100_000);
        assert_eq!(lib.list().entries[0].played_ms, Some(100_000));
        assert_eq!(
            lib.list().generation,
            generation + 1,
            "a saved change counts"
        );
        assert_eq!(saves.load(Ordering::Relaxed), before.0 + 1);
        let saved = std::fs::read(&index).unwrap();
        assert_ne!(saved, before.1);
        // Plays of the same entry within the minute change nothing, on disk or in the panel.
        for t in [101_000, 130_000, 159_999] {
            lib.0.played(id, t);
        }
        assert_eq!(lib.list().entries[0].played_ms, Some(100_000));
        assert_eq!(saves.load(Ordering::Relaxed), before.0 + 1);
        assert_eq!(std::fs::read(&index).unwrap(), saved);
        assert_eq!(lib.list().generation, generation + 1, "nothing changed");
        // A minute on, or a clock set back, records the time again.
        lib.0.played(id, 160_000);
        assert_eq!(lib.list().entries[0].played_ms, Some(160_000));
        lib.0.played(id, 50_000);
        assert_eq!(lib.list().entries[0].played_ms, Some(50_000));
        assert_eq!(saves.load(Ordering::Relaxed), before.0 + 3);
        // A removed entry that still loops in the queue saves nothing.
        lib.remove(&[id]).unwrap();
        let (generation, saved) = (lib.list().generation, std::fs::read(&index).unwrap());
        let saves_now = saves.load(Ordering::Relaxed);
        lib.0.played(id, 500_000);
        assert_eq!(saves.load(Ordering::Relaxed), saves_now);
        assert_eq!(lib.list().generation, generation);
        assert_eq!(std::fs::read(&index).unwrap(), saved);
    }

    #[test]
    fn entries_the_app_writes_load_back_whole() {
        let d = dir("roundtrip");
        let lib = open(&d, 1);
        // A file name cut at 128 characters right after a space.
        let long = d.0.join(format!("{} tail.wav", "a".repeat(127)));
        let plain = d.0.join("plain.wav");
        for f in [&long, &plain] {
            std::fs::write(f, silence()).unwrap();
        }
        let paths = [&long, &plain].map(|p| p.display().to_string()).to_vec();
        assert!(lib.add_files(paths, 5).unwrap().is_empty());
        let titles: Vec<String> = lib.list().entries.iter().map(|e| e.title.clone()).collect();
        assert!(titles.contains(&"a".repeat(127)), "{titles:?}");
        let again = open(&d, 2);
        let view = again.list();
        assert_eq!(view.notice, None, "nothing dropped");
        assert_eq!(view.entries.len(), 2);
        assert_eq!(
            view.entries.iter().map(|e| &e.title).collect::<Vec<_>>(),
            lib.list()
                .entries
                .iter()
                .map(|e| &e.title)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn ids_past_what_the_panel_can_send_back_are_dropped() {
        let ok = download(MAX_ID, "a.mp3", "https://example.com/a.mp3");
        let big = download(MAX_ID + 1, "b.mp3", "https://example.com/b.mp3");
        let max = download(u64::MAX, "c.mp3", "https://example.com/c.mp3");
        let zero = download(0, "d.mp3", "https://example.com/d.mp3");
        let parsed = parse(&json(&[ok.clone(), big, max, zero])).unwrap();
        assert_eq!(parsed.entries, [ok]);
        assert_eq!(parsed.dropped, 3);
    }

    #[test]
    fn the_sweep_deletes_only_kept_files_no_entry_or_backup_names() {
        let d = dir("sweep");
        let lib = open(&d, 1);
        let named = "00112233445566aa.wav";
        let lost = "1111222233334444.flac";
        kept(&lib, &d, named, "https://example.com/a.wav", 0);
        kept(&lib, &d, lost, "https://example.com/b.flac", 0);
        let folder = d.0.join("library");
        let orphan = folder.join("ffeeddccbbaa9988.mp3");
        let other = folder.join("notes.txt");
        std::fs::write(&orphan, "left by a crash").unwrap();
        std::fs::write(&other, "not AudioMosh's").unwrap();
        drop(lib);
        // An index damaged past reading: it goes aside, and the library starts empty.
        let index = d.0.join("library.json");
        let text = std::fs::read_to_string(&index).unwrap();
        std::fs::write(&index, &text[..text.len() - 20]).unwrap();
        let view = open(&d, 2).list();
        assert!(view.entries.is_empty() && view.notice.is_some());
        // This start and the next keep the files the backup names, and only sweep the orphan.
        for start in [2, 3] {
            assert!(folder.join(named).exists(), "start {start}");
            assert!(folder.join(lost).exists(), "start {start}");
            assert!(!orphan.exists(), "start {start}");
            assert!(other.exists(), "start {start}");
            assert_eq!(open(&d, 3).list().notice, None);
        }
        // Without a backup, a file no entry names is an orphan too.
        for f in std::fs::read_dir(&d.0).unwrap().flatten() {
            if f.file_name().to_string_lossy().contains(".bad-") {
                std::fs::remove_file(f.path()).unwrap();
            }
        }
        drop(open(&d, 4));
        assert!(!folder.join(named).exists() && !folder.join(lost).exists());
        assert!(other.exists());
    }

    #[test]
    fn backups_beside_a_relative_index_are_read_and_an_unlistable_folder_stops_the_sweep() {
        // A relative index lives in the current folder: the crate's, under `cargo test`.
        let name = format!("mosh-test-{}.library", std::process::id());
        let backup = PathBuf::from(format!("{name}.bad-1.json"));
        std::fs::write(
            &backup,
            r#"{"entries":[{"source":{"file":"0011223344556677.ogg"}"#,
        )
        .unwrap();
        let names = backed_up_names(Path::new(&format!("{name}.json")));
        std::fs::remove_file(&backup).unwrap();
        let names = names.unwrap();
        assert!(names.contains("0011223344556677.ogg"), "{names:?}");
        // A folder that is a file cannot be listed: no sweep.
        let d = dir("unlistable");
        std::fs::write(d.0.join("file"), "").unwrap();
        assert_eq!(
            backed_up_names(&d.0.join("file").join("library.json")),
            None
        );
        // A folder that is not there holds no backup.
        let none = backed_up_names(&d.0.join("gone").join("library.json"));
        assert_eq!(none, Some(HashSet::new()));
    }

    #[test]
    fn a_debug_build_with_the_release_data_folder_never_sweeps() {
        let d = dir("nosweep");
        let folder = d.0.join("library");
        std::fs::create_dir_all(&folder).unwrap();
        let orphan = folder.join("ffeeddccbbaa9988.mp3");
        std::fs::write(&orphan, "kept by the other instance").unwrap();
        drop(Library::open(
            Some(d.0.join("library.json")),
            Some(folder),
            1,
            false,
            || {},
        ));
        assert!(orphan.exists());
    }

    #[test]
    fn without_a_folder_nothing_is_kept_and_the_library_lives_in_memory() {
        let lib = Library::open(None, None, 1, true, || {});
        let view = lib.list();
        assert!(!view.can_keep);
        assert!(view.notice.is_some());
    }
}
