//! Queue playback: the local files behind this member's queue entries.
//!
//! The room only knows titles. `Files` maps this member's entries back to paths, and one task
//! plays the file of the queue head on the reserved queue source when the head is mine.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::file::FileSource;
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::room::{Intent, Mode, RoomState, SourceInfo, SourceKind};
use mosh_core::wire::{MAX_LABEL_CHARS, MAX_QUEUE};
use tokio::sync::Notify;

use super::{AbortOnDrop, PUBLISH_WAIT, Worker};
use crate::Room;

const FRAME: Duration = Duration::from_millis(20);
/// How long `enqueue` waits for the host to list the entry.
const ENQUEUE_WAIT: Duration = Duration::from_secs(5);
/// A track that hands the stage to another member waits this long after its last frame, so the
/// listeners' jitter buffers (200 ms target) play it out before the stage moves.
const TAIL: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Inner {
    next_ticket: u64,
    /// Paths sent with an `Enqueue` the host has not listed yet, oldest first.
    pending: VecDeque<(u64, PathBuf)>,
    /// My entries by id. `None` for an entry that got no path.
    by_id: HashMap<u32, Option<PathBuf>>,
}

impl Inner {
    /// The host applies one member's intents in order, so my new entries, in queue order, are the
    /// pending paths, oldest first. Entries that left the queue are forgotten. Returns whether an
    /// entry got a path, and the entries that found no path to take.
    fn sync(&mut self, state: &RoomState, me: MemberIdx) -> (bool, Vec<u32>) {
        self.by_id
            .retain(|id, _| state.queue.iter().any(|e| e.id == *id));
        let (mut mapped, mut orphans) = (false, Vec::new());
        for e in &state.queue {
            if e.owner != me || self.by_id.contains_key(&e.id) {
                continue;
            }
            let path = self.pending.pop_front().map(|(_, p)| p);
            if path.is_some() {
                mapped = true;
            } else {
                orphans.push(e.id);
            }
            self.by_id.insert(e.id, path);
        }
        (mapped, orphans)
    }
}

#[derive(Default)]
struct Files {
    inner: Mutex<Inner>,
    mapped: Notify,
}

impl Files {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sync(&self, state: &RoomState, me: MemberIdx) -> Vec<u32> {
        let (mapped, orphans) = self.lock().sync(state, me);
        if mapped {
            self.mapped.notify_waiters();
        }
        orphans
    }

    /// Resolves once the task has given `ticket`'s path to an entry.
    async fn wait_mapped(&self, ticket: u64) {
        loop {
            let notified = self.mapped.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.lock().pending.iter().any(|p| p.0 == ticket) {
                return;
            }
            notified.await;
        }
    }

    /// The head of the queue when it is mine, the room is in Queue mode, and its file is known.
    fn head(&self, state: &RoomState, me: MemberIdx) -> Option<Track> {
        let entry = state
            .queue
            .first()
            .filter(|e| e.owner == me && state.mode == Mode::Queue)?;
        let path = self.lock().by_id.get(&entry.id)?.clone()?;
        Some(Track {
            id: entry.id,
            label: entry.title.chars().take(MAX_LABEL_CHARS).collect(),
            path,
        })
    }
}

struct Track {
    id: u32,
    /// A title is up to 128 characters, a label 64.
    label: String,
    path: PathBuf,
}

pub(super) struct Queue {
    files: Arc<Files>,
    /// One `enqueue` at a time, so the oldest pending path is always the one being listed.
    one_at_a_time: tokio::sync::Mutex<()>,
    task: AbortOnDrop,
}

impl Queue {
    pub(super) fn start(room: Arc<Room>, sent: Arc<AtomicU64>) -> Self {
        let files = Arc::new(Files::default());
        let task = tokio::spawn(run(room, files.clone(), sent));
        Self {
            files,
            one_at_a_time: Default::default(),
            task: AbortOnDrop(task),
        }
    }

    /// Stops the task and its playback, and waits until they let go of the room.
    pub(super) async fn stop(mut self) {
        self.task.0.abort();
        let _ = (&mut self.task.0).await;
    }

