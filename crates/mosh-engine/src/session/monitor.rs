//! Hear it with the room: my own app share, played back to me as late as my friends hear it. The
//! rules are `mosh_core::monitor` (when the player may be silent) and `mosh_core::latency` (how
//! late the copy plays). Here a task feeds them what is so and carries out what they say, and the
//! share's own thread, which owns the capture, sends the copy and silences the player.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::latency::{self, Buffer};
use mosh_core::monitor::{Action, Inputs, Monitor, Player, Share, Status};
use mosh_core::room::{RoomState, SourceKind};
use mosh_core::wire::{FRAME_SAMPLES, SAMPLE_RATE};
use tokio::sync::watch;

use super::{Feed, Sink};
use crate::Room;

/// The copy's stream in my own sink. No member has this index, so the copy never meets a stream
/// of the room, and keeps its player when a new host gives me another index.
pub(super) const KEY: StreamKey = StreamKey {
    member: MemberIdx(u8::MAX),
    source: SourceId(0),
};

const TICK: Duration = Duration::from_millis(20);
/// How long a silence or a restore that failed waits before the same is tried again.
const RETRY: Duration = Duration::from_secs(1);

/// What the user asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Wish {
    pub on: bool,
    pub nudge_ms: i16,
    pub buffer: Buffer,
}

impl Wish {
    /// The buffer target of the others' streams on stage. The nudge moves my own copy instead
    /// while one plays (`copied`).
    pub fn stage_ms(self, copied: bool) -> u16 {
        let nudge_ms = if copied { 0 } else { self.nudge_ms };
        self.buffer.target_ms(0, nudge_ms)
    }
}

/// Whether the nudge moves what this member hears: a stream of `heard` holds a seat, or nothing
/// plays yet. The copy is not the stage.
pub(super) fn hears_stage(heard: &[StreamKey], seated: impl Fn(StreamKey) -> bool) -> bool {
    let mut others = heard.iter().filter(|k| **k != KEY).peekable();
    others.peek().is_none() || others.any(|k| seated(*k))
}

pub(super) fn frames(ms: u16) -> usize {
    usize::from(ms) * SAMPLE_RATE as usize / 1_000
}

/// The copy that plays now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OwnCopy {
    pub source: SourceId,
    /// Its buffer target, in frames at 48 kHz.
    pub frames: usize,
    /// The share's thread it comes from.
    run: u64,
    /// That thread keeps the player silent.
    silence: bool,
}

/// Where a share's thread reports its player and what its capture delivered. It lives as long as
/// the thread.
pub(super) struct Desk {
    run: u64,
    player: Mutex<Player>,
    /// The packets made of the capture so far. A paused player makes none.
    packets: AtomicU64,
    /// The capture sees a Discord screen share with audio.
    discord_share: AtomicBool,
}

/// The desks of my live shares.
pub(super) type Desks = Arc<Mutex<HashMap<SourceId, Weak<Desk>>>>;

impl Desk {
    /// The desk of a share that is about to start as `source`.
    pub fn open(desks: &Desks, source: SourceId) -> Arc<Desk> {
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let desk = Arc::new(Desk {
            run: RUNS.fetch_add(1, Ordering::Relaxed),
            player: Mutex::default(),
            packets: AtomicU64::new(0),
            discord_share: AtomicBool::new(false),
        });
        desks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(source, Arc::downgrade(&desk));
        desk
    }

    fn player(&self) -> Player {
        self.player
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn delivered_ms(&self) -> u64 {
        let frames = self.packets.load(Ordering::Relaxed) * FRAME_SAMPLES as u64;
        frames * 1_000 / u64::from(SAMPLE_RATE)
    }
}

fn desk(desks: &Desks, source: SourceId) -> Option<Arc<Desk>> {
    desks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&source)?
        .upgrade()
}

/// The share's side, on its own thread.
pub(super) struct LoopBack {
    desk: Arc<Desk>,
    copy: watch::Receiver<Option<OwnCopy>>,
    sink: watch::Receiver<Arc<Sink>>,
    /// The silence (`true`) or restore that the capture has yet to answer.
    waiting: Cell<Option<bool>>,
    /// The one that failed last, and when.
    failed: Cell<Option<(bool, Instant)>>,
}

