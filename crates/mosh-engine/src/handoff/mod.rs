//! Stage hand-off: pauses or mutes the app a member shares while another stream holds the stage,
//! and brings it back when the share is heard again.
//!
//! [`Handoff`] runs one task per tracked share. Each task feeds the room state and the user's
//! setting into a `mosh_core::handoff::Handoff` and does what it decides through a [`Control`],
//! on a blocking thread. A resume, unmute or check that hangs times out and is tried again. A
//! pause, mute or play runs to its end, so its outcome is always known.
//! It lives beside the `Session`, not in it: the caller tracks a share after `publish` and lets go
//! of it on stop, leave and exit. A share the room stops listing and this member no longer
//! publishes, such as one whose capture stopped, ends on its own. A mute it cannot undo goes to
//! the [`Journal`] for [`repair`].
//!
//! Where the system tells a player's move to its next song, each task also keeps a watch for it
//! and pauses the player between the two songs when the turn passes on.
//! See `docs/design/stage-handoff.md`.
//!
//! The same task runs the room's presses on the share's player ([`Handoff::press`], fed by
//! [`serve`]), so a press never runs beside a pause or resume. Beside it, a second task reads what
//! the player can do every few seconds and tells the room through the announce callback, so the
//! stage bar offers only keys the player takes.

mod journal;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mosh_audio::control::{
    self, Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PressResult,
    ResumeResult, SongStart, SongWatch, Target, Unmuted,
};
use mosh_audio::log;
use mosh_core::handoff::{self as core, Action, Outcome, Stage, Step};
use mosh_core::ids::{PeerId, SourceId, StreamKey};
use mosh_core::remote::MediaResult;
use mosh_core::room::{RoomState, Seat};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::room::{Press, Presses, Room};

pub use journal::{JOURNAL_FILE, Journal, repair};
pub use mosh_core::handoff::{Held, Policy, Support};

/// A resume, unmute or check that takes longer counts as failed: each is safe to run again, even
/// while the late one finishes. A pause, mute or play is never cut short, see [`to_the_end`].
const OP_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `untrack` and `close` wait for the restore.
const RESTORE_WAIT: Duration = Duration::from_secs(2);
/// A share that ended gives up undoing its mute after this long and leaves it to repair.
const END_DEADLINE: Duration = Duration::from_secs(10);
/// How often a share reads what its player can do. A player that opens shows its keys within this.
const CAN_EVERY: Duration = Duration::from_secs(3);
/// A press that has not run by then, behind a slow pause, is answered `NoAnswer`. Under the host's
/// own 8 s, so the answer still reaches the member.
const PRESS_WAIT: Duration = Duration::from_secs(7);
/// A press that waited this long, behind earlier presses or behind a slow action in its share's
/// task, is dropped, answered `NoAnswer`: run later, it could come after the host told the member
/// it got no answer.
const PRESS_STALE: Duration = Duration::from_secs(2);

/// Tells the room what a share's player can do: `Room::update_remote`, or a recorder in tests.
/// An error means the room did not hear it, and the share says it again at its next read.
pub type AnnounceCan = Arc<dyn Fn(SourceId, Can) -> Result<bool, &'static str> + Send + Sync>;

/// This member, as each share's task finds it in the room: [`Me::of`] its room, or a fake in
/// tests. Its index changes when it joins a host as a new member, after a fail-over, and that host
/// lists its shares only once the member says them again.
#[derive(Clone)]
pub struct Me {
    /// Finds the member in each room snapshot, whatever its index.
    pub peer: PeerId,
    /// Whether the member still publishes a source. A share it still publishes lives on while the
    /// room does not list it yet.
    pub publishes: Arc<dyn Fn(SourceId) -> bool + Send + Sync>,
    /// Whether the room shows a song for the share's stream.
    pub shows: Arc<dyn Fn(StreamKey) -> bool + Send + Sync>,
}

impl Me {
    /// This member of `room`, which it holds weakly.
    pub fn of(room: &Arc<Room>) -> Me {
        let (publishing, showing) = (Arc::downgrade(room), Arc::downgrade(room));
        Me {
            peer: room.peer(),
            publishes: Arc::new(move |source| {
                publishing
                    .upgrade()
                    .is_some_and(|r| r.remote(source).is_some())
            }),
            shows: Arc::new(move |key| {
                showing
                    .upgrade()
                    .is_some_and(|r| r.playing().borrow().contains_key(&key))
            }),
        }
    }
}

