//! Queue playback: the local files behind this member's queue entries.
//!
//! The room holds titles and lengths, never paths or URLs. `Files` maps this member's entries
//! back to files, local or fetched from a URL, and one task plays the file of the track the room
//! plays for this member (`RoomState::playing_track`) on the reserved queue source when it has one.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use mosh_audio::codec::{FRAME_LEN, JOIN_PACKETS};
use mosh_audio::effects::Chain;
use mosh_audio::file::FileSource;
use mosh_audio::loudness::Meter;
use mosh_audio::receive::TARGET_FRAMES;
use mosh_audio::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::latency::{self, Delay};
use mosh_core::progress::{self, Progress};
use mosh_core::room::{
    Effects, Intent, Repeat, RoomState, SourceInfo, SourceKind, apply, may_enqueue,
};
use mosh_core::wire::{MAX_LABEL_CHARS, MAX_SOURCES_PER_MEMBER, SAMPLE_RATE};
use tokio::sync::Notify;

use super::{AbortOnDrop, PUBLISH_WAIT, Worker, retire};
use crate::Room;
use crate::fetch::TempDownload;

const FRAME: Duration = Duration::from_millis(20);
const ENQUEUE_WAIT: Duration = Duration::from_secs(5);
/// Playback further behind its clock than this goes on from now. Up to here it sends the frames
/// it held back at once. A listener on the default buffer holds this much of a stream before it
/// plays, so a wake up to about 180 ms late leaves no gap. Further behind, those listeners have
/// run dry, and a longer burst would near the host's per-source rate limit and cut holes in the
/// song.
const MAX_LAG: Duration = Duration::from_millis(TARGET_FRAMES as u64 * 1000 / SAMPLE_RATE as u64);
/// While my entry plays, the task checks it this often. A `TrackEnded` the host never
/// applied goes out again, so a lost one stalls the queue for at most this long.
const END_RETRY: Duration = Duration::from_secs(1);
/// A play of a repeating entry lasts at least this long, so looping a click sends the host at
/// most one `TrackEnded` a second.
const MIN_REPEAT_PLAY: Duration = Duration::from_secs(1);
/// Frames of silence ahead of a track that takes the stage, for a listener with no round trip to the host: what a
/// player that joins does not sound of music, the one that goes out before the listener can have subscribed, and one
/// for a subscription that takes up to a frame longer than its round trip.
const LEAD: usize = JOIN_PACKETS + 2;
/// The longest round trip the silence covers, so a broken figure never holds a track up for long.
const MAX_LEAD_RTT_MS: u16 = 300;
/// The seek cell when no seek waits.
const NO_SEEK: u64 = u64::MAX;
/// How much of a track the loudness measure reads: ten minutes of 48 kHz stereo.
// shortcut: a track longer than this is measured by its first ten minutes and only ever turned
// down, so a long quiet mix plays as it is. Read the container's loudness tag if users queue
// hour-long mixes.
const MEASURE_LIMIT: usize = 10 * 60 * SAMPLE_RATE as usize * 2;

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

/// Something a caller keeps alive for as long as a queued entry and its playback need its file,
/// such as a library's handle that deletes the file once its entry is removed and the queue
/// lets go. [`TrackHold::playing`] runs on an async thread when playback of the file starts, so
/// it must not block.
pub trait TrackHold: Send + Sync {
    fn playing(&self) {}
}

/// The file behind one of my entries. A fetched file is temporary: it is deleted when the last
/// handle drops, once its entry has left the queue and its playback thread and the loudness
/// measurer have let go of it. A held file lives as long as its hold, which drops at the same
/// moment.
pub(super) struct TrackFile {
    path: PathBuf,
    /// A decoder hint for a file whose name has no extension, such as a download.
    ext: Option<String>,
    /// The link a download came from. It never leaves this machine.
    origin: Option<String>,
    /// The artist a download's site names, cleaned for the wire.
    artist: Option<String>,
    _temp: Option<TempDownload>,
    hold: Option<Arc<dyn TrackHold>>,
    gain: OnceLock<f32>,
}

impl TrackFile {
    pub(super) fn local(path: PathBuf) -> Self {
        Self {
            path,
            ext: None,
            origin: None,
            artist: None,
            _temp: None,
            hold: None,
            gain: OnceLock::new(),
        }
    }

    pub(super) fn temporary(
        temp: TempDownload,
        ext: Option<String>,
        origin: Option<String>,
        artist: Option<String>,
    ) -> Self {
        Self {
            path: temp.path().to_path_buf(),
            ext,
            origin,
            artist,
            _temp: Some(temp),
            hold: None,
            gain: OnceLock::new(),
        }
    }

    pub(super) fn held(path: PathBuf, hold: Arc<dyn TrackHold>, origin: Option<String>) -> Self {
        Self {
            path,
            ext: None,
            origin,
            artist: None,
            _temp: None,
            hold: Some(hold),
            gain: OnceLock::new(),
        }
    }

    fn playing(&self) {
        if let Some(h) = &self.hold {
            h.playing();
        }
    }

    /// The gain that brings the track to the loudness target without clipping. The first call
    /// measures the file with a decoder of its own, and one that comes while another measures
    /// waits for it. A file that cannot be opened or decoded gets 1.
    fn gain(&self) -> f32 {
        *self.gain.get_or_init(|| {
            let Ok(mut file) = self.open() else {
                return 1.0;
            };
            let (mut meter, mut chunk, mut taken) = (Meter::new(), Vec::new(), 0);
            let whole = loop {
                chunk.clear();
                let n = file.read(&mut chunk);
                if n == 0 {
                    break true;
                }
                meter.push(&chunk);
                taken += n;
                if taken >= MEASURE_LIMIT {
                    break false;
                }
            };
            meter.finish(whole).gain()
        })
    }

