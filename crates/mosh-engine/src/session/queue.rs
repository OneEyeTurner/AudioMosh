//! Queue playback: the local files behind this member's queue entries.
//!
//! The room holds titles and lengths, never paths. `Files` maps this member's entries back to
//! paths, and one task plays the file of the queue head on the reserved queue source when the
//! head is mine.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use mosh_audio::codec::FRAME_LEN;
use mosh_audio::file::FileSource;
use mosh_audio::receive::TARGET_FRAMES;
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::room::{Intent, Mode, RoomState, SourceInfo, SourceKind, may_enqueue};
use mosh_core::wire::{MAX_LABEL_CHARS, MAX_SOURCES_PER_MEMBER, SAMPLE_RATE};
use tokio::sync::Notify;

use super::{AbortOnDrop, PUBLISH_WAIT, Worker, retire};
use crate::Room;

const FRAME: Duration = Duration::from_millis(20);
const ENQUEUE_WAIT: Duration = Duration::from_secs(5);
/// A track not followed by one of mine waits this long after its last frame, so listeners play
/// out their buffers before the stage moves: their jitter target plus 50 ms.
const TAIL: Duration = Duration::from_millis(TARGET_FRAMES as u64 * 1000 / SAMPLE_RATE as u64 + 50);
/// Playback further behind its clock than this goes on from now. A burst of the missed frames
/// would overrun the host's per-source rate limit and cut holes in the song.
const MAX_LAG: Duration = Duration::from_millis(100);
/// While my entry is the head, the task checks it this often. A `TrackEnded` the host never
/// applied goes out again, so a lost one stalls the queue for at most this long.
const END_RETRY: Duration = Duration::from_secs(1);

/// `Session::enqueue` waited for the host to list the entry and gave up. The host may be gone, so
/// a caller with more files to queue stops instead of waiting again for each.
#[derive(Debug)]
pub struct NotListed;

impl std::fmt::Display for NotListed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the host did not list the entry within {} s",
            ENQUEUE_WAIT.as_secs()
        )
    }
}

impl std::error::Error for NotListed {}

#[derive(Default)]
struct Inner {
    next_ticket: u64,
    pending: VecDeque<(u64, PathBuf)>,
    my_paths: HashMap<u32, Option<PathBuf>>,
}

impl Inner {
    /// The host applies one member's intents in order, so my new entries, in queue order, take the
    /// pending paths oldest first. Returns my new entries that found no path.
    fn sync(&mut self, state: &RoomState, me: MemberIdx) -> Vec<u32> {
        self.my_paths
            .retain(|id, _| state.queue.iter().any(|e| e.id == *id));
        let mut orphans = Vec::new();
        for e in &state.queue {
            if e.owner != me || self.my_paths.contains_key(&e.id) {
                continue;
            }
            let path = self.pending.pop_front().map(|(_, p)| p);
            if path.is_none() {
                orphans.push(e.id);
            }
            self.my_paths.insert(e.id, path);
        }
        orphans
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
        let mut inner = self.lock();
        let pending = inner.pending.len();
        let orphans = inner.sync(state, me);
        if inner.pending.len() < pending {
            self.mapped.notify_waiters();
        }
        orphans
    }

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

    fn head(&self, state: &RoomState, me: MemberIdx) -> Head {
        let Some(entry) = state
            .queue
            .first()
            .filter(|e| e.owner == me && state.mode == Mode::Queue)
        else {
            return Head::NotMine;
        };
        match self.lock().my_paths.get(&entry.id) {
            Some(Some(path)) => Head::Play(Track {
                id: entry.id,
                label: entry.title.chars().take(MAX_LABEL_CHARS).collect(),
                path: path.clone(),
            }),
            _ => Head::Orphan,
        }
    }
}

enum Head {
    Play(Track),
    /// My entry with no path, already being removed. The stage stays mine meanwhile.
    Orphan,
    /// Another member's entry, an empty queue, or a mode other than Queue.
    NotMine,
}