/// A press for a share's task: the key, when the press reached this member, and where the answer
/// goes.
type PressJob = (MediaAction, Instant, oneshot::Sender<MediaResult>);

/// What the hand-off does to other apps. A trait so tests use a fake.
pub trait Control: Send + Sync + 'static {
    fn support(&self, target: &Target) -> Support;
    fn pause(&self, target: &Target) -> Result<PauseResult, ControlError>;
    /// Plays the share's paused players: it was picked for the stage.
    fn play(&self, target: &Target) -> Result<PlayResult, ControlError>;
    fn resume(&self, paused: &Paused) -> Result<ResumeResult, ControlError>;
    fn check_paused(&self, paused: &mut Paused) -> Result<bool, ControlError>;
    /// Calls `record` with what it will mute before it changes anything, and mutes nothing when
    /// `record` returns false.
    fn mute(
        &self,
        target: &Target,
        record: &mut dyn FnMut(&Muted) -> bool,
    ) -> Result<Muted, ControlError>;
    fn check_muted(&self, muted: &mut Muted) -> Result<bool, ControlError>;
    fn unmute(&self, muted: &Muted) -> Result<Unmuted, ControlError>;
    /// What the share's player can do now.
    fn can(&self, target: &Target) -> Result<Can, ControlError>;
    /// Presses a media key on the share's player, and on no other.
    fn press(&self, target: &Target, action: MediaAction) -> Result<PressResult, ControlError>;
    /// Calls `on_start` each time the share's player moves to its next song, until the watch
    /// drops. `None` where the system tells no such event: the pause then comes after the stage
    /// left. A control that does not say defaults to none.
    fn watch_songs(
        &self,
        _target: &Target,
        _on_start: Box<dyn Fn(SongStart) + Send>,
    ) -> Option<SongWatch> {
        None
    }
    /// The pause at a song's boundary: pauses the share's players, and puts the song `start` names
    /// back at its start where the player can seek.
    fn pause_at_start(
        &self,
        _target: &Target,
        _start: &SongStart,
    ) -> Result<PauseResult, ControlError> {
        Err(ControlError::Unsupported)
    }
}

/// This system, through `mosh_audio::control`.
pub struct System;

impl Control for System {
    fn support(&self, target: &Target) -> Support {
        control::support(target)
    }
    fn pause(&self, target: &Target) -> Result<PauseResult, ControlError> {
        control::pause(target)
    }
    fn play(&self, target: &Target) -> Result<PlayResult, ControlError> {
        control::play(target)
    }
    fn resume(&self, paused: &Paused) -> Result<ResumeResult, ControlError> {
        control::resume(paused)
    }
    fn check_paused(&self, paused: &mut Paused) -> Result<bool, ControlError> {
        control::check_paused(paused)
    }
    fn mute(
        &self,
        target: &Target,
        record: &mut dyn FnMut(&Muted) -> bool,
    ) -> Result<Muted, ControlError> {
        control::mute(target, record)
    }
    fn check_muted(&self, muted: &mut Muted) -> Result<bool, ControlError> {
        control::check_muted(muted)
    }
    fn unmute(&self, muted: &Muted) -> Result<Unmuted, ControlError> {
        control::unmute(muted)
    }
    fn can(&self, target: &Target) -> Result<Can, ControlError> {
        control::can(target)
    }
    fn press(&self, target: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
        control::press(target, action)
    }
    fn watch_songs(
        &self,
        target: &Target,
        on_start: Box<dyn Fn(SongStart) + Send>,
    ) -> Option<SongWatch> {
        control::watch_songs(target, on_start).ok()
    }
    fn pause_at_start(
        &self,
        target: &Target,
        start: &SongStart,
    ) -> Result<PauseResult, ControlError> {
        control::pause_at_start(target, start)
    }
}

/// Runs `f` on a blocking thread. `None` when it took longer than [`OP_TIMEOUT`] or panicked.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    match tokio::time::timeout(OP_TIMEOUT, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(v)) => Some(v),
        _ => None,
    }
}