    fn open(&self) -> Result<FileSource, mosh_audio::file::FileError> {
        match &self.ext {
            Some(ext) => FileSource::open_as(&self.path, Some(ext)),
            None => FileSource::open(&self.path),
        }
    }
}

/// My queued entry's download. Holding it keeps a temporary file alive until the last holder (the
/// queue, the playback thread, this) drops. Made by [`crate::Session::queued_download`].
pub struct QueuedDownload {
    file: Arc<TrackFile>,
    /// The title the entry was queued under.
    pub title: String,
    pub duration_ms: Option<u32>,
}

impl QueuedDownload {
    pub(super) fn new(file: Arc<TrackFile>, title: String, duration_ms: Option<u32>) -> Self {
        Self {
            file,
            title,
            duration_ms,
        }
    }

    /// The file: temporary, or a saved download queued from the library. A temporary file may have
    /// no extension: see [`QueuedDownload::ext`].
    pub fn path(&self) -> &Path {
        &self.file.path
    }

    /// The media's own extension, a hint for the decoder. A file with no hint gives the
    /// extension of its own name.
    pub fn ext(&self) -> Option<&str> {
        self.file
            .ext
            .as_deref()
            .or_else(|| self.file.path.extension()?.to_str())
    }

    /// The link it came from, as [`crate::fetch::MediaUrl::origin`] gives it.
    pub fn origin(&self) -> &str {
        self.file.origin.as_deref().unwrap_or_default()
    }

    /// The artist the site names, if it names one.
    pub fn artist(&self) -> Option<&str> {
        self.file.artist.as_deref()
    }
}

/// How an entry is named. A file's title tag beats `fallback`, and `title` beats both.
pub(super) struct Naming {
    /// What the error says it could not queue.
    pub what: String,
    pub title: Option<String>,
    pub fallback: Option<String>,
    pub duration_ms: Option<u32>,
}

#[derive(Default)]
struct Inner {
    next_ticket: u64,
    pending: VecDeque<(u64, Arc<TrackFile>)>,
    my_paths: HashMap<u32, Option<Arc<TrackFile>>>,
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

    /// The link behind my entry `id`, if it is a download that is still queued.
    fn origin(&self, id: u32) -> Option<String> {
        self.lock().my_paths.get(&id)?.as_ref()?.origin.clone()
    }

    /// My entry `id`'s file, if it is a download (a file with an origin) that is still queued.
    fn download(&self, id: u32) -> Option<Arc<TrackFile>> {
        let file = self.lock().my_paths.get(&id)?.clone()?;
        file.origin.is_some().then_some(file)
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
        let Some(entry) = state.playing_track(me) else {
            return Head::NotMine;
        };
        match self.lock().my_paths.get(&entry.id) {
            Some(Some(file)) => Head::Play(Track {
                id: entry.id,
                play: entry.played,
                label: entry.title.chars().take(MAX_LABEL_CHARS).collect(),
                file: file.clone(),
            }),
            _ => Head::Orphan,
        }
    }
}

enum Head {
    Play(Track),
    /// My entry with no path, already being removed. The stage stays mine meanwhile.
    Orphan,
    /// Another member's track, an empty queue, my queue off stage in Open mode, or a mode where no
    /// queue plays.
    NotMine,
}

struct Track {
    id: u32,
    /// The entry's `played` count: a repeat of the same entry is a new play.
    play: u32,
    label: String,
    file: Arc<TrackFile>,
}

impl Track {
    /// The end of a play that ran: a repeating entry plays again.
    fn end(&self) -> Intent {
        Intent::TrackEnded {
            id: self.id,
            play: self.play,
        }
    }

    /// The end of an entry the task cannot play. It leaves the queue with its repeats, so a loop
    /// never comes straight back to a track that did not play.
    fn give_up(&self) -> Intent {
        Intent::RemoveQueued(self.id)
    }
}

/// One play of one entry, and whether its file failed to open.
struct Playing {
    id: u32,
    play: u32,
    unplayable: Arc<AtomicBool>,
    worker: Worker,
}

impl Playing {
    fn plays(&self, t: &Track) -> bool {
        (self.id, self.play) == (t.id, t.play)
    }
}

pub(super) struct Queue {
    files: Arc<Files>,
    /// Where my playing track should go on from, in the room's time, or [`NO_SEEK`]. The playback
    /// thread takes it before its next frame.
    seek: Arc<AtomicU64>,
    /// One `enqueue` at a time, so the oldest pending path is always the one being listed.
    one_at_a_time: tokio::sync::Mutex<()>,
    stop: Arc<Notify>,
    task: AbortOnDrop,
    /// Hands each new file to the thread that measures its loudness ahead of its play.
    measure: mpsc::Sender<Arc<TrackFile>>,
}

/// Measures one file at a time in the order they come, so the playback thread that paces 20 ms
/// frames is never starved. It ends when the queue drops its sender, after the file in hand. It
/// skips a file that left the queue while it waited. A temporary download whose other handles
/// drop is deleted when the measurer is done with it.
fn measurer(files: mpsc::Receiver<Arc<TrackFile>>) {
    for file in files {
        if Arc::strong_count(&file) > 1 {
            file.gain();
        }
    }
}