    /// Opens the file off the async threads, sends its title and length, and returns once the
    /// host has listed the entry. The path stays here.
    pub(super) async fn enqueue(&self, room: &Room, path: PathBuf) -> Result<()> {
        let opened = {
            let path = path.clone();
            tokio::task::spawn_blocking(move || {
                FileSource::open(&path).map(|f| (f.title(), f.duration_ms()))
            })
        };
        let (title, duration_ms) = opened
            .await?
            .with_context(|| format!("cannot queue {}", path.display()))?;
        let _one = self.one_at_a_time.lock().await;
        ensure!(
            room.state().borrow().queue.len() < MAX_QUEUE,
            "the queue is full"
        );
        let ticket = {
            let mut inner = self.files.lock();
            inner.next_ticket += 1;
            let ticket = inner.next_ticket;
            // Before the intent, so an entry never shows up with no path waiting for it.
            inner.pending.push_back((ticket, path));
            ticket
        };
        room.intent(Intent::Enqueue { title, duration_ms });
        let listed = tokio::time::timeout(ENQUEUE_WAIT, self.files.wait_mapped(ticket)).await;
        // shortcut: an Enqueue the host lists after this timeout takes the next pending path,
        // raise ENQUEUE_WAIT or add request ids if hosts that slow show up.
        if listed.is_err() && self.files.lock().pending.iter().any(|p| p.0 == ticket) {
            self.files.lock().pending.retain(|p| p.0 != ticket);
            bail!(
                "the host did not list the entry within {} s",
                ENQUEUE_WAIT.as_secs()
            );
        }
        Ok(())
    }
}

/// Follows the room state and plays the file of my queue head on the queue source. The source stays
/// published from one of my tracks to the next, so the stage never leaves it between them, and only
/// its label changes.
async fn run(room: Arc<Room>, files: Arc<Files>, sent: Arc<AtomicU64>) {
    let me = room.me();
    let mut state = room.state();
    let sender = Arc::new(Mutex::new(Sender::new(rand::random())));
    let mut playing: Option<(u32, Worker)> = None;
    let mut label: Option<String> = None;
    loop {
        let (orphans, mine_head, want) = {
            let s = state.borrow_and_update();
            let mine_head = s.mode == Mode::Queue && s.queue.first().is_some_and(|e| e.owner == me);
            (files.sync(&s, me), mine_head, files.head(&s, me))
        };
        for id in orphans {
            room.intent(Intent::RemoveQueued(id));
        }
        match want {
            Some(t) if playing.as_ref().is_some_and(|p| p.0 == t.id) => {}
            Some(t) => {
                // A skip, a removal or the last track's end: stop at once.
                playing = None;
                if label.as_deref() != Some(&t.label) {
                    room.intent(Intent::Publish(
                        SourceId::QUEUE,
                        SourceInfo {
                            label: t.label.clone(),
                            kind: SourceKind::File,
                        },
                    ));
                    label = Some(t.label.clone());
                    let listed = tokio::time::timeout(
                        PUBLISH_WAIT,
                        state.wait_for(|s| {
                            s.members
                                .get(&me)
                                .and_then(|m| m.sources.get(&SourceId::QUEUE))
                                .is_some_and(|i| i.label == t.label)
                        }),
                    )
                    .await;
                    if listed.is_ok_and(|r| r.is_ok()) {
                        continue; // the head may have changed while waiting
                    }
                    eprintln!("mosh: the host did not list the queue source, skipping a track");
                    room.intent(Intent::TrackEnded(t.id));
                    label = None;
                } else {
                    let (r, sender, sent) = (room.clone(), sender.clone(), sent.clone());
                    let (id, path) = (t.id, t.path);
                    match Worker::spawn("mosh-queue", move |stop| {
                        play(&r, id, &path, &sender, &sent, stop)
                    }) {
                        Ok(w) => playing = Some((id, w)),
                        Err(e) => {
                            eprintln!("mosh: cannot start playback: {e}");
                            room.intent(Intent::TrackEnded(id));
                        }
                    }
                }
            }
            None => {
                playing = None;
                // A head of mine with no path is an orphan, already being removed. Anything else
                // means the stage is not mine.
                if !mine_head && label.take().is_some() {
                    room.intent(Intent::Unpublish(SourceId::QUEUE));
                }
            }
        }
        if state.changed().await.is_err() {
            return;
        }
    }
}

/// Sleeps until `deadline`. False when `stop` ended the wait.
fn wait_until(deadline: Instant, stop: &AtomicBool) -> bool {
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        thread::park_timeout(left); // `Worker`'s drop unparks it
    }
    !stop.load(Ordering::Relaxed)
}