/// Runs a pause, mute or play on a blocking thread and waits for it however long it takes. Given
/// up on, one that finished late would leave a player paused with no record, streams muted outside
/// the journal, or a player started after the stage moved on. Each D-Bus call and PipeWire
/// roundtrip has its own timeout, and connecting to the session bus gives up after 2 s. Only
/// connecting to PipeWire has no limit, and it runs before anything changes. `None` when it
/// panicked.
async fn to_the_end<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// What a share holds changed, or the person must hear of trouble.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffEvent {
    pub source: SourceId,
    pub held: Held,
    /// What to tell the person: the system did not answer, and the shared app may be silent.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct Ctl {
    policy: Policy,
    ended: bool,
}

struct Share {
    ctl: watch::Sender<Ctl>,
    /// Presses for the task. Room for one: a press while one waits is too fast.
    press: mpsc::Sender<PressJob>,
    task: JoinHandle<()>,
    target: Target,
    /// Tells this share's task from the one a later `track` of the same source started.
    generation: u64,
    held: Held,
}

#[derive(Default)]
struct Shares {
    running: HashMap<SourceId, Share>,
    next_generation: u64,
}

impl Shares {
    /// The share `generation` of `source`, unless it was untracked or replaced.
    fn get(&mut self, source: SourceId, generation: u64) -> Option<&mut Share> {
        self.running
            .get_mut(&source)
            .filter(|s| s.generation == generation)
    }
}

pub struct Handoff {
    me: Me,
    state: watch::Receiver<RoomState>,
    control: Arc<dyn Control>,
    journal: Journal,
    events: mpsc::UnboundedSender<HandoffEvent>,
    shares: Arc<Mutex<Shares>>,
    clock: Instant,
    announce: Option<AnnounceCan>,
}

impl Handoff {
    /// Must run inside a tokio runtime. `state` is the room's, `me` this member. Events say when
    /// what a share holds changes.
    pub fn start(
        me: Me,
        state: watch::Receiver<RoomState>,
        control: Arc<dyn Control>,
        journal: Journal,
    ) -> (Handoff, mpsc::UnboundedReceiver<HandoffEvent>) {
        let (events, rx) = mpsc::unbounded_channel();
        let handoff = Handoff {
            me,
            state,
            control,
            journal,
            events,
            shares: Arc::default(),
            clock: Instant::now(),
            announce: None,
        };
        (handoff, rx)
    }

    /// Reads what each share's player can do and tells the room through `announce`, for the
    /// shares tracked from now on. Without it, the room hears nothing and offers no keys.
    pub fn with_announce(mut self, announce: AnnounceCan) -> Handoff {
        self.announce = Some(announce);
        self
    }

    /// Runs a member's press of `action` on the share `source`'s player, in the share's task, and
    /// says how it went. The task refuses it while the share is off stage (see
    /// `mosh_core::handoff`).
    pub async fn press(&self, source: SourceId, action: MediaAction) -> MediaResult {
        self.press_since(source, action, Instant::now()).await
    }