struct Track {
    id: u32,
    label: String,
    path: PathBuf,
}

pub(super) struct Queue {
    files: Arc<Files>,
    /// One `enqueue` at a time, so the oldest pending path is always the one being listed.
    one_at_a_time: tokio::sync::Mutex<()>,
    stop: Arc<Notify>,
    task: AbortOnDrop,
}

impl Queue {
    pub(super) fn start(room: Arc<Room>, sent: Arc<AtomicU64>) -> Self {
        let files = Arc::new(Files::default());
        let stop = Arc::new(Notify::new());
        let task = tokio::spawn(run(room, files.clone(), sent, stop.clone()));
        Self {
            files,
            one_at_a_time: Default::default(),
            stop,
            task: AbortOnDrop(task),
        }
    }

    /// Lets the task stop its playback thread and wait for it, so the thread lets go of the room
    /// before the session leaves. An abort in the middle of that wait would leave the thread
    /// holding the room.
    pub(super) async fn stop(mut self) {
        self.stop.notify_one();
        let _ = (&mut self.task.0).await;
    }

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
        may_enqueue(&room.state().borrow(), room.me())?;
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
        if listed.is_err() {
            let mut inner = self.files.lock();
            if let Some(i) = inner.pending.iter().position(|p| p.0 == ticket) {
                inner.pending.remove(i);
                return Err(NotListed.into());
            }
        }
        Ok(())
    }
}

/// The queue source stays published from one of my tracks to the next, so the stage never leaves
/// it between them.
async fn run(room: Arc<Room>, files: Arc<Files>, sent: Arc<AtomicU64>, stop: Arc<Notify>) {
    let me = room.me();
    let mut state = room.state();
    let sender = Arc::new(Mutex::new(Sender::new(rand::random())));
    let mut playing: Option<(u32, Worker)> = None;
    let mut label: Option<String> = None;
    // The entry the sources-full message last named, so a resent end does not print it again.
    let mut warned_full = None;
    loop {
        let (orphans, head, sources_full) = {
            let s = state.borrow_and_update();
            let sources_full = s.members.get(&me).is_some_and(|m| {
                m.sources.len() >= MAX_SOURCES_PER_MEMBER
                    && !m.sources.contains_key(&SourceId::QUEUE)
            });
            (files.sync(&s, me), files.head(&s, me), sources_full)
        };
        for id in orphans {
            room.intent(Intent::RemoveQueued(id));
        }
        if let Some((id, _)) = &playing
            && !matches!(&head, Head::Play(t) if t.id == *id)
        {
            if let Some((_, worker)) = playing.take() {
                retire(worker).await;
            }
            continue; // the room may have moved on while the thread stopped
        }
        let mine = matches!(head, Head::Play(_));
        match head {
            // A full command queue or the host's intent limit can drop the thread's
            // `TrackEnded`. The reducer ignores an end for anything but my head, so a repeat
            // is harmless.
            Head::Play(t) if playing.as_ref().is_some_and(|(_, w)| w.finished()) => {
                room.intent(Intent::TrackEnded(t.id));
            }
            Head::Play(_) if playing.is_some() => {}
            Head::Play(t) if sources_full => {
                if warned_full.replace(t.id) != Some(t.id) {
                    eprintln!(
                        "mosh: skipping a queued track: {MAX_SOURCES_PER_MEMBER} sources are published already, the most a member may have"
                    );
                }
                room.intent(Intent::TrackEnded(t.id));
            }
            Head::Play(t) if label.as_deref() != Some(&t.label) => {
                room.intent(Intent::Publish(
                    SourceId::QUEUE,
                    SourceInfo {
                        label: t.label.clone(),
                        kind: SourceKind::File,
                    },
                ));
                label = Some(t.label.clone());
                let listed = tokio::select! {
                    biased;
                    () = stop.notified() => break,
                    listed = tokio::time::timeout(
                        PUBLISH_WAIT,
                        state.wait_for(|s| {
                            s.members
                                .get(&me)
                                .and_then(|m| m.sources.get(&SourceId::QUEUE))
                                .is_some_and(|i| i.label == t.label)
                        }),
                    ) => listed,
                };
                if listed.is_ok_and(|r| r.is_ok()) {
                    continue;
                }
                eprintln!("mosh: the host did not list the queue source, skipping a track");
                // A host that lists it late must not keep a silent source on the stage.
                room.intent(Intent::Unpublish(SourceId::QUEUE));
                room.intent(Intent::TrackEnded(t.id));
                label = None;
            }
            Head::Play(t) => {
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
            Head::Orphan => {}
            Head::NotMine => {
                if label.take().is_some() {
                    room.intent(Intent::Unpublish(SourceId::QUEUE));
                }
            }
        }
        tokio::select! {
            biased;
            () = stop.notified() => break,
            r = state.changed() => if r.is_err() { break },
            // Rechecks my head, so the queue moves on even when an intent that ends it was lost.
            // It runs while my track plays too: nothing else wakes the task when the thread
            // finishes, and the thread's own `TrackEnded` may be the one that was lost.
            () = tokio::time::sleep(END_RETRY), if mine => {}
        }
    }
    if let Some((_, worker)) = playing {
        retire(worker).await;
    }
}

fn stopped_before(deadline: Instant, stop: &AtomicBool) -> bool {
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        thread::park_timeout(left); // `Worker`'s drop unparks it
    }
    stop.load(Ordering::Relaxed)
}

