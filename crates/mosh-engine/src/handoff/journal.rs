//! What the hand-off muted, on disk, so a mute that a crash or a failed unmute leaves behind is
//! undone later.
//!
//! An entry is live while its share's task holds the mute. Every entry read at start, and every
//! entry a task lets go of without undoing it, is left over: [`repair`] unmutes the app when it
//! next has a stream, then forgets the entry. A left-over entry whose app a live share mutes waits
//! until that share lets go, so repair never undoes a live mute. Pauses are not recorded: a crash
//! leaves the player paused, which is safe, and resuming it at the next launch, maybe hours
//! later, would surprise.
//!
//! One instance owns the file. Two instances with the same config folder and no `MOSH_IDENTITY`
//! would each take the other's live entries for leftovers.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mosh_audio::capture::AppMatch;
use mosh_audio::control::{Muted, Unmuted};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::{Control, blocking};

/// How often left-over mutes are tried in the first minute after one appears.
const REPAIR_EVERY: Duration = Duration::from_secs(5);
/// After that, for an app that may never run again.
const REPAIR_SLOWLY: Duration = Duration::from_secs(30);
const REPAIR_FAST_FOR: Duration = Duration::from_secs(60);
/// Entries kept at most. The oldest left-over ones go first: an app never run again must not
/// grow the file.
const MAX_ENTRIES: usize = 32;
const VERSION: u32 = 1;
/// The journal's name in the app's config folder. Older builds read it only under this name.
pub const JOURNAL_FILE: &str = "handoff.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    id: u64,
    muted: Muted,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    mutes: Vec<Entry>,
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    entries: Vec<Entry>,
    live: HashSet<u64>,
}

impl Inner {
    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = File {
            version: VERSION,
            mutes: self.entries.clone(),
        };
        write(path, &file)
    }

    /// Saves, and says so when that fails: the entries stay in memory either way.
    fn save_or_log(&self) {
        if let Err(e) = self.save() {
            eprintln!("mosh: saving the hand-off journal failed: {e}");
        }
    }

    /// Drops the oldest left-over entries past [`MAX_ENTRIES`]. Live ones stay.
    fn trim(&mut self) {
        while self.entries.len() > MAX_ENTRIES {
            let Some(i) = self.entries.iter().position(|e| !self.live.contains(&e.id)) else {
                break;
            };
            self.entries.remove(i);
        }
    }

    fn remove(&mut self, id: u64) {
        self.live.remove(&id);
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if self.entries.len() != before {
            self.save_or_log();
        }
    }
}

/// Writes through a temporary file and a rename, so a crash leaves the old file or the new one.
fn write(path: &Path, file: &File) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(file)?)?;
    std::fs::rename(tmp, path)
}

/// Whether two mutes may touch the same app. Loose on purpose: a match by binary and one by name
/// with the same text count, since deferring a repair is safe and undoing a live mute is not.
fn overlap(a: &[AppMatch], b: &[AppMatch]) -> bool {
    let text = |m: &AppMatch| match m {
        AppMatch::Binary(s) | AppMatch::Name(s) => s.to_lowercase(),
    };
    a.iter().any(|x| b.iter().any(|y| text(x) == text(y)))
}

#[derive(Clone, Default)]
pub struct Journal {
    inner: Arc<Mutex<Inner>>,
    changed: Arc<Notify>,
}