impl LoopBack {
    pub fn new(
        desk: Arc<Desk>,
        copy: watch::Receiver<Option<OwnCopy>>,
        sink: watch::Receiver<Arc<Sink>>,
    ) -> Self {
        Self {
            desk,
            copy,
            sink,
            waiting: Cell::new(None),
            failed: Cell::new(None),
        }
    }

    fn asked(&self) -> Option<OwnCopy> {
        self.copy.borrow().filter(|c| c.run == self.desk.run)
    }

    /// Counts a packet I just sent, and plays it while the copy runs.
    pub fn packet(&self, seq: u32, payload: &[u8]) {
        self.desk.packets.fetch_add(1, Ordering::Relaxed);
        if self.asked().is_some() {
            self.sink.borrow().packet(KEY, seq, payload.to_vec());
        }
    }

    /// Asks the capture to silence the player or give it back, as the copy wants, and reports the
    /// player. Runs after every read and never waits, so the room gets its packets however long
    /// the audio server takes. A request that failed is made again [`RETRY`] later at the
    /// earliest. `feed` is `None` for a tone, which has no player to silence.
    pub fn serve(&self, feed: Option<&mut dyn Feed>) {
        let silence = self.asked().is_some_and(|c| c.silence);
        let wanted = if silence {
            Player::Silenced
        } else {
            Player::Audible
        };
        let Some(feed) = feed else {
            self.report(wanted);
            return;
        };
        let discord_share = feed.discord_share();
        self.desk
            .discord_share
            .store(discord_share, Ordering::Relaxed);
        let Some(player) = feed.player() else {
            // A restore does not wait for the silence before it.
            if self.waiting.get() == Some(true) && !silence {
                self.ask(feed, false);
            }
            return;
        };
        if let Some(on) = self.waiting.take()
            && on != (player == Player::Silenced)
        {
            self.failed.set(Some((on, Instant::now())));
        }
        // A refusal stands until the copy no longer asks for the silence.
        let refused = silence && matches!(player, Player::Refused(_));
        if player != wanted && !refused && !self.failed_lately(silence) {
            self.ask(feed, silence);
        }
        self.report(player);
    }

    fn ask(&self, feed: &mut dyn Feed, silence: bool) {
        feed.set_silenced(silence);
        self.waiting.set(Some(silence));
    }

    fn report(&self, player: Player) {
        *self.desk.player.lock().unwrap_or_else(|e| e.into_inner()) = player;
    }

    fn failed_lately(&self, silence: bool) -> bool {
        self.failed
            .get()
            .is_some_and(|(what, at)| what == silence && at.elapsed() < RETRY)
    }
}

/// My first share that holds a seat and that I do not hear through the room, and its desk when it
/// is an app's.
fn seated(
    state: &RoomState,
    me: MemberIdx,
    desks: &Desks,
) -> (Share, Option<(SourceId, Arc<Desk>)>) {
    let mut share = Share::OffStage;
    for key in state.stage.iter().map(|s| s.key) {
        if key.member != me || key.audible_to(me) {
            continue;
        }
        let info = state
            .members
            .get(&me)
            .and_then(|m| m.sources.get(&key.source));
        if info.is_none_or(|i| i.kind != SourceKind::Apps) {
            share = Share::NotAnApp;
        } else if let Some(desk) = desk(desks, key.source) {
            return (Share::OnStage(desk.run), Some((key.source, desk)));
        }
    }
    (share, None)
}

fn sounded(sink: &Sink) -> u64 {
    let streams = sink.streams();
    let copy = streams.iter().find(|(k, _)| *k == KEY);
    copy.map_or(0, |(_, s)| s.blocks)
}

/// How late the copy plays, moved only when the room or the user moves it.
#[derive(Default)]
struct Lateness {
    extra_ms: u16,
    natural_ms: u16,
}

