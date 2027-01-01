//! "Show what's playing": what each of this member's shares plays, read from its own player and
//! told to the room. See `docs/design/now-playing.md`.
//!
//! [`Watcher`] runs one task per tracked share. While the share's switch is on, the task asks the
//! share's player what it plays, or holds paused, every 2 s, on a blocking thread, and tells the
//! room when that changes, a flip between paused and playing included. While it is off, the task
//! reads nothing and the room shows nothing. Where the player stands in its track goes with the
//! song as a [`Progress`]: once when it starts, again only when it leaves the course the room
//! runs on by itself (a seek, a pause, a new length), and `None` once it has no timeline. Text is cleaned to the room's rules and art is
//! fetched, scaled and encoded here ([`art`]), once per track. The caller tracks a share after
//! `publish` and lets go of it on stop; unpublishing clears the song in the room.

pub mod art;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mosh_audio::log;
use mosh_audio::playing as reader;
use mosh_core::ids::SourceId;
use mosh_core::playing::{self, Art, Playing};
use mosh_core::progress::{self, Progress};
use mosh_core::wire::{MAX_TITLE_CHARS, clean_text};
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use mosh_audio::playing::{ArtRef, Found, Now, PlayingError, Target, Timeline, known_player};

/// How often a share asks its player. A track change shows within this and the room's 2 s limit.
const POLL: Duration = Duration::from_secs(2);
/// A read that takes longer is skipped this time.
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Art that takes longer, fetch and encode together, is left out of the song.
const ART_BUDGET: Duration = Duration::from_secs(8);

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Where songs come from. A trait so tests use a fake player.
pub trait Reader: Send + Sync + 'static {
    /// What the share's player plays, or holds paused (`Found::paused`). Blocks.
    fn read(&self, target: &Target) -> Result<Option<Found>, PlayingError>;
    /// What [`Reader::read`] finds and where the player stands in it, when it says. Blocks. A
    /// reader that knows no timeline keeps this default, and the room shows no progress.
    fn now(&self, target: &Target) -> Result<Option<Now>, PlayingError> {
        Ok(self.read(target)?.map(Now::untimed))
    }
    /// The bytes of art the player keeps on this machine. Blocks.
    fn load_art(&self, art: &ArtRef) -> Result<Vec<u8>, PlayingError>;
    /// The bytes at an `https` URL the player named.
    fn fetch(&self, url: String) -> BoxFuture<Result<Vec<u8>, String>>;
}

/// This machine's players, through `mosh_audio::playing`.
pub struct System;

impl Reader for System {
    fn read(&self, target: &Target) -> Result<Option<Found>, PlayingError> {
        Ok(reader::read(target)?.map(|n| n.song))
    }
    fn now(&self, target: &Target) -> Result<Option<Now>, PlayingError> {
        reader::read(target)
    }
    fn load_art(&self, art: &ArtRef) -> Result<Vec<u8>, PlayingError> {
        reader::load_art(art)
    }
    fn fetch(&self, url: String) -> BoxFuture<Result<Vec<u8>, String>> {
        Box::pin(async move { art::fetch(&url).await })
    }
}

/// What a share's task tells the room.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// What the share plays: `Room::set_playing`.
    Song(Option<Playing>),
    /// Where it stands in it: `Room::set_progress`.
    Progress(Option<Progress>),
}

/// Tells the room what a share plays: `Room::set_playing` and `Room::set_progress`, or a recorder
/// in tests. An error means the room did not hear it, and the watcher says it again at the next
/// poll.
pub type Announce = Arc<dyn Fn(SourceId, News) -> Result<(), &'static str> + Send + Sync>;

struct Share {
    show: watch::Sender<bool>,
    /// Held while the switch changes or goes and while the task checks it and tells the room, so
    /// no song leaves once `set_show(false)`, `untrack` or a `track` that replaces it returned.
    gate: Arc<Mutex<()>>,
    task: JoinHandle<()>,
}

pub struct Watcher {
    reader: Arc<dyn Reader>,
    announce: Announce,
    poll: Duration,
    shares: Mutex<HashMap<SourceId, Share>>,
}

impl Watcher {
    pub fn new(reader: Arc<dyn Reader>, announce: Announce) -> Watcher {
        Watcher::with_poll(reader, announce, POLL)
    }

    fn with_poll(reader: Arc<dyn Reader>, announce: Announce, poll: Duration) -> Watcher {
        Watcher {
            reader,
            announce,
            poll,
            shares: Mutex::new(HashMap::new()),
        }
    }

    fn shares(&self) -> std::sync::MutexGuard<'_, HashMap<SourceId, Share>> {
        self.shares.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts reading what `target` plays for the share `source`, shown while `show` is on. A
    /// share tracked already is replaced. Call it on a tokio runtime.
    pub fn track(&self, source: SourceId, target: Target, show: bool) {
        let mut shares = self.shares();
        // The old task goes first, so nothing it says can follow the new task's first word.
        if let Some(old) = shares.remove(&source) {
            old.retire();
        }
        let (tx, rx) = watch::channel(show);
        let gate = Arc::new(Mutex::new(()));
        let task = tokio::spawn(watch_share(
            source,
            target,
            Switch {
                show: rx,
                gate: gate.clone(),
            },
            self.reader.clone(),
            self.announce.clone(),
            self.poll,
        ));
        let share = Share {
            show: tx,
            gate,
            task,
        };
        shares.insert(source, share);
    }