impl Queue {
    /// `own_ms` is this member's own delay, 0 while it plays nothing.
    pub(super) fn start(room: Arc<Room>, sent: Arc<AtomicU64>, own_ms: Arc<AtomicU16>) -> Self {
        let files = Arc::new(Files::default());
        let stop = Arc::new(Notify::new());
        let seek = Arc::new(AtomicU64::new(NO_SEEK));
        let task = tokio::spawn(run(
            room,
            files.clone(),
            sent,
            own_ms,
            seek.clone(),
            stop.clone(),
        ));
        let (measure, measuring) = mpsc::channel();
        // A thread that does not start drops its receiver, and then `play` measures each file.
        let _ = thread::Builder::new()
            .name("mosh-measure".into())
            .spawn(move || measurer(measuring));
        Self {
            files,
            seek,
            one_at_a_time: Default::default(),
            stop,
            task: AbortOnDrop(task),
            measure,
        }
    }

    /// Lets the task stop its playback thread and wait for it, so the thread lets go of the room
    /// before the session leaves. An abort in the middle of that wait would leave the thread
    /// holding the room.
    pub(super) async fn stop(mut self) {
        self.stop.notify_one();
        let _ = (&mut self.task.0).await;
    }

    pub(super) fn origin(&self, id: u32) -> Option<String> {
        self.files.origin(id)
    }

    pub(super) fn download(&self, id: u32) -> Option<Arc<TrackFile>> {
        self.files.download(id)
    }

    /// Asks my playing track to go on from `at_ms`, in the room's time.
    pub(super) fn seek(&self, at_ms: u32) {
        self.seek.store(at_ms.into(), Ordering::Relaxed);
    }

    /// Returns the title the entry was queued under.
    pub(super) async fn enqueue(
        &self,
        room: &Room,
        file: TrackFile,
        naming: Naming,
    ) -> Result<String> {
        let file = Arc::new(file);
        let opened = {
            let file = file.clone();
            tokio::task::spawn_blocking(move || {
                file.open()
                    .map(|f| (f.title(), f.titled_by_tag(), f.duration_ms()))
            })
        };
        let (own, tagged, own_ms) = opened
            .await?
            .with_context(|| format!("cannot queue {}", naming.what))?;
        let title = naming
            .title
            .or_else(|| tagged.then(|| own.clone()))
            .or(naming.fallback)
            .unwrap_or(own);
        let duration_ms = naming.duration_ms.or(own_ms).filter(|&ms| ms > 0);
        let _one = self.one_at_a_time.lock().await;
        may_enqueue(&room.state().borrow(), room.me())?;
        let measured = file.clone();
        let ticket = {
            let mut inner = self.files.lock();
            inner.next_ticket += 1;
            let ticket = inner.next_ticket;
            // Before the intent, so an entry never shows up with no path waiting for it.
            inner.pending.push_back((ticket, file));
            ticket
        };
        room.intent(Intent::Enqueue {
            title: title.clone(),
            duration_ms,
        });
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
        // A gone measurer only means nothing is levelled ahead: `play` measures for itself.
        let _ = self.measure.send(measured);
        Ok(title)
    }
}