impl Lateness {
    /// The copy's buffer target in ms, and how long after my send I then hear it.
    fn follow(&mut self, room: &Room, natural_ms: f64, wish: Wish) -> (u16, u16) {
        let natural = natural_ms.round().clamp(0.0, f64::from(latency::MAX_MS)) as u16;
        // The output's own delay wobbles by a few ms with each callback.
        if natural.abs_diff(self.natural_ms) >= latency::HOLD_MS {
            self.natural_ms = natural;
        }
        let table = room.delays();
        let (me, hosts) = (room.me(), room.is_host());
        self.extra_ms = latency::extra_ms(&table.borrow(), me, hosts, natural, self.extra_ms);
        let target = wish.buffer.target_ms(self.extra_ms, wish.nudge_ms);
        (target, self.natural_ms + target - wish.buffer.ms())
    }
}

/// Runs the monitor for the session's life. It ends with the session, whose sources then end and
/// give the player back.
pub(super) async fn run(
    room: Arc<Room>,
    sink: watch::Receiver<Arc<Sink>>,
    desks: Desks,
    mut wish: watch::Receiver<Wish>,
    copy: watch::Sender<Option<OwnCopy>>,
    status: watch::Sender<Status>,
) {
    let start = Instant::now();
    let state = room.state();
    let mut monitor = Monitor::default();
    let mut late = Lateness::default();
    loop {
        let asked = *wish.borrow_and_update();
        // The channel closes when the room does, and keeps its last state.
        let (share, mine) = if state.has_changed().is_ok() {
            seated(&state.borrow(), room.me(), &desks)
        } else {
            (Share::OffStage, None)
        };
        let playing = *copy.borrow();
        // One guard for all three: a second `borrow` while the first lives blocks for good once a
        // new output waits between them. And no clone of the sink, which would keep an old output
        // open.
        let (natural, rendered, sounded) = {
            let out = sink.borrow();
            (
                out.natural_ms(asked.buffer.ms()),
                out.rendered(),
                sounded(&out),
            )
        };
        let (fill_ms, heard_ms) = late.follow(&room, natural.unwrap_or(0.0), asked);
        let frames = frames(fill_ms);
        // With its thread gone the capture is too, and the player has its sound back.
        let source = playing.and_then(|c| desk(&desks, c.source).filter(|d| d.run == c.run));
        // The share on stage says it, with no copy playing too.
        let discord_share = mine
            .as_ref()
            .is_some_and(|(_, d)| d.discord_share.load(Ordering::Relaxed));
        let now = Inputs {
            wanted: asked.on,
            share,
            plays: natural.is_some(),
            rendered,
            sounded,
            delivered_ms: source.as_ref().map_or(0, |d| d.delivered_ms()),
            fill_ms: fill_ms.into(),
            player: source.map_or(Player::Audible, |d| d.player()),
            discord_share,
        };
        let mut next = playing.map(|c| OwnCopy { frames, ..c });
        let action = monitor.step(&now, start.elapsed().as_millis() as u64);
        match action {
            Some(Action::Start) => {
                next = mine.map(|(source, desk)| OwnCopy {
                    source,
                    frames,
                    run: desk.run,
                    silence: false,
                });
            }
            Some(Action::Silence) => next = next.map(|c| OwnCopy { silence: true, ..c }),
            Some(Action::Restore) => {
                next = next.map(|c| OwnCopy {
                    silence: false,
                    ..c
                })
            }
            Some(Action::Stop) => next = None,
            None => {}
        }
        if next != playing {
            copy.send_replace(next);
        }
        let at_floor = i32::from(late.extra_ms) + i32::from(asked.nudge_ms) < 0;
        let now = monitor.status(heard_ms, at_floor);
        status.send_if_modified(|s| {
            let changed = *s != now;
            *s = now;
            changed
        });
        // A step that did nothing has settled: the switch is off and the copy has stopped.
        if !asked.on && action.is_none() && next.is_none() {
            if wish.changed().await.is_err() {
                return;
            }
        } else {
            tokio::time::sleep(TICK).await;
        }
    }
}

#[cfg(test)]
#[path = "monitor_tests.rs"]
mod tests;