    /// Turns a share's switch on or off. Off takes effect at once: once this returns, nothing the
    /// player said reaches the room, a read in flight is dropped, and the task clears the song.
    /// False for a share that is not tracked.
    pub fn set_show(&self, source: SourceId, show: bool) -> bool {
        match self.shares().get(&source) {
            Some(s) => {
                let _gate = lock(&s.gate);
                s.show.send_replace(show);
                true
            }
            None => false,
        }
    }

    /// The share's switch, or `None` for a share that is not tracked.
    pub fn show(&self, source: SourceId) -> Option<bool> {
        self.shares().get(&source).map(|s| *s.show.borrow())
    }

    /// Stops reading for the share. Unpublishing it clears its song in the room.
    pub fn untrack(&self, source: SourceId) {
        if let Some(s) = self.shares().remove(&source) {
            s.retire();
        }
    }

    pub fn close(&self) {
        for (_, s) in self.shares().drain() {
            s.retire();
        }
    }
}

impl Share {
    /// Stops the share's task. An abort does not stop a task that runs on another thread right
    /// now, so the switch's sender goes while the gate is held: once this returns, the task
    /// finds the share gone at the gate and says nothing more.
    fn retire(self) {
        let Share { show, gate, task } = self;
        task.abort();
        let _gate = lock(&gate);
        drop(show);
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.close();
    }
}

fn lock(gate: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    gate.lock().unwrap_or_else(|e| e.into_inner())
}

/// A share's switch, as its task sees it.
struct Switch {
    show: watch::Receiver<bool>,
    gate: Arc<Mutex<()>>,
}