    /// [`Handoff::press`] for a press that reached this member at `received`: the task drops it,
    /// `NoAnswer`, when its turn comes more than [`PRESS_STALE`] later.
    async fn press_since(
        &self,
        source: SourceId,
        action: MediaAction,
        received: Instant,
    ) -> MediaResult {
        let tx = self.lock().running.get(&source).map(|s| s.press.clone());
        let Some(tx) = tx else {
            return MediaResult::NoPlayer;
        };
        let (reply, answer) = oneshot::channel();
        if tx.try_send((action, received, reply)).is_err() {
            return MediaResult::TooFast;
        }
        match tokio::time::timeout(PRESS_WAIT, answer).await {
            Ok(Ok(result)) => result,
            _ => MediaResult::NoAnswer,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shares> {
        self.shares.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn support(&self, target: &Target) -> Support {
        self.control.support(target)
    }

    /// Starts the hand-off for a share the room lists: track it after `publish`. Tracking a
    /// source again replaces the old task, which restores what it held first.
    pub fn track(&self, source: SourceId, target: Target, policy: Policy) {
        let (ctl, ctl_rx) = watch::channel(Ctl {
            policy,
            ended: false,
        });
        let (press, press_rx) = mpsc::channel(1);
        if let Some(announce) = &self.announce {
            tokio::spawn(watch_can(
                source,
                target.clone(),
                self.control.clone(),
                announce.clone(),
                ctl_rx.clone(),
            ));
        }
        let mut shares = self.lock();
        let generation = shares.next_generation;
        shares.next_generation += 1;
        let task = tokio::spawn(run(Run {
            source,
            me: self.me.clone(),
            support: self.control.support(&target),
            target: target.clone(),
            ctl: ctl_rx,
            press: press_rx,
            state: self.state.clone(),
            control: self.control.clone(),
            journal: self.journal.clone(),
            events: self.events.clone(),
            shares: self.shares.clone(),
            clock: self.clock,
            generation,
        }));
        let share = Share {
            ctl,
            press,
            task,
            target,
            generation,
            held: Held::Nothing,
        };
        if let Some(old) = shares.running.insert(source, share) {
            old.ctl.send_modify(|c| c.ended = true);
        }
    }

    /// Changes a share's setting. False when the source is not tracked.
    pub fn set_policy(&self, source: SourceId, policy: Policy) -> bool {
        let shares = self.lock();
        let Some(share) = shares.running.get(&source) else {
            return false;
        };
        share.ctl.send_modify(|c| c.policy = policy);
        true
    }

    /// Each tracked share's target, setting and what it holds.
    pub fn status(&self) -> Vec<(SourceId, Target, Policy, Held)> {
        self.lock()
            .running
            .iter()
            .map(|(&s, share)| {
                (
                    s,
                    share.target.clone(),
                    share.ctl.borrow().policy,
                    share.held,
                )
            })
            .collect()
    }

    /// Ends a share's hand-off, restoring what it holds, and waits up to 2 s for that. A restore
    /// that takes longer goes on in the background.
    pub async fn untrack(&self, source: SourceId) {
        let share = self.lock().running.remove(&source);
        if let Some(share) = share {
            finish(vec![share]).await;
        }
    }

    /// Ends every share's hand-off, as on leaving the room or closing the app.
    pub async fn close(&self) {
        let shares: Vec<Share> = self.lock().running.drain().map(|(_, s)| s).collect();
        finish(shares).await;
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        // Dropping the setting senders ends the tasks, which restore on their own.
        self.lock().running.clear();
    }
}

/// Answers the room's presses on this member's shares, one at a time, until the room is gone. The
/// host checked each one already, and this member checks again, trusting the host no further:
/// a press runs only on a live share this member publishes, sent by the host, by this member,
/// or by a guest while this member lets the room control that share. Its share's task then runs
/// it only while the share holds the stage, and only on that share's player.
pub async fn serve(mut presses: Presses, handoff: Arc<Handoff>) {
    while let Some(p) = presses.recv().await {
        // The room is let go before the press runs, so a leave never waits on a player.
        let allowed = match presses.room() {
            Some(room) => may_run(&room, &p),
            None => return,
        };
        let result = match allowed {
            Ok(()) => handoff.press_since(p.source, p.action, p.received).await,
            Err(refused) => refused,
        };
        presses.answer(p.id, result);
    }
}

/// Whether this member runs press `p`: see [`serve`].
fn may_run(room: &Room, p: &Press) -> Result<(), MediaResult> {
    if p.received.elapsed() > PRESS_STALE {
        return Err(MediaResult::NoAnswer);
    }
    if p.source == SourceId::QUEUE {
        return Err(MediaResult::NotOnStage);
    }
    let remote = room.remote(p.source).ok_or(MediaResult::NotOnStage)?;
    let host = room.state().borrow().host;
    if p.from != room.me() && p.from != host && !remote.guests {
        return Err(MediaResult::NotAllowed);
    }
    Ok(())
}

/// The index of the member with key `peer` in `state`.
/// The stream of my share `source` in `state`. A member that joins a host as a new member has
/// another index, so the key follows the member's peer id. `None` while the room does not list me.
fn key_in(state: &RoomState, peer: PeerId, source: SourceId) -> Option<StreamKey> {
    state
        .members
        .iter()
        .find(|(_, m)| m.peer == peer)
        .map(|(&member, _)| StreamKey { member, source })
}

/// The stage for my share's stream `key`. A room that does not list me holds no stream of mine, so
/// the share is off stage, and whatever holds the stage is another member's.
fn stage_of(stage: &[Seat], key: Option<StreamKey>) -> Stage {
    match key {
        Some(k) => Stage::of(stage, k),
        None if !stage.is_empty() => Stage::Other,
        None => Stage::Empty,
    }
}

async fn finish(shares: Vec<Share>) {
    let tasks: Vec<JoinHandle<()>> = shares
        .into_iter()
        .map(|s| {
            s.ctl.send_modify(|c| c.ended = true);
            s.task
        })
        .collect();
    let _ = tokio::time::timeout(RESTORE_WAIT, join_all(tasks)).await;
}

async fn join_all(tasks: Vec<JoinHandle<()>>) {
    for t in tasks {
        let _ = t.await;
    }
}

struct Run {
    /// The share's source. Its member's index is read from each state: see `key_in`.
    source: SourceId,
    me: Me,
    support: Support,
    target: Target,
    ctl: watch::Receiver<Ctl>,
    press: mpsc::Receiver<PressJob>,
    state: watch::Receiver<RoomState>,
    control: Arc<dyn Control>,
    journal: Journal,
    events: mpsc::UnboundedSender<HandoffEvent>,
    shares: Arc<Mutex<Shares>>,
    clock: Instant,
    generation: u64,
}

impl Run {
    fn shares(&self) -> std::sync::MutexGuard<'_, Shares> {
        self.shares.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a share's task holds, beside the state machine.
#[derive(Default)]
struct Holding {
    paused: Option<Paused>,
    /// The mute and its journal entry.
    muted: Option<(Muted, u64)>,
    start: Option<SongStart>,
    /// What macOS's audio system did to a mute or unmute of this share, and what the person was told
    /// of it last: a failed unmute is tried again every 2 s, and the person hears of it once.
    trouble: Option<String>,
    told: Option<String>,
}

/// Ending a watch closes its bus connection, which can block, so it ends on a blocking thread.
#[derive(Default)]
struct Watch(Option<SongWatch>);

impl Drop for Watch {
    fn drop(&mut self) {
        let Some(watch) = self.0.take() else { return };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_blocking(move || drop(watch));
            }
            Err(_) => drop(watch),
        }
    }
}

fn watch_songs(
    r: &Run,
) -> (
    mpsc::UnboundedReceiver<SongStart>,
    oneshot::Receiver<SongWatch>,
) {
    let (starts, starts_rx) = mpsc::unbounded_channel();
    let (watch, watch_rx) = oneshot::channel();
    let (c, target) = (r.control.clone(), r.target.clone());
    tokio::task::spawn_blocking(move || {
        let on_start = Box::new(move |start| {
            let _ = starts.send(start);
        });
        if let Some(started) = c.watch_songs(&target, on_start) {
            let _ = watch.send(started);
        }
    });
    (starts_rx, watch_rx)
}

async fn run(mut r: Run) {
    let now = |clock: Instant| clock.elapsed().as_millis() as u64;
    let first = *r.ctl.borrow();
    let mut h = core::Handoff::new(first.policy, r.support, now(r.clock));
    let mut holding = Holding::default();
    let mut held = Held::Nothing;
    let (mut room_open, mut ctl_open, mut listed) = (true, true, true);
    let mut ended_at: Option<Instant> = None;
    let mut pressed: Option<PressJob> = None;
    let (mut starts, mut watch_rx) = watch_songs(&r);
    let (mut watch_pending, mut _watch) = (true, Watch::default());
    let mut started: Option<SongStart> = None;
    loop {
        let t = now(r.clock);
        let ctl = *r.ctl.borrow_and_update();
        h.set_policy(ctl.policy);
        if room_open {
            let state = r.state.borrow_and_update();
            let key = key_in(&state, r.me.peer, r.source);
            h.turns(state.turns.is_some());
            h.stage(stage_of(&state.stage, key), t);
            listed = key.is_some_and(|k| state.is_published(k));
        }
        let gone = !listed && !(r.me.publishes)(r.source);
        if ctl.ended || !room_open || !ctl_open || gone {
            h.end();
            let at = *ended_at.get_or_insert_with(Instant::now);
            if at.elapsed() >= END_DEADLINE {
                if let Some((_, id)) = holding.muted.take() {
                    r.journal.orphan(id);
                }
                break;
            }
        }
        if let Some(start) = started.take() {
            let passes = {
                let state = r.state.borrow();
                key_in(&state, r.me.peer, r.source)
                    .is_some_and(|k| (r.me.shows)(k) && core::passes_on(&state, k))
            };
            h.song_changed(passes, now(r.clock));
            holding.start = Some(start);
        }
        // A press goes first: the machine knows the stage as of now, and runs it only on stage.
        if let Some((action, received, reply)) = pressed.take() {
            // Whoever waited for it gave up, or it waited too long behind a slow action: it must
            // not run after its answer.
            if reply.is_closed() {
                continue;
            }
            if received.elapsed() > PRESS_STALE {
                let _ = reply.send(MediaResult::NoAnswer);
                continue;
            }
            let result = match h.press(action) {
                Ok(run) => {
                    let (outcome, result) = act_press(run, &r, &mut holding).await;
                    h.outcome(outcome, now(r.clock));
                    settle(&h, &mut held, &mut holding, &r);
                    result
                }
                Err(refused) => refused,
            };
            let _ = reply.send(result);
            continue;
        }
        let sleep_until = match h.next(t) {
            Step::Act(action) => {
                let outcome = act(action, &r, &mut holding).await;
                // A held share is checked every few seconds, and `failed` notes why one failed. An
                // action tried again every 2 s with the same outcome is noted once.
                if action != Action::Check || outcome == Outcome::Nothing {
                    log::changed("handoff", &format!("{:?}", r.source), || {
                        format!("{}: {action:?}: {outcome:?}", r.target.for_log())
                    });
                }
                h.outcome(outcome, now(r.clock));
                settle(&h, &mut held, &mut holding, &r);
                continue;
            }
            Step::Wait(at) => Some(at),
            Step::Idle => None,
            Step::Finished => break,
        };
        // Once ended, wake at least every second to keep to the deadline.
        let wake = match (sleep_until, ended_at) {
            (Some(at), None) => Some(r.clock + Duration::from_millis(at)),
            (at, Some(_)) => {
                let soon = Instant::now() + Duration::from_secs(1);
                Some(at.map_or(soon, |at| (r.clock + Duration::from_millis(at)).min(soon)))
            }
            (None, None) => None,
        };
        tokio::select! {
            _ = sleep_to(wake) => {}
            res = r.state.changed(), if room_open => room_open = res.is_ok(),
            res = r.ctl.changed(), if ctl_open => ctl_open = res.is_ok(),
            Some(job) = r.press.recv() => pressed = Some(job),
            Some(start) = starts.recv() => started = Some(start),
            res = &mut watch_rx, if watch_pending => {
                watch_pending = false;
                _watch = Watch(res.ok());
            }
        }
    }
    let mut shares = r.shares();
    if shares.get(r.source, r.generation).is_some() {
        shares.running.remove(&r.source);
    }
}

/// After an action: lets go of what the machine no longer holds, and tells the UI when what the
/// share holds changed, or once of each trouble.
fn settle(h: &core::Handoff, held: &mut Held, holding: &mut Holding, r: &Run) {
    if h.held() == Held::Nothing {
        // Given up on, or restored: nothing is left to undo.
        holding.paused = None;
        if let Some((_, id)) = holding.muted.take() {
            r.journal.orphan(id);
        }
    }
    let trouble = holding
        .trouble
        .take()
        .filter(|t| holding.told.as_ref() != Some(t));
    if h.held() != *held || trouble.is_some() {
        *held = h.held();
        if trouble.is_some() {
            holding.told.clone_from(&trouble);
        }
        // Untracked or replaced, the task no longer speaks for the source: the UI let go of it,
        // or a later share holds it now.
        if let Some(s) = r.shares().get(r.source, r.generation) {
            s.held = *held;
            let _ = r.events.send(HandoffEvent {
                source: r.source,
                held: *held,
                trouble,
            });
        }
    }
}

/// Runs what the machine made of a press: the key itself, or the resume it stood for.
async fn act_press(run: Action, r: &Run, holding: &mut Holding) -> (Outcome, MediaResult) {
    if let Action::Press(action) = run {
        return press_key(action, r).await;
    }
    let outcome = act(run, r, holding).await;
    let result = match outcome {
        Outcome::Done | Outcome::Nothing => MediaResult::Done,
        Outcome::Failed => MediaResult::NoAnswer,
    };
    (outcome, result)
}

/// Presses the key on the share's player, on a blocking thread, and waits for it however long it
/// takes, as a pause does: given up on, a press that landed late could run beside the next press
/// or after the hand-off paused the player. The caller stops waiting after [`PRESS_WAIT`].
async fn press_key(action: MediaAction, r: &Run) -> (Outcome, MediaResult) {
    let (c, target) = (r.control.clone(), r.target.clone());
    match to_the_end(move || c.press(&target, action)).await {
        Some(Ok(PressResult::Done)) => (Outcome::Done, MediaResult::Done),
        Some(Ok(PressResult::NoPlayer)) => (Outcome::Nothing, MediaResult::NoPlayer),
        Some(Ok(PressResult::Refused)) => (Outcome::Failed, MediaResult::Refused),
        Some(Err(ControlError::Unsupported)) => (Outcome::Failed, MediaResult::Unsupported),
        // Panicked, or the session bus is gone.
        _ => (Outcome::Failed, MediaResult::NoAnswer),
    }
}

/// Reads what the share's player can do, now and every [`CAN_EVERY`], and tells the room when
/// that changes, until the share ends. A system that cannot press keys is told nothing.
async fn watch_can(
    source: SourceId,
    target: Target,
    control: Arc<dyn Control>,
    announce: AnnounceCan,
    mut ctl: watch::Receiver<Ctl>,
) {
    let mut told: Option<Can> = None;
    loop {
        if ctl.borrow().ended {
            return;
        }
        let (c, t) = (control.clone(), target.clone());
        match blocking(move || c.can(&t)).await {
            // A share that ended meanwhile says nothing: its source may be a new share's now.
            Some(Ok(can)) if told != Some(can) && !ctl.borrow().ended => {
                if announce(source, can).is_ok() {
                    told = Some(can);
                }
            }
            Some(Err(ControlError::Unsupported)) => return,
            // Unchanged, or the read failed: what the room shows stays.
            _ => {}
        }
        tokio::select! {
            _ = tokio::time::sleep(CAN_EVERY) => {}
            changed = ctl.changed() => if changed.is_err() { return },
        }
    }
}

async fn sleep_to(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

/// Notes why `action` failed, which its outcome does not say, and keeps what the person must hear.
fn failed<T: std::fmt::Debug>(
    action: Action,
    result: Option<Result<T, ControlError>>,
    holding: &mut Holding,
) -> Outcome {
    if let Some(Err(e @ (ControlError::NotAnswering | ControlError::MutesOff))) = &result {
        holding.trouble = Some(e.to_string());
    }
    let why = || match &result {
        Some(Ok(answer)) => format!("{action:?} failed: {answer:?}"),
        Some(Err(e)) => format!("{action:?} failed: {e}"),
        None => format!("{action:?} failed: it took too long or panicked"),
    };
    // A check repeats every few seconds, and a failed unmute is tried again without end.
    log::changed("handoff", "failed", why);
    Outcome::Failed
}

/// Runs one action of the state machine and reports how it went.
async fn act(action: Action, r: &Run, holding: &mut Holding) -> Outcome {
    let c = r.control.clone();
    match action {
        Action::Pause => {
            let target = r.target.clone();
            let result = to_the_end(move || c.pause(&target)).await;
            paused(action, result, holding)
        }
        Action::PauseAtStart => {
            let Some(start) = holding.start.clone() else {
                return Outcome::Nothing;
            };
            let target = r.target.clone();
            let result = to_the_end(move || c.pause_at_start(&target, &start)).await;
            paused(action, result, holding)
        }
        Action::Play => {
            let target = r.target.clone();
            match to_the_end(move || c.play(&target)).await {
                Some(Ok(PlayResult::Played)) => Outcome::Done,
                Some(Ok(PlayResult::Nothing)) => Outcome::Nothing,
                other => failed(action, other, holding),
            }
        }
        Action::Resume => {
            let Some(paused) = holding.paused.take() else {
                return Outcome::Nothing;
            };
            let p = paused.clone();
            match blocking(move || c.resume(&p)).await {
                Some(Ok(ResumeResult::Resumed)) => Outcome::Done,
                Some(Ok(ResumeResult::Nothing)) => Outcome::Nothing,
                // Only the players still paused are tried again.
                Some(Ok(ResumeResult::Failed(rest))) => {
                    holding.paused = Some(rest.clone());
                    failed(action, Some(Ok(ResumeResult::Failed(rest))), holding)
                }
                other => {
                    holding.paused = Some(paused);
                    failed(action, other, holding)
                }
            }
        }
        Action::Mute => {
            if !matches!(r.target, Target::Apps(_)) {
                return Outcome::Failed;
            }
            // The plan, with the streams the user muted already, is recorded before anything
            // changes, so a crash during the mute leaves a record, and a mute that cannot be
            // recorded does not happen. A panic still leaves the id here.
            let slot: Arc<Mutex<Option<u64>>> = Arc::default();
            let (journal, target, recorded) = (r.journal.clone(), r.target.clone(), slot.clone());
            let result = to_the_end(move || {
                c.mute(&target, &mut |plan| {
                    let id = journal.begin(plan);
                    *recorded.lock().unwrap_or_else(|e| e.into_inner()) = id;
                    id.is_some()
                })
            })
            .await;
            let id = *slot.lock().unwrap_or_else(|e| e.into_inner());
            match (result, id) {
                (Some(Ok(m)), Some(id)) => {
                    r.journal.update(id, &m);
                    holding.muted = Some((m, id));
                    Outcome::Done
                }
                (Some(Ok(m)), None) => {
                    // A control that broke its word and muted with no record: undo it now.
                    let c = r.control.clone();
                    let _ = blocking(move || c.unmute(&m)).await;
                    Outcome::Failed
                }
                (other, id) => {
                    // Part of it may have happened: repair undoes it.
                    if let Some(id) = id {
                        r.journal.orphan(id);
                    }
                    failed(action, other, holding)
                }
            }
        }
        Action::Unmute => {
            let Some((muted, id)) = holding.muted.take() else {
                return Outcome::Nothing;
            };
            let m = muted.clone();
            match blocking(move || c.unmute(&m)).await {
                Some(Ok(Unmuted::Whole(seen))) => {
                    if seen > 0 {
                        r.journal.forget(id);
                    } else {
                        // No stream to unmute: the app's next one may come up muted.
                        r.journal.orphan(id);
                    }
                    Outcome::Done
                }
                // The streams that were read play again, so the share holds nothing it can undo
                // now. What a part that could not be read may hold is repair's: retrying it here
                // would keep the share muted in the room's eyes while the app plays.
                Some(Ok(Unmuted::Part(left))) => {
                    r.journal.update(id, &left);
                    r.journal.orphan(id);
                    Outcome::Done
                }
                other => {
                    holding.muted = Some((muted, id));
                    failed(action, other, holding)
                }
            }
        }
        Action::Check => check(c, r, holding).await,
        Action::Press(key) => press_key(key, r).await.0,
    }
}

fn paused(
    action: Action,
    result: Option<Result<PauseResult, ControlError>>,
    holding: &mut Holding,
) -> Outcome {
    match result {
        Some(Ok(PauseResult::Paused(p))) => {
            holding.paused = Some(p);
            Outcome::Done
        }
        Some(Ok(PauseResult::NotPlaying)) => Outcome::Nothing,
        other => failed(action, other, holding),
    }
}

async fn check(c: Arc<dyn Control>, r: &Run, holding: &mut Holding) -> Outcome {
    if let Some(paused) = holding.paused.take() {
        let mut p = paused.clone();
        let result = blocking(move || {
            let r = c.check_paused(&mut p);
            (p, r)
        })
        .await;
        return match result {
            Some((p, Ok(true))) => {
                holding.paused = Some(p);
                Outcome::Done
            }
            // Resumed by hand, stopped or quit: nothing is left to resume.
            Some((_, Ok(false))) => Outcome::Nothing,
            other => {
                holding.paused = Some(paused);
                failed(Action::Check, other.map(|(_, r)| r), holding)
            }
        };
    }
    if let Some((muted, id)) = holding.muted.take() {
        let mut m = muted.clone();
        let result = blocking(move || {
            let r = c.check_muted(&mut m);
            (m, r)
        })
        .await;
        return match result {
            Some((m, Ok(still))) => {
                r.journal.update(id, &m);
                holding.muted = Some((m, id));
                if still {
                    Outcome::Done
                } else {
                    Outcome::Nothing
                }
            }
            other => {
                holding.muted = Some((muted, id));
                failed(Action::Check, other.map(|(_, r)| r), holding)
            }
        };
    }
    Outcome::Nothing
}

#[cfg(test)]
mod tests;