/// The queue source stays published from one of my tracks to the next, so the stage never leaves
/// it between them.
async fn run(
    room: Arc<Room>,
    files: Arc<Files>,
    sent: Arc<AtomicU64>,
    own_ms: Arc<AtomicU16>,
    seek: Arc<AtomicU64>,
    stop: Arc<Notify>,
) {
    let peer = room.peer();
    let mut me = room.me();
    let mut state = room.state();
    let sender = Arc::new(Mutex::new(Sender::new(rand::random())));
    let mut playing: Option<Playing> = None;
    let mut label: Option<String> = None;
    let runs_on = Arc::new(AtomicBool::new(false));
    // The entry the sources-full message last named, so a resent end does not print it again.
    let mut warned_full = None;
    loop {
        let (orphans, head, sources_full) = {
            let s = state.borrow_and_update();
            // My index comes from the snapshot it is read with, so the two always agree.
            let found = s
                .members
                .iter()
                .find(|(_, m)| m.peer == peer)
                .map(|(&i, _)| i);
            if let Some(now) = found
                && now != me
            {
                // A host that stepped down rejoins under a new index. Its entries left with it,
                // and an entry at its old index is another member's.
                me = now;
                files.lock().my_paths.clear();
                label = None;
            }
            match found {
                Some(_) => {
                    let sources_full = s.members.get(&me).is_some_and(|m| {
                        m.sources.len() >= MAX_SOURCES_PER_MEMBER
                            && !m.sources.contains_key(&SourceId::QUEUE)
                    });
                    (files.sync(&s, me), files.head(&s, me), sources_full)
                }
                None => (Vec::new(), Head::NotMine, false),
            }
        };
        for id in orphans {
            room.intent(Intent::RemoveQueued(id));
        }
        if let Some(p) = &playing
            && !matches!(&head, Head::Play(t) if p.plays(t))
        {
            if let Some(p) = playing.take() {
                retire(p.worker).await;
            }
            continue; // the room may have moved on while the thread stopped
        }
        let mine = matches!(head, Head::Play(_));
        match head {
            // A full command queue or the host's intent limit can drop the thread's
            // `TrackEnded`. The reducer ignores an end for anything but my head at the play it
            // names, so a repeat is harmless. A file that would not open leaves the queue
            // instead, so a repeat of its entry does not try it again and again.
            Head::Play(t) if playing.as_ref().is_some_and(|p| p.worker.finished()) => {
                if playing
                    .as_ref()
                    .is_some_and(|p| p.unplayable.load(Ordering::Relaxed))
                {
                    room.intent(t.give_up());
                } else {
                    room.intent(t.end());
                }
            }
            Head::Play(_) if playing.is_some() => {}
            Head::Play(t) if sources_full => {
                if warned_full.replace(t.id) != Some(t.id) {
                    eprintln!(
                        "mosh: skipping a queued track: {MAX_SOURCES_PER_MEMBER} sources are published already, the most a member may have"
                    );
                }
                room.intent(t.give_up());
            }
            Head::Play(t) if label.as_deref() != Some(&t.label) => {
                room.intent(Intent::Publish(
                    SourceId::QUEUE,
                    SourceInfo {
                        label: t.label.clone(),
                        kind: SourceKind::File,
                        remote: Default::default(),
                    },
                ));
                if label.replace(t.label.clone()).is_none() {
                    // Who heard my last track no longer has a player of this source.
                    runs_on.store(false, Ordering::Relaxed);
                }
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
                room.intent(t.give_up());
                label = None;
            }
            Head::Play(t) => {
                t.file.playing();
                let (r, sender, sent) = (room.clone(), sender.clone(), sent.clone());
                let unplayable = Arc::new(AtomicBool::new(false));
                let (id, n, file, bad) = (t.id, t.play, t.file.clone(), unplayable.clone());
                let (own_ms, seek) = (own_ms.clone(), seek.clone());
                let runs_on = runs_on.clone();
                match Worker::spawn("mosh-queue", move |stop| {
                    let cells = Cells {
                        sent: &sent,
                        own_ms: &own_ms,
                        unplayable: &bad,
                        seek: &seek,
                        runs_on: &runs_on,
                        stop,
                    };
                    play(&r, (id, n), &file, &sender, cells)
                }) {
                    Ok(worker) => {
                        playing = Some(Playing {
                            id: t.id,
                            play: t.play,
                            unplayable,
                            worker,
                        })
                    }
                    Err(e) => {
                        eprintln!("mosh: cannot start playback: {e}");
                        room.intent(t.give_up());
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
    if let Some(p) = playing {
        retire(p.worker).await;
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

/// What the playback thread shares with the rest of the session.
struct Cells<'a> {
    /// Frames sent.
    sent: &'a AtomicU64,
    /// See [`Queue::start`].
    own_ms: &'a AtomicU16,
    /// Set when the file does not open.
    unplayable: &'a AtomicBool,
    /// See [`Queue::seek`].
    seek: &'a AtomicU64,
    /// Set when a play ran to its end and the next track is mine too.
    runs_on: &'a AtomicBool,
    stop: &'a AtomicBool,
}

/// What the room heard last of where my track stands, and when.
#[derive(Default)]
struct Told(Option<(Option<Progress>, Instant)>);

impl Told {
    /// Tells the room where the track stands when that is news: at the start, after a seek or a
    /// change of speed, and `None` at the end. A busy room hears it at a later frame.
    fn tell(&mut self, room: &Room, now: Option<Progress>) {
        let news = match self.0 {
            None => true,
            Some((told, at)) => progress::news(told, ms(at.elapsed()), now),
        };
        if news && room.set_progress(SourceId::QUEUE, now).is_ok() {
            self.0 = Some((now, Instant::now()));
        }
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Where a play stands `frames` into a track of `length_ms` at `speed` percent, in the room's
/// time. `None` for a track of no known length.
fn standing(frames: u64, length_ms: Option<u32>, speed: u16) -> Option<Progress> {
    let at_ms = frames as f64 * 1000.0 / f64::from(SAMPLE_RATE);
    progress::at_rate(
        at_ms,
        f64::from(length_ms?),
        f64::from(speed) / 100.0,
        false,
    )
}

/// Where in the track `room_ms` of the room's time falls at `speed` percent: a minute in at
/// 200 % is two into the track. Short of the end of a track of known length, so the seek lands.
fn into_track(room_ms: u64, speed: u16, length_ms: Option<u32>) -> u32 {
    let mut to = room_ms.saturating_mul(speed.into()) / 100;
    if let Some(len) = length_ms {
        to = to.min(u64::from(len).saturating_sub(1));
    }
    u32::try_from(to).unwrap_or(u32::MAX)
}

/// Plays one file, the play `n` of entry `id`, in 20 ms frames on the monotonic clock, then ends
/// it with `TrackEnded`. A stop sends nothing: a mode change, or in Open mode anyone taking the
/// stage, stops the track but leaves its entry in the queue, to play again from the
/// start when it is the current track again. A file that does not open leaves the queue,
/// and `unplayable` tells the task so, which sends the same again if that intent is lost. The
/// room hears where the track stands from its start to its end or stop, and a seek moves it.
fn play(
    room: &Room,
    (id, n): (u32, u32),
    track: &TrackFile,
    sender: &Mutex<Sender>,
    cells: Cells<'_>,
) {
    let Cells {
        sent,
        own_ms,
        unplayable,
        seek,
        runs_on,
        stop,
    } = cells;
    let follows = runs_on.swap(false, Ordering::Relaxed);
    // A seek asked for before this play is not for it.
    seek.store(NO_SEEK, Ordering::Relaxed);
    let mut file = match track.open() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("mosh: cannot play {}: {e}", track.path.display());
            unplayable.store(true, Ordering::Relaxed);
            room.intent(Intent::RemoveQueued(id));
            return;
        }
    };
    // One gain for the whole play, repeats and seeks included. It waits for a measure in progress
    // on this file, or measures now when the measurer has not reached it.
    // shortcut: a skip or `close` that comes during the measure waits for it, under a second for
    // a four-minute track. Check `stop` between chunks if users queue files that take longer to
    // read.
    let gain = track.gain();
    let started = Instant::now();
    let mut emit = |seq: u32, payload: &[u8]| {
        room.send_audio(SourceId::QUEUE, seq, payload);
        sent.fetch_add(1, Ordering::Relaxed);
    };
    // The entry's effects as the room holds them. Any member can change them while it plays, and
    // the next frame takes them.
    let mut state = room.state();
    // An entry that left the queue (a skip, a removal) keeps the effects it had: the task stops
    // this thread at once, and the frames until then must not jump to normal speed.
    let effects_of = |s: &RoomState| s.queue.iter().find(|e| e.id == id).map(|e| e.effects);
    let mut chain = Chain::new(effects_of(&state.borrow_and_update()).unwrap_or(Effects::NONE));
    let length_ms = state
        .borrow()
        .queue
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.duration_ms)
        .or(file.duration_ms());
    let mut told = Told::default();
    // The track's frame where the chain began: a seek starts a new chain there.
    let mut from = 0;
    let (mut due, mut frame) = (Instant::now(), vec![0.0; FRAME_LEN]);
    // A player does not sound the first packets of a stream it joins, so silence goes ahead of the track. It keeps the
    // pace of the track, because a burst would be gone before a listener has subscribed. Whoever heard a track of mine
    // run on into this one has a player in step, and would only hear a gap. After a play that was stopped nobody can
    // tell: the stage can have gone to another member and come back before my task looked at the room again.
    if !follows {
        let frames = lead(&room.delays().borrow(), room.me());
        for _ in 0..frames {
            if stopped_before(due, stop) {
                told.tell(room, None);
                return;
            }
            let mut sender = sender.lock().unwrap_or_else(|e| e.into_inner());
            sender.push_silence(&mut emit);
            due = next_due(due, Instant::now());
        }
    }
    loop {
        if stopped_before(due, stop) {
            told.tell(room, None);
            return;
        }
        if state.has_changed().unwrap_or(false)
            && let Some(fx) = effects_of(&state.borrow_and_update())
        {
            chain.set(fx);
        }
        let asked = seek.swap(NO_SEEK, Ordering::Relaxed);
        if asked != NO_SEEK {
            let fx = chain.effects();
            let to = into_track(asked, fx.speed, length_ms);
            match file.seek(to) {
                Ok(()) => {
                    chain = Chain::new(fx);
                    from = u64::from(to) * u64::from(SAMPLE_RATE) / 1000;
                }
                Err(e) => eprintln!("mosh: cannot seek in {}: {e}", track.path.display()),
            }
        }
        told.tell(
            room,
            standing(from + chain.position(), length_ms, chain.effects().speed),
        );
        // shortcut: an open or read that never returns (a FIFO, a dead network share) holds a
        // skip and `close` until it returns, read on a thread they can abandon if users hit that.
        let mut read = |buf: &mut Vec<f32>| {
            let from = buf.len();
            let n = file.read(buf);
            if gain != 1.0 {
                buf[from..].iter_mut().for_each(|s| *s *= gain);
            }
            n
        };
        if !chain.frame(&mut read, &mut frame) {
            break;
        }
        sender
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(&frame, &mut emit);
        due = next_due(due, Instant::now());
    }
    told.tell(room, None);
    let end = Intent::TrackEnded { id, play: n };
    let (next_is_mine, repeats) = after_end(&room.state().borrow(), room.me(), &end);
    // Listeners play out their buffers before the stage moves to someone else.
    let mut until = Instant::now();
    if !next_is_mine {
        let mine = own_ms.load(Ordering::Relaxed);
        let tail_ms = latency::tail_ms(&room.delays().borrow(), Some(mine));
        until += Duration::from_millis(tail_ms.into());
    }
    if repeats {
        until = until.max(started + MIN_REPEAT_PLAY);
    }
    if !stopped_before(until, stop) {
        runs_on.store(next_is_mine, Ordering::Relaxed);
        room.intent(end);
    }
}

/// Frames of silence ahead of a track that takes the stage. A listener subscribes when it hears of the track, so the
/// host forwards it nothing for a round trip, and the one furthest away sets the length.
fn lead(table: &[(MemberIdx, Delay)], me: MemberIdx) -> usize {
    let others = table.iter().filter(|(who, _)| *who != me);
    let rtt = others.map(|(_, d)| d.rtt_ms).max().unwrap_or(0);
    LEAD + usize::from(rtt.min(MAX_LEAD_RTT_MS)) / FRAME.as_millis() as usize
}

/// What `end` does to the room, as the host will apply it: whether the next track the room plays
/// for me (`playing_track`) is mine, and whether the entry plays again. In Open, Elected and Multi
/// that is my next track while my queue keeps its seat, whoever's entry heads the queue.
fn after_end(state: &RoomState, me: MemberIdx, end: &Intent) -> (bool, bool) {
    let Intent::TrackEnded { id, play } = *end else {
        return (false, false);
    };
    let repeats = state
        .playing_track(me)
        .is_some_and(|e| e.id == id && e.played == play && e.repeat != Repeat::Off);
    let mut after = state.clone();
    let _ = apply(&mut after, me, end.clone(), 0);
    let next_is_mine = after.playing_track(me).is_some();
    (next_is_mine, repeats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::{PeerAddr, PeerId, StreamKey};
    use mosh_core::room::Seat;
    use mosh_core::room::{ModeKind, QueueEntry, apply, join};
    use std::path::Path;

    /// The first packet goes out at once and one more every 20 ms, so a listener 30 ms away misses two.
    #[test]
    fn the_silence_ahead_of_a_track_outlasts_what_the_furthest_listener_misses() {
        const ME: u8 = 1;
        for (rtts, missed) in [
            (&[][..], 1),
            (&[0, 5], 1),
            (&[0, 30, 8], 2),
            (&[0, 19, 100, 41], 6),
            // My own way to the host is not one a listener waits for.
            (&[200, 30], 2),
        ] {
            let row = |(i, &rtt_ms): (usize, &u16)| {
                let own_ms = None;
                (MemberIdx(ME + i as u8), Delay { rtt_ms, own_ms })
            };
            let table: Vec<_> = rtts.iter().enumerate().map(row).collect();
            let heard = lead(&table, MemberIdx(ME)) - missed;
            assert_eq!(heard, JOIN_PACKETS + 1, "{rtts:?}");
        }
        let (rtt_ms, own_ms) = (latency::MAX_MS, None);
        let broken = lead(&[(MemberIdx(0), Delay { rtt_ms, own_ms })], MemberIdx(ME));
        assert!(broken <= 20, "{broken} frames for a broken figure");
    }

    fn state(mode: ModeKind, queue: &[(u32, u8)]) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..3 {
            join(
                &mut s,
                PeerId([i; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        apply(&mut s, MemberIdx(0), Intent::SetMode(mode), 0).unwrap();
        s.queue = queue
            .iter()
            .map(|&(id, owner)| QueueEntry {
                id,
                owner: MemberIdx(owner),
                title: format!("t{id}"),
                duration_ms: None,
                repeat: Repeat::Off,
                played: 0,
                effects: Effects::NONE,
            })
            .collect();
        s
    }

    fn pending(paths: &[&str]) -> Inner {
        let mut i = Inner::default();
        for (n, p) in paths.iter().enumerate() {
            i.pending.push_back((n as u64, local(p)));
        }
        i
    }

    fn local(p: &str) -> Arc<TrackFile> {
        Arc::new(TrackFile::local(p.into()))
    }

    fn path_of(i: &Inner, id: u32) -> Option<&Path> {
        i.my_paths[&id].as_deref().map(|f| f.path.as_path())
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
            assert_eq!(path_of(&i, id), Some(Path::new(path)));
        }
    }

    #[test]
    fn my_new_entries_take_the_pending_paths_in_order() {
        let mut i = pending(&["a", "b", "c"]);
        let s = state(ModeKind::Queue, &[(4, 0), (5, 1), (6, 2), (7, 1)]);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(path_of(&i, 5), Some(Path::new("a")));
        assert_eq!(path_of(&i, 7), Some(Path::new("b")));
        assert_eq!(i.my_paths.len(), 2);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(i.pending.len(), 1, "the same state again takes no path");
        let s = state(ModeKind::Queue, &[(5, 1), (7, 1), (9, 1)]);
        assert!(i.sync(&s, ME).is_empty());
        assert_eq!(path_of(&i, 9), Some(Path::new("c")));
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
        files.lock().pending.push_back((1, local("a")));
        let s = state(ModeKind::Queue, &[(5, 1)]);
        files.sync(&s, ME);
        let Head::Play(head) = files.head(&s, ME) else {
            panic!("my head does not play")
        };
        assert_eq!(
            (head.id, head.label.as_str(), head.file.path.as_path()),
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
            "my queue is not on stage"
        );
        let orphan = state(ModeKind::Queue, &[(6, 1)]);
        files.sync(&orphan, ME);
        assert!(matches!(files.head(&orphan, ME), Head::Orphan));
    }

    #[test]
    fn in_open_mode_my_first_track_plays_while_my_queue_holds_the_stage() {
        let files = Files::default();
        files.lock().pending.push_back((1, local("a")));
        files.lock().pending.push_back((2, local("b")));
        let mut s = state(ModeKind::Open, &[(4, 0), (5, 1), (6, 1)]);
        files.sync(&s, ME);
        assert!(matches!(files.head(&s, ME), Head::NotMine), "off stage");
        s.stage = vec![Seat::new(StreamKey {
            member: ME,
            source: SourceId::QUEUE,
        })];
        let Head::Play(t) = files.head(&s, ME) else {
            panic!("my first track does not play")
        };
        assert_eq!((t.id, t.file.path.as_path()), (5, Path::new("a")));
        assert!(
            matches!(files.head(&s, MemberIdx(0)), Head::NotMine),
            "the room's head is not on stage"
        );
    }

    #[test]
    fn only_my_queued_downloads_name_their_link() {
        let files = Files::default();
        let link = Some("https://example.com/a.mp3".to_owned());
        let temp = TempDownload::new(tempfile::NamedTempFile::new().unwrap().into_temp_path());
        files.lock().pending.push_back((1, local("a")));
        files.lock().pending.push_back((
            2,
            Arc::new(TrackFile::temporary(temp, None, link.clone(), None)),
        ));
        files.sync(&state(ModeKind::Queue, &[(5, 1), (6, 1), (7, 2)]), ME);
        assert_eq!(files.origin(5), None, "a local file");
        assert_eq!(files.origin(6), link);
        assert_eq!(files.origin(7), None, "another member's entry");
        files.sync(&state(ModeKind::Queue, &[(5, 1)]), ME);
        assert_eq!(files.origin(6), None, "it left the queue");
    }

    struct NoHold;
    impl TrackHold for NoHold {}

    #[test]
    fn only_my_queued_downloads_can_be_kept() {
        let files = Files::default();
        let temp = TempDownload::new(tempfile::NamedTempFile::new().unwrap().into_temp_path());
        let link = Some("https://example.com/a.mp3".to_owned());
        let download = TrackFile::temporary(temp, Some("mp3".into()), link, Some("Ann".into()));
        let held = TrackFile::held("h".into(), Arc::new(NoHold), None);
        let saved = TrackFile::held(
            "s.mp3".into(),
            Arc::new(NoHold),
            Some("https://example.com/s.mp3".into()),
        );
        {
            let mut inner = files.lock();
            inner.pending.push_back((1, local("a")));
            inner.pending.push_back((2, Arc::new(download)));
            inner.pending.push_back((3, Arc::new(held)));
            inner.pending.push_back((4, Arc::new(saved)));
        }
        files.sync(
            &state(ModeKind::Queue, &[(5, 1), (6, 1), (7, 1), (10, 1), (8, 2)]),
            ME,
        );
        assert!(files.download(5).is_none(), "a local file");
        assert!(files.download(7).is_none(), "a held file with no origin");
        let saved = QueuedDownload::new(files.download(10).unwrap(), "S".into(), None);
        assert_eq!(
            (saved.ext(), saved.origin()),
            (Some("mp3"), "https://example.com/s.mp3"),
            "a saved download queued from the library, its ext from its name"
        );
        assert!(files.download(8).is_none(), "another member's entry");
        assert!(files.download(9).is_none(), "an entry that never was");
        let d = QueuedDownload::new(files.download(6).unwrap(), "T".into(), Some(5));
        assert_eq!(
            (d.ext(), d.origin(), d.artist()),
            (Some("mp3"), "https://example.com/a.mp3", Some("Ann"))
        );
        files.sync(&state(ModeKind::Queue, &[(5, 1)]), ME);
        assert!(files.download(6).is_none(), "it left the queue");
    }

    #[test]
    fn a_queued_download_keeps_its_file_until_it_drops() {
        let files = Files::default();
        let temp = TempDownload::new(tempfile::NamedTempFile::new().unwrap().into_temp_path());
        let path = temp.path().to_path_buf();
        let link = Some("https://example.com/a.mp3".to_owned());
        let file = Arc::new(TrackFile::temporary(temp, None, link, None));
        files.lock().pending.push_back((1, file));
        files.sync(&state(ModeKind::Queue, &[(5, 1)]), ME);
        let d = QueuedDownload::new(files.download(5).unwrap(), "T".into(), None);
        files.sync(&state(ModeKind::Queue, &[]), ME);
        assert!(path.exists(), "a copy may be in progress");
        assert_eq!(d.path(), path);
        drop(d);
        assert!(!path.exists());
    }

    #[test]
    fn a_long_title_makes_a_label_the_host_accepts() {
        let files = Files::default();
        files.lock().pending.push_back((1, local("a")));
        let mut s = state(ModeKind::Queue, &[(5, 1)]);
        s.queue[0].title = "é".repeat(128);
        files.sync(&s, ME);
        let Head::Play(Track { label, .. }) = files.head(&s, ME) else {
            panic!("my head does not play")
        };
        assert!(mosh_core::wire::valid_label(&label), "{label}");
    }

    #[test]
    fn a_temporary_file_lives_until_its_last_handle_drops() {
        let temp = TempDownload::new(tempfile::NamedTempFile::new().unwrap().into_temp_path());
        let path = temp.path().to_path_buf();
        let mut i = Inner::default();
        let link = Some("https://example.com/a.mp3".to_owned());
        i.pending.push_back((
            0,
            Arc::new(TrackFile::temporary(
                temp,
                Some("mp3".into()),
                link.clone(),
                None,
            )),
        ));
        i.sync(&state(ModeKind::Queue, &[(5, 1)]), ME);
        assert_eq!(i.my_paths[&5].as_ref().unwrap().origin, link);
        let playing = i.my_paths[&5].clone().unwrap();
        i.sync(&state(ModeKind::Queue, &[]), ME);
        assert!(path.exists(), "the playback thread still holds it");
        drop(playing);
        assert!(!path.exists());
    }

    #[test]
    fn the_head_names_its_play() {
        let files = Files::default();
        files.lock().pending.push_back((1, local("a")));
        let mut s = state(ModeKind::Queue, &[(5, 1)]);
        s.queue[0].played = 7;
        files.sync(&s, ME);
        let Head::Play(t) = files.head(&s, ME) else {
            panic!("my head does not play")
        };
        assert_eq!(t.end(), Intent::TrackEnded { id: 5, play: 7 });
    }

    #[test]
    fn the_end_of_a_play_knows_who_plays_next() {
        let end = |s: &RoomState| {
            let e = &s.queue[0];
            after_end(
                s,
                ME,
                &Intent::TrackEnded {
                    id: e.id,
                    play: e.played,
                },
            )
        };
        let mut s = state(ModeKind::Queue, &[(5, 1)]);
        assert_eq!(end(&s), (false, false), "the queue empties");
        s.queue[0].repeat = Repeat::Loop;
        assert_eq!(end(&s), (true, true), "a loop alone plays again at once");
        let mut s = state(ModeKind::Queue, &[(5, 1), (6, 2)]);
        s.queue[0].repeat = Repeat::Times(1);
        assert_eq!(end(&s), (false, true), "a friend's turn comes first");
        let mut s = state(ModeKind::Queue, &[(5, 1), (6, 1)]);
        assert_eq!(end(&s), (true, false), "my next track");
        s.queue[0].repeat = Repeat::Loop;
        let stale = after_end(&s, ME, &Intent::TrackEnded { id: 5, play: 3 });
        assert!(!stale.1, "an end of another play repeats nothing");
    }

    #[test]
    fn in_open_mode_the_end_of_a_play_follows_my_queue_not_the_head() {
        let end = |s: &RoomState, id| after_end(s, ME, &Intent::TrackEnded { id, play: 0 });
        let mine = vec![Seat::new(StreamKey {
            member: ME,
            source: SourceId::QUEUE,
        })];
        // A friend's entry heads the queue, as turns slot it between my tracks.
        let mut s = state(ModeKind::Open, &[(4, 0), (5, 1), (6, 1)]);
        s.stage = mine.clone();
        assert_eq!(end(&s, 5), (true, false), "my next track, no tail");
        s.queue[1].repeat = Repeat::Loop;
        assert_eq!(end(&s, 5), (true, true), "a loop keeps its 1 s floor");
        let mut s = state(ModeKind::Open, &[(4, 0), (5, 1)]);
        s.stage = mine.clone();
        assert_eq!(end(&s, 5), (false, false), "my last track frees the stage");
    }

    /// A listener holds 200 ms of a stream before it plays, so a frame that late still plays in
    /// time when the frames held back with it follow at once. A macOS CI runner wakes a 20 ms
    /// wait up to 160 ms late, again and again.
    #[test]
    fn a_wake_within_the_listeners_buffer_catches_up() {
        let t = Instant::now();
        let woke = t + FRAME + Duration::from_millis(160);
        assert_eq!(next_due(t, woke), t + FRAME);
        // The host forwards the frames held back only while they fit its burst.
        let held_back = MAX_LAG.as_millis() / FRAME.as_millis() + 1;
        assert!(held_back as f64 <= crate::router::BURST);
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

    #[test]
    fn the_rooms_time_runs_at_the_tracks_speed() {
        let p = standing(60 * 48_000, Some(200_000), 200).unwrap();
        assert_eq!((p.at_ms, p.length_ms, p.paused), (30_000, 100_000, false));
        let p = standing(60 * 48_000, Some(200_000), 50).unwrap();
        assert_eq!((p.at_ms, p.length_ms), (120_000, 400_000));
        assert_eq!(standing(48_000, None, 100), None, "no length, no progress");
        assert_eq!(into_track(30_000, 200, Some(200_000)), 60_000);
        assert_eq!(into_track(30_000, 50, None), 15_000);
        assert_eq!(
            into_track(500_000, 100, Some(200_000)),
            199_999,
            "short of the end"
        );
    }

    #[test]
    fn every_member_sees_a_track_in_the_time_it_takes_at_its_speed() {
        // A 1:48 track, a minute in.
        let (frames, length) = (60 * 48_000, Some(108_000));
        let heard = |speed| standing(frames, length, speed).map(|p| (p.at_ms, p.length_ms));
        assert_eq!(heard(100), Some((60_000, 108_000)));
        assert_eq!(
            heard(85),
            Some((70_588, 127_059)),
            "1:48 at 85 % takes 2:07"
        );
        assert_eq!(heard(105), Some((57_143, 102_857)), "and 1:43 at 105 %");
        // A speed change mid-song keeps the place in the track, so the line does not move, and
        // the rest of the song takes its new time: 48 s left at 100 %, 56.5 s at 85 %.
        let (at, len) = heard(85).unwrap();
        let place = f64::from(at) / f64::from(len) - 60_000.0 / 108_000.0;
        assert!(
            place.abs() < 1e-5,
            "the line stays put, to the rounding of a millisecond"
        );
        assert_eq!(len - at, 56_471);
        // The scrubber's time maps back to the same place, to the millisecond.
        assert_eq!(into_track(70_588, 85, length), 59_999);
        assert_eq!(into_track(57_143, 105, length), 60_000);
        assert_eq!(into_track(60_000, 100, length), 60_000);
    }

    /// A 16-bit mono 48 kHz WAV of `samples` in a temporary file.
    fn wav(samples: &[i16]) -> tempfile::TempPath {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut b = b"RIFF".to_vec();
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend([1, 0, 1, 0]);
        b.extend(48_000u32.to_le_bytes());
        b.extend(96_000u32.to_le_bytes());
        b.extend([2, 0, 16, 0]);
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        let file = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&file, b).unwrap();
        file
    }

    #[test]
    fn a_quiet_track_is_raised_until_its_peak_meets_the_ceiling_and_no_further() {
        // Quiet tone with one spike: the target asks for almost 3 times the gain, the peak allows
        // 2.3.
        let mut x: Vec<i16> = (0..144_000)
            .map(|i| ((i as f64 * 0.0287).sin() * 1_600.0) as i16)
            .collect();
        x[70_000] = 13_000;
        let file = wav(&x);
        let track = TrackFile::local(file.to_path_buf());
        let gain = track.gain();
        let peak = 13_000.0 / 32_768.0;
        assert!((gain * peak - 0.9).abs() < 0.005, "gain {gain}");
    }

    #[test]
    fn a_loud_track_is_turned_down_and_one_that_does_not_decode_plays_as_it_is() {
        let x: Vec<i16> = (0..144_000)
            .map(|i| ((i as f64 * 0.0287).sin() * 30_000.0) as i16)
            .collect();
        let file = wav(&x);
        assert!(TrackFile::local(file.to_path_buf()).gain() < 0.5);
        assert_eq!(TrackFile::local("/no/such/file.mp3".into()).gain(), 1.0);
        let junk = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&junk, b"not audio").unwrap();
        assert_eq!(TrackFile::local(junk.to_path_buf()).gain(), 1.0);
    }
}