impl Switch {
    /// Ends once the switch is off. Never ends after the watcher let go of the share, whose task
    /// it aborts.
    async fn off(&mut self) {
        if self.show.wait_for(|on| !*on).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// What one ask of the player found.
enum Read {
    Song(Now),
    Nothing,
    /// It failed or took too long, and why: what shows stays.
    Failed(String),
}

/// What one round found: the song, and where it stood when the player was asked.
struct Heard {
    song: Option<Playing>,
    progress: Option<Progress>,
    at: Instant,
}

impl Heard {
    fn nothing() -> Heard {
        Heard {
            song: None,
            progress: None,
            at: Instant::now(),
        }
    }
}

/// The progress the room heard last, for the song it heard with it.
struct Told {
    song: Option<Playing>,
    progress: Option<Progress>,
    at: Instant,
}

impl Told {
    /// Whether the room should hear `heard`'s progress: it goes with another song, it has come or
    /// gone, or it left the course the room runs on.
    fn news(told: Option<&Told>, heard: &Heard) -> bool {
        let Some(told) = told else { return true };
        let ago = ms(heard.at.saturating_duration_since(told.at));
        told.song != heard.song || progress::news(told.progress, ago, heard.progress)
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// One share's task. It says a song only when it differs from the last one the room heard, and
/// where it stands only after the room heard that song.
async fn watch_share(
    source: SourceId,
    target: Target,
    mut switch: Switch,
    reader: Arc<dyn Reader>,
    announce: Announce,
    poll: Duration,
) {
    let target = Arc::new(target);
    let mut said: Option<Option<Playing>> = None;
    let mut told: Option<Told> = None;
    let mut cache = ArtCache::default();
    let mut pending: Option<JoinHandle<Result<Option<Now>, PlayingError>>> = None;
    loop {
        let heard = if *switch.show.borrow_and_update() {
            let work = async {
                let at = Instant::now();
                let read = read(&reader, &target, &mut pending).await;
                log::changed("playing", &source.0.to_string(), || {
                    let found = match &read {
                        Read::Song(_) => "has a song",
                        Read::Nothing => "has no song",
                        Read::Failed(why) => why,
                    };
                    format!("source {}, {}: {found}", source.0, target.for_log())
                });
                match read {
                    Read::Song(now) => {
                        let paused = now.song.paused;
                        let song = song(now.song, &reader, &mut cache).await;
                        let progress = song.as_ref().and(now.timeline).and_then(|t| {
                            progress::at_rate(
                                t.position_ms as f64,
                                t.length_ms as f64,
                                t.rate,
                                paused,
                            )
                        });
                        Some(Heard { song, progress, at })
                    }
                    Read::Nothing => Some(Heard::nothing()),
                    Read::Failed(_) => None,
                }
            };
            tokio::select! {
                biased;
                // Turned off mid-read: what the player said is dropped.
                () = switch.off() => Some(Heard::nothing()),
                heard = work => heard,
            }
        } else {
            Some(Heard::nothing())
        };
        {
            let _gate = lock(&switch.gate);
            if switch.show.has_changed().is_err() {
                // The watcher let go of the share.
                return;
            }
            let heard = if *switch.show.borrow() {
                heard
            } else {
                Some(Heard::nothing())
            };
            if let Some(heard) = heard {
                if said.as_ref() != Some(&heard.song)
                    && announce(source, News::Song(heard.song.clone())).is_ok()
                {
                    said = Some(heard.song.clone());
                }
                if said.as_ref() == Some(&heard.song) && Told::news(told.as_ref(), &heard) {
                    // Where it stands now, not when the player was asked: art may have taken
                    // seconds.
                    let now = heard.progress.map(|p| p.after(ms(heard.at.elapsed())));
                    if announce(source, News::Progress(now)).is_ok() {
                        told = Some(Told {
                            song: heard.song,
                            progress: heard.progress,
                            at: heard.at,
                        });
                    }
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(poll) => {}
            changed = switch.show.changed() => if changed.is_err() { return },
        }
    }
}

/// Asks the player on a blocking thread. The thread's handle waits in `pending` until the read
/// ends, so a read that timed out or was dropped skips the next asks until its thread is done,
/// and a hung player cannot pile up threads.
async fn read(
    reader: &Arc<dyn Reader>,
    target: &Arc<Target>,
    pending: &mut Option<JoinHandle<Result<Option<Now>, PlayingError>>>,
) -> Read {
    if pending.as_ref().is_some_and(|h| !h.is_finished()) {
        return Read::Failed("an earlier read still hangs".into());
    }
    let (reader, target) = (reader.clone(), target.clone());
    let handle = pending.insert(tokio::task::spawn_blocking(move || reader.now(&target)));
    let Ok(done) = tokio::time::timeout(READ_TIMEOUT, handle).await else {
        return Read::Failed("the read took too long".into());
    };
    *pending = None;
    match done {
        Ok(Ok(Some(now))) => Read::Song(now),
        // A system that cannot tell shows nothing.
        Ok(Ok(None) | Err(PlayingError::Unsupported)) => Read::Nothing,
        Ok(Err(PlayingError::Backend(why))) => Read::Failed(why),
        Err(_) => Read::Failed("the read panicked".into()),
    }
}

/// The song in the room's form, or `None` when its title cleans to nothing visible. An artist
/// with nothing visible is left out, and so is art that fails. A song keeps its art across a flip
/// between paused and playing: the cache's key holds no paused flag.
async fn song(found: Found, reader: &Arc<dyn Reader>, cache: &mut ArtCache) -> Option<Playing> {
    let title = clean_text(&found.title, MAX_TITLE_CHARS);
    let mut artist = clean_text(&found.artist, MAX_TITLE_CHARS);
    if !playing::shows_text(&title) {
        return None;
    }
    if !playing::shows_text(&artist) {
        artist.clear();
    }
    let art = match found.art {
        Some(r) => cache.get(r, &title, &artist, reader).await,
        None => None,
    };
    let mut p = Playing {
        title,
        artist,
        art,
        paused: found.paused,
    };
    if playing::check(&p).is_err() {
        p.art = None;
    }
    playing::check(&p).is_ok().then_some(p)
}

/// The art of the current track. The key holds the title and artist as well, because Music's
/// art reference names the player, not the track.
#[derive(Default)]
struct ArtCache {
    last: Option<Cached>,
}

struct Cached {
    key: (ArtRef, String, String),
    art: Option<Art>,
    /// How many times this track's art has loaded.
    loads: u8,
}

/// How many times the art of one track loads, on as many reads in a row. A Windows media session
/// may set its thumbnail after its title, so its art loads again on the next read: that load
/// replaces the art unless it fails. Any other reference names its art, or loads it once.
fn loads(r: &ArtRef) -> u8 {
    match r {
        ArtRef::Smtc { .. } => 2,
        _ => 1,
    }
}

impl ArtCache {
    async fn get(
        &mut self,
        r: ArtRef,
        title: &str,
        artist: &str,
        reader: &Arc<dyn Reader>,
    ) -> Option<Art> {
        let key = (r, title.to_owned(), artist.to_owned());
        if let Some(c) = &mut self.last
            && c.key == key
        {
            if c.loads < loads(&key.0) {
                // Counted once it ends: a load dropped with the switch is tried again.
                let again = load(key.0, reader).await;
                c.loads += 1;
                if again.is_some() {
                    c.art = again;
                }
            }
            return c.art.clone();
        }
        let art = load(key.0.clone(), reader).await;
        self.last = Some(Cached {
            key,
            art: art.clone(),
            loads: 1,
        });
        art
    }
}

async fn load(r: ArtRef, reader: &Arc<dyn Reader>) -> Option<Art> {
    tokio::time::timeout(ART_BUDGET, make_art(r, reader.clone()))
        .await
        .ok()
        .flatten()
}

async fn make_art(r: ArtRef, reader: Arc<dyn Reader>) -> Option<Art> {
    let bytes = match r {
        ArtRef::Https(url) => reader.fetch(url).await.ok()?,
        other => tokio::task::spawn_blocking(move || reader.load_art(&other))
            .await
            .ok()?
            .ok()?,
    };
    tokio::task::spawn_blocking(move || art::encode(&bytes))
        .await
        .ok()?
}

#[cfg(test)]
mod tests;
