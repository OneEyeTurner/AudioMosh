//! What the hand-off muted, on disk, so a mute that a crash or a failed unmute leaves behind is
//! undone later.
//!
//! An entry is live while its share's task holds the mute. Every entry read at start, and every
//! entry a task lets go of without undoing it, is left over: [`repair`] unmutes the app when it
//! next has a stream, then forgets the entry. Pauses are not recorded: a crash leaves the player
//! paused, which is safe, and resuming it at the next launch, maybe hours later, would surprise.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mosh_audio::control::Muted;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::{Control, blocking};

/// How often left-over mutes are tried while any remain.
const REPAIR_EVERY: Duration = Duration::from_secs(5);
/// Entries kept at most. Older ones go first: an app never run again must not grow the file.
const MAX_ENTRIES: usize = 32;
const VERSION: u32 = 1;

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
    fn save(&self) {
        let Some(path) = &self.path else { return };
        let file = File {
            version: VERSION,
            mutes: self.entries.clone(),
        };
        if let Err(e) = write(path, &file) {
            eprintln!("mosh: saving the hand-off journal failed: {e}");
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

    /// Records a mute about to happen, before it happens, and returns its id.
    pub(super) fn begin(&self, muted: &Muted) -> u64 {
        let id = rand::random();
        let mut inner = self.lock();
        inner.entries.push(Entry {
            id,
            muted: muted.clone(),
        });
        let excess = inner.entries.len().saturating_sub(MAX_ENTRIES);
        inner.entries.drain(..excess);
        inner.live.insert(id);
        inner.save();
        id
    }

    pub(super) fn update(&self, id: u64, muted: &Muted) {
        let mut inner = self.lock();
        if let Some(e) = inner.entries.iter_mut().find(|e| e.id == id) {
            if e.muted == *muted {
                return;
            }
            e.muted = muted.clone();
            inner.save();
        }
    }

    /// The mute was undone.
    pub(super) fn forget(&self, id: u64) {
        let mut inner = self.lock();
        inner.live.remove(&id);
        let before = inner.entries.len();
        inner.entries.retain(|e| e.id != id);
        if inner.entries.len() != before {
            inner.save();
        }
        drop(inner);
        self.changed.notify_one();
    }

    /// The task lets go of a mute it could not undo: [`repair`] takes it.
    pub(super) fn orphan(&self, id: u64) {
        self.lock().live.remove(&id);
        self.changed.notify_one();
    }

    /// Entries no live task holds.
    pub fn leftovers(&self) -> Vec<(u64, Muted)> {
        let inner = self.lock();
        inner
            .entries
            .iter()
            .filter(|e| !inner.live.contains(&e.id))
            .map(|e| (e.id, e.muted.clone()))
            .collect()
    }
}

/// Unmutes each left-over mute once its app has a stream again, then forgets it. Runs as long as
/// the app does: every 5 s while any remain, else it waits for a task to leave one behind.
pub async fn repair(journal: Journal, control: Arc<dyn Control>) {
    loop {
        let left = journal.leftovers();
        if left.is_empty() {
            journal.changed.notified().await;
            continue;
        }
        repair_once(&journal, &control, left).await;
        tokio::time::sleep(REPAIR_EVERY).await;
    }
}

async fn repair_once(journal: &Journal, control: &Arc<dyn Control>, left: Vec<(u64, Muted)>) {
    for (id, muted) in left {
        let c = control.clone();
        // Unmuted with no stream to see: WirePlumber may still hold the mute for the next one.
        if let Some(Ok(n)) = blocking(move || c.unmute(&muted)).await
            && n > 0
        {
            journal.forget(id);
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
    fn live_entries_are_not_leftovers_until_orphaned_and_survive_a_restart() {
        let p = path("restart");
        let _ = std::fs::remove_file(&p);
        let j = Journal::open(&p);
        let a = j.begin(&muted("Spotify"));
        let b = j.begin(&muted("Game"));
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
    fn the_journal_keeps_at_most_32_entries() {
        let j = Journal::in_memory();
        let ids: Vec<u64> = (0..40).map(|_| j.begin(&muted("x"))).collect();
        for &id in &ids {
            j.orphan(id);
        }
        let left: Vec<u64> = j.leftovers().into_iter().map(|(id, _)| id).collect();
        assert_eq!(left, ids[8..]);
    }
}