/// Plays one file in 20 ms frames on the monotonic clock, then ends its entry. A stop ends the
/// entry nowhere: the room already moved on.
fn play(
    room: &Room,
    id: u32,
    path: &Path,
    sender: &Mutex<Sender>,
    sent: &AtomicU64,
    stop: &AtomicBool,
) {
    let mut file = match FileSource::open(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("mosh: cannot play {}: {e}", path.display());
            room.intent(Intent::TrackEnded(id));
            return;
        }
    };
    let mut emit = |seq: u32, payload: &[u8]| {
        room.send_audio(SourceId::QUEUE, seq, payload);
        sent.fetch_add(1, Ordering::Relaxed);
    };
    let (start, mut pcm) = (Instant::now(), Vec::new());
    for n in 0u32.. {
        if !wait_until(start + FRAME * n, stop) {
            return;
        }
        while pcm.len() < FRAME_LEN && file.read(&mut pcm) > 0 {}
        if pcm.is_empty() {
            break;
        }
        pcm.resize(pcm.len().max(FRAME_LEN), 0.0); // the last frame is padded with silence
        sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(&pcm[..FRAME_LEN], &mut emit);
        pcm.drain(..FRAME_LEN);
    }
    let me = room.me();
    let next_is_mine = room
        .state()
        .borrow()
        .queue
        .get(1)
        .is_some_and(|e| e.owner == me);
    if next_is_mine || wait_until(Instant::now() + TAIL, stop) {
        room.intent(Intent::TrackEnded(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::PeerId;
    use mosh_core::room::{ModeKind, QueueEntry, apply, join};

    fn state(mode: ModeKind, queue: &[(u32, u8)]) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..3 {
            join(&mut s, PeerId([i; 32]), format!("m{i}")).unwrap();
        }
        apply(&mut s, MemberIdx(0), Intent::SetMode(mode), 0).unwrap();
        s.queue = queue
            .iter()
            .map(|&(id, owner)| QueueEntry {
                id,
                owner: MemberIdx(owner),
                title: format!("t{id}"),
                duration_ms: None,
            })
            .collect();
        s
    }

    fn pending(paths: &[&str]) -> Inner {
        let mut i = Inner::default();
        for (n, p) in paths.iter().enumerate() {
            i.pending.push_back((n as u64, p.into()));
        }
        i
    }

    const ME: MemberIdx = MemberIdx(1);

    #[test]
    fn my_new_entries_take_the_pending_paths_in_order() {
        let mut i = pending(&["a", "b", "c"]);
        // Entries of other members take none, and mine map in queue order.
        let s = state(ModeKind::Queue, &[(4, 0), (5, 1), (6, 2), (7, 1)]);
        assert_eq!(i.sync(&s, ME), (true, vec![]));
        assert_eq!(i.by_id[&5].as_deref(), Some(Path::new("a")));
        assert_eq!(i.by_id[&7].as_deref(), Some(Path::new("b")));
        assert_eq!(i.by_id.len(), 2);
        // The same state again changes nothing, and a later entry takes the next path.
        assert_eq!(i.sync(&s, ME), (false, vec![]));
        let s = state(ModeKind::Queue, &[(5, 1), (7, 1), (9, 1)]);
        assert_eq!(i.sync(&s, ME), (true, vec![]));
        assert_eq!(i.by_id[&9].as_deref(), Some(Path::new("c")));
    }

    #[test]
    fn removed_entries_forget_their_path() {
        let mut i = pending(&["a", "b"]);
        i.sync(&state(ModeKind::Queue, &[(5, 1), (7, 1)]), ME);
        i.sync(&state(ModeKind::Queue, &[(7, 1)]), ME);
        assert_eq!(i.by_id.keys().copied().collect::<Vec<_>>(), [7]);
        i.sync(&state(ModeKind::Queue, &[]), ME);
        assert!(i.by_id.is_empty());
    }

    #[test]
    fn an_entry_with_no_pending_path_is_an_orphan_reported_once() {
        let mut i = pending(&["a"]);
        let s = state(ModeKind::Queue, &[(5, 1), (6, 1)]);
        assert_eq!(i.sync(&s, ME), (true, vec![6]));
        assert_eq!(i.sync(&s, ME), (false, vec![]));
    }

    #[test]
    fn only_my_head_in_queue_mode_plays() {
        let files = Files::default();
        files.lock().pending.push_back((1, "a".into()));
        let s = state(ModeKind::Queue, &[(5, 1)]);
        files.sync(&s, ME);
        let head = files.head(&s, ME).unwrap();
        assert_eq!(
            (head.id, head.label.as_str(), head.path.as_path()),
            (5, "t5", Path::new("a"))
        );
        assert!(files.head(&s, MemberIdx(2)).is_none(), "not my entry");
        let behind = state(ModeKind::Queue, &[(4, 0), (5, 1)]);
        assert!(files.head(&behind, ME).is_none(), "not the head");
        let open = state(ModeKind::Open, &[(5, 1)]);
        assert!(files.head(&open, ME).is_none(), "not Queue mode");
    }

    #[test]
    fn a_long_title_makes_a_label_the_host_accepts() {
        let files = Files::default();
        files.lock().pending.push_back((1, "a".into()));
        let mut s = state(ModeKind::Queue, &[(5, 1)]);
        s.queue[0].title = "é".repeat(128);
        files.sync(&s, ME);
        let label = files.head(&s, ME).unwrap().label;
        assert!(mosh_core::wire::valid_label(&label), "{label}");
    }
}