impl Journal {
    /// The journal at `path`. A missing file is an empty journal, an unreadable one is set aside
    /// as `<path>.bad` and also starts empty.
    pub fn open(path: impl Into<PathBuf>) -> Journal {
        let path = path.into();
        let entries = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<File>(&bytes) {
                Ok(f) if f.version == VERSION => f.mutes,
                _ => {
                    eprintln!("mosh: the hand-off journal is unreadable; set aside");
                    let _ = std::fs::rename(&path, path.with_extension("bad"));
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        let journal = Journal::default();
        {
            let mut inner = journal.lock();
            inner.path = Some(path);
            inner.entries = entries;
        }
        journal
    }

    /// A journal that is never written, for the CLI and tests.
    pub fn in_memory() -> Journal {
        Journal::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a mute about to happen, before it happens, and returns its id. `None` when it
    /// could not be written: the mute must not happen then.
    pub(super) fn begin(&self, muted: &Muted) -> Option<u64> {
        let id = rand::random();
        let mut inner = self.lock();
        inner.entries.push(Entry {
            id,
            muted: muted.clone(),
        });
        inner.live.insert(id);
        inner.trim();
        if let Err(e) = inner.save() {
            eprintln!("mosh: the hand-off journal cannot be written, so nothing is muted: {e}");
            inner.live.remove(&id);
            inner.entries.retain(|e| e.id != id);
            return None;
        }
        Some(id)
    }

    pub(super) fn update(&self, id: u64, muted: &Muted) {
        let mut inner = self.lock();
        if let Some(e) = inner.entries.iter_mut().find(|e| e.id == id) {
            if e.muted == *muted {
                return;
            }
            e.muted = muted.clone();
            inner.save_or_log();
        }
    }

    /// The mute was undone. A leftover that waited on it may be repaired now.
    pub(super) fn forget(&self, id: u64) {
        self.lock().remove(id);
        self.changed.notify_one();
    }

    /// The task lets go of a mute it could not undo: [`repair`] takes it.
    pub(super) fn orphan(&self, id: u64) {
        self.lock().live.remove(&id);
        self.changed.notify_one();
    }

    /// Entries no live task holds and whose apps no live task mutes.
    pub fn leftovers(&self) -> Vec<(u64, Muted)> {
        let inner = self.lock();
        let live: Vec<&Muted> = inner
            .entries
            .iter()
            .filter(|e| inner.live.contains(&e.id))
            .map(|e| &e.muted)
            .collect();
        inner
            .entries
            .iter()
            .filter(|e| !inner.live.contains(&e.id))
            .filter(|e| !live.iter().any(|l| overlap(&l.apps, &e.muted.apps)))
            .map(|e| (e.id, e.muted.clone()))
            .collect()
    }
}

/// Unmutes each left-over mute once its app has a stream again, then forgets it. Runs as long as
/// the app does: every 5 s for a minute after a mute is left over, then every 30 s, and else it
/// waits for a task to leave one behind or let go of one a leftover waits on.
pub async fn repair(journal: Journal, control: Arc<dyn Control>) {
    let mut since = Instant::now();
    loop {
        let left = journal.leftovers();
        if left.is_empty() {
            journal.changed.notified().await;
            since = Instant::now();
            continue;
        }
        repair_once(&journal, &control, left).await;
        let wait = if since.elapsed() < REPAIR_FAST_FOR {
            REPAIR_EVERY
        } else {
            REPAIR_SLOWLY
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = journal.changed.notified() => since = Instant::now(),
        }
    }
}

async fn repair_once(journal: &Journal, control: &Arc<dyn Control>, left: Vec<(u64, Muted)>) {
    for (id, muted) in left {
        let c = control.clone();
        match blocking(move || c.unmute(&muted)).await {
            // Not `forget`: that would wake the loop for its own progress.
            Some(Ok(Unmuted::Whole(n))) if n > 0 => journal.lock().remove(id),
            // The streams read are the user's now, so no later try, even after a restart, undoes
            // a mute the user puts on one of them.
            Some(Ok(Unmuted::Part(left))) => journal.update(id, &left),
            // Unmuted with no stream to see: WirePlumber may still hold the mute for the next one.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_audio::capture::AppMatch;

    fn muted(app: &str) -> Muted {
        Muted {
            apps: vec![AppMatch::Name(app.into())],
            ours: vec![1],
            theirs: vec![],
        }
    }

    fn path(test: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mosh-journal-{test}-{}.json", std::process::id()))
    }

    #[test]
    fn the_last_stable_release_reads_the_journal_this_build_writes() {
        let p = path("downgrade");
        let entry = |id, muted| Entry { id, muted };
        let file = File {
            version: VERSION,
            mutes: vec![
                entry(
                    u64::MAX - 1,
                    Muted {
                        apps: vec![
                            AppMatch::Binary("spotify".into()),
                            AppMatch::Name("Firefox".into()),
                        ],
                        ours: vec![41, 42],
                        theirs: vec![43],
                    },
                ),
                entry(7, muted("Game")),
            ],
        };
        write(&p, &file).unwrap();
        crate::downgrade::fixture(JOURNAL_FILE, &std::fs::read(&p).unwrap());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn live_entries_are_not_leftovers_until_orphaned_and_survive_a_restart() {
        let p = path("restart");
        let _ = std::fs::remove_file(&p);
        let j = Journal::open(&p);
        let a = j.begin(&muted("Spotify")).unwrap();
        let b = j.begin(&muted("Game")).unwrap();
        assert!(j.leftovers().is_empty());
        j.orphan(b);
        assert_eq!(j.leftovers().len(), 1);
        j.forget(b);
        // A crash: the next launch reads every entry as left over.
        let again = Journal::open(&p);
        let left = again.leftovers();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0, a);
        assert_eq!(left[0].1, muted("Spotify"));
    }

    #[test]
    fn an_unreadable_journal_is_set_aside() {
        let p = path("bad");
        std::fs::write(&p, b"not json").unwrap();
        let j = Journal::open(&p);
        assert!(j.leftovers().is_empty());
        let bad = p.with_extension("bad");
        assert!(bad.exists() && !p.exists());
        std::fs::remove_file(bad).unwrap();
    }

    #[test]
    fn the_journal_keeps_at_most_32_entries_and_drops_left_over_ones_first() {
        let j = Journal::in_memory();
        let held = j.begin(&muted("held")).unwrap();
        let ids: Vec<u64> = (0..40)
            .map(|i| {
                let id = j.begin(&muted(&format!("app {i}"))).unwrap();
                j.orphan(id);
                id
            })
            .collect();
        let left: Vec<u64> = j.leftovers().into_iter().map(|(id, _)| id).collect();
        assert_eq!(left, ids[9..]);
        // The oldest entry is live: it stayed.
        j.orphan(held);
        assert_eq!(j.leftovers()[0].0, held);
    }

    #[test]
    fn a_leftover_waits_while_a_live_share_mutes_its_app() {
        let j = Journal::in_memory();
        let old = j.begin(&muted("Firefox")).unwrap();
        j.orphan(old);
        let live = j.begin(&Muted {
            apps: vec![AppMatch::Binary("firefox".into())],
            ours: vec![],
            theirs: vec![],
        });
        let other = j.begin(&muted("Game")).unwrap();
        j.orphan(other);
        let left: Vec<u64> = j.leftovers().into_iter().map(|(id, _)| id).collect();
        assert_eq!(left, [other]);
        j.forget(live.unwrap());
        let left: Vec<u64> = j.leftovers().into_iter().map(|(id, _)| id).collect();
        assert_eq!(left, [old, other]);
    }

    #[test]
    fn a_mute_that_cannot_be_written_is_refused() {
        // A file where the folder should be: the journal cannot be written.
        let blocker = path("blocked");
        std::fs::write(&blocker, b"").unwrap();
        let j = Journal::open(blocker.join("handoff.json"));
        assert_eq!(j.begin(&muted("Spotify")), None);
        assert!(j.leftovers().is_empty());
        assert!(j.lock().entries.is_empty() && j.lock().live.is_empty());
        std::fs::remove_file(blocker).unwrap();
    }
}