fn next_due(due: Instant, now: Instant) -> Instant {
    let next = due + FRAME;
    if now > next + MAX_LAG { now } else { next }
}

/// Plays one file in 20 ms frames on the monotonic clock, then ends its entry. A stop sends no
/// `TrackEnded`: a mode change stops the track but leaves its entry at the head, to play again
/// when Queue mode returns.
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
    let (mut due, mut pcm) = (Instant::now(), Vec::new());
    loop {
        if stopped_before(due, stop) {
            return;
        }
        // shortcut: an open or read that never returns (a FIFO, a dead network share) holds a
        // skip and `close` until it returns, read on a thread they can abandon if users hit that.
        while pcm.len() < FRAME_LEN && file.read(&mut pcm) > 0 {}
        if pcm.is_empty() {
            break;
        }
        pcm.resize(pcm.len().max(FRAME_LEN), 0.0);
        sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(&pcm[..FRAME_LEN], &mut emit);
        pcm.drain(..FRAME_LEN);
        due = next_due(due, Instant::now());
    }
    let me = room.me();
    let next_is_mine = room
        .state()
        .borrow()
        .queue
        .get(1)
        .is_some_and(|e| e.owner == me);
    if next_is_mine || !stopped_before(Instant::now() + TAIL, stop) {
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

    fn add(s: &mut RoomState, who: u8) -> u32 {
        let id = s.next_queue_id;
        let track = Intent::Enqueue {
            title: "t".into(),
            duration_ms: None,
        };
        apply(s, MemberIdx(who), track, 0).unwrap();
        id
    }

    #[test]
    fn my_entries_slotted_between_others_take_the_paths_in_order() {
        let mut s = state(ModeKind::Queue, &[]);
        for _ in 0..5 {
            add(&mut s, 0);
        }
        let mut i = pending(&["a", "b", "c"]);
        let a = add(&mut s, 1);
        let b = add(&mut s, 1);
        assert!(i.sync(&s, ME).is_empty());
        let c = add(&mut s, 1);
        assert!(i.sync(&s, ME).is_empty());
        // The reducer slots each of mine between the other member's entries, not at the end.
        let owners: Vec<u8> = s.queue.iter().map(|e| e.owner.0).collect();
        assert_eq!(owners, [0, 0, 1, 0, 1, 0, 1, 0]);
        for (id, path) in [(a, "a"), (b, "b"), (c, "c")] {
            assert_eq!(i.my_paths[&id].as_deref(), Some(Path::new(path)));
        }
    }

    #[test]
    fn my_new_entries_take_the_pending_paths_in_order() {
        let mut i = pending(&["a", "b", "c"]);
        let s = state(ModeKind::Queue, &[(4, 0), (5, 1), (6, 2), (7, 1)]);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(i.my_paths[&5].as_deref(), Some(Path::new("a")));
        assert_eq!(i.my_paths[&7].as_deref(), Some(Path::new("b")));
        assert_eq!(i.my_paths.len(), 2);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(i.pending.len(), 1, "the same state again takes no path");
        let s = state(ModeKind::Queue, &[(5, 1), (7, 1), (9, 1)]);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(i.my_paths[&9].as_deref(), Some(Path::new("c")));
    }

    #[test]
    fn removed_entries_forget_their_path() {
        let mut i = pending(&["a", "b"]);
        i.sync(&state(ModeKind::Queue, &[(5, 1), (7, 1)]), ME);
        i.sync(&state(ModeKind::Queue, &[(7, 1)]), ME);
        assert_eq!(i.my_paths.keys().copied().collect::<Vec<_>>(), [7]);
        i.sync(&state(ModeKind::Queue, &[]), ME);
        assert!(i.my_paths.is_empty());
    }

    #[test]
    fn an_entry_with_no_pending_path_is_an_orphan_reported_once() {
        let mut i = pending(&["a"]);
        let s = state(ModeKind::Queue, &[(5, 1), (6, 1)]);
        assert_eq!(i.sync(&s, ME), [6]);
        assert!(i.sync(&s, ME).is_empty());
    }

    #[test]
    fn only_my_head_in_queue_mode_plays() {
        let files = Files::default();
        files.lock().pending.push_back((1, "a".into()));
        let s = state(ModeKind::Queue, &[(5, 1)]);
        files.sync(&s, ME);
        let Head::Play(head) = files.head(&s, ME) else {
            panic!("my head does not play")
        };
        assert_eq!(
            (head.id, head.label.as_str(), head.path.as_path()),
            (5, "t5", Path::new("a"))
        );
        assert!(matches!(files.head(&s, MemberIdx(2)), Head::NotMine));
        let behind = state(ModeKind::Queue, &[(4, 0), (5, 1)]);
        assert!(
            matches!(files.head(&behind, ME), Head::NotMine),
            "not the head"
        );
        let open = state(ModeKind::Open, &[(5, 1)]);
        assert!(
            matches!(files.head(&open, ME), Head::NotMine),
            "not Queue mode"
        );
        let orphan = state(ModeKind::Queue, &[(6, 1)]);
        files.sync(&orphan, ME);
        assert!(matches!(files.head(&orphan, ME), Head::Orphan));
    }

    #[test]
    fn a_long_title_makes_a_label_the_host_accepts() {
        let files = Files::default();
        files.lock().pending.push_back((1, "a".into()));
        let mut s = state(ModeKind::Queue, &[(5, 1)]);
        s.queue[0].title = "é".repeat(128);
        files.sync(&s, ME);
        let Head::Play(Track { label, .. }) = files.head(&s, ME) else {
            panic!("my head does not play")
        };
        assert!(mosh_core::wire::valid_label(&label), "{label}");
    }

    #[test]
    fn a_stall_moves_the_clock_instead_of_bursting() {
        let t = Instant::now();
        assert_eq!(next_due(t, t), t + FRAME, "on time");
        assert_eq!(
            next_due(t, t + MAX_LAG),
            t + FRAME,
            "a short delay catches up"
        );
        let stalled = t + FRAME + MAX_LAG + Duration::from_millis(1);
        assert_eq!(next_due(t, stalled), stalled, "a stall plays on from now");
    }
}
