//! Stage hand-off: pauses or mutes the app a member shares while another stream holds the stage,
//! and brings it back when the share is heard again.
//!
//! [`Handoff`] runs one task per tracked share. Each task feeds the room state and the user's
//! setting into a `mosh_core::handoff::Handoff` and does what it decides through a [`Control`],
//! on a blocking thread. A resume, unmute or check that hangs times out and is tried again. A
//! pause, mute or play runs to its end, so its outcome is always known.
//! It lives beside the `Session`, not in it: the caller tracks a share after `publish` and lets go
//! of it on stop, leave and exit. A share the room stops listing, such as one whose capture
//! stopped, ends on its own. A mute it cannot undo goes to the [`Journal`] for [`repair`].
//! See `docs/design/stage-handoff.md`.

mod journal;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mosh_audio::control::{
    self, ControlError, Muted, PauseResult, Paused, PlayResult, ResumeResult, Target,
};
use mosh_core::handoff::{self as core, Action, Outcome, Stage, Step};
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::room::RoomState;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

pub use journal::{JOURNAL_FILE, Journal, repair};
pub use mosh_core::handoff::{Held, Policy, Support};

/// A resume, unmute or check that takes longer counts as failed: each is safe to run again, even
/// while the late one finishes. A pause, mute or play is never cut short, see [`to_the_end`].
const OP_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `untrack` and `close` wait for the restore.
const RESTORE_WAIT: Duration = Duration::from_secs(2);
/// A share that ended gives up undoing its mute after this long and leaves it to repair.
const END_DEADLINE: Duration = Duration::from_secs(10);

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
    fn unmute(&self, muted: &Muted) -> Result<usize, ControlError>;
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
    fn unmute(&self, muted: &Muted) -> Result<usize, ControlError> {
        control::unmute(muted)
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

/// What a share holds changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffEvent {
    pub source: SourceId,
    pub held: Held,
}

#[derive(Debug, Clone, Copy)]
struct Ctl {
    policy: Policy,
    ended: bool,
}

struct Share {
    ctl: watch::Sender<Ctl>,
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
    me: MemberIdx,
    state: watch::Receiver<RoomState>,
    control: Arc<dyn Control>,
    journal: Journal,
    events: mpsc::UnboundedSender<HandoffEvent>,
    shares: Arc<Mutex<Shares>>,
    clock: Instant,
}

impl Handoff {
    /// Must run inside a tokio runtime. `state` is the room's, `me` this member. Events say when
    /// what a share holds changes.
    pub fn start(
        me: MemberIdx,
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
        };
        (handoff, rx)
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
        let mut shares = self.lock();
        let generation = shares.next_generation;
        shares.next_generation += 1;
        let task = tokio::spawn(run(Run {
            key: StreamKey {
                member: self.me,
                source,
            },
            support: self.control.support(&target),
            target: target.clone(),
            ctl: ctl_rx,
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
    key: StreamKey,
    support: Support,
    target: Target,
    ctl: watch::Receiver<Ctl>,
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
}

async fn run(mut r: Run) {
    let now = |clock: Instant| clock.elapsed().as_millis() as u64;
    let first = *r.ctl.borrow();
    let mut h = core::Handoff::new(first.policy, r.support, now(r.clock));
    let mut holding = Holding::default();
    let mut held = Held::Nothing;
    let (mut room_open, mut ctl_open, mut listed) = (true, true, true);
    let mut ended_at: Option<Instant> = None;
    loop {
        let t = now(r.clock);
        let ctl = *r.ctl.borrow_and_update();
        h.set_policy(ctl.policy);
        if room_open {
            let state = r.state.borrow_and_update();
            h.stage(Stage::of(state.stage, r.key), t);
            listed = state
                .members
                .get(&r.key.member)
                .is_some_and(|m| m.sources.contains_key(&r.key.source));
        }
        if ctl.ended || !room_open || !ctl_open || !listed {
            h.end();
            let at = *ended_at.get_or_insert_with(Instant::now);
            if at.elapsed() >= END_DEADLINE {
                if let Some((_, id)) = holding.muted.take() {
                    r.journal.orphan(id);
                }
                break;
            }
        }
        let sleep_until = match h.next(t) {
            Step::Act(action) => {
                let outcome = act(action, &r, &mut holding).await;
                h.outcome(outcome, now(r.clock));
                if h.held() == Held::Nothing {
                    // Given up on, or restored: nothing is left to undo.
                    holding.paused = None;
                    if let Some((_, id)) = holding.muted.take() {
                        r.journal.orphan(id);
                    }
                }
                if h.held() != held {
                    held = h.held();
                    // Untracked or replaced, the task no longer speaks for the source: the UI let
                    // go of it, or a later share holds it now.
                    if let Some(s) = r.shares().get(r.key.source, r.generation) {
                        s.held = held;
                        let _ = r.events.send(HandoffEvent {
                            source: r.key.source,
                            held,
                        });
                    }
                }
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
        }
    }
    let mut shares = r.shares();
    if shares.get(r.key.source, r.generation).is_some() {
        shares.running.remove(&r.key.source);
    }
}

async fn sleep_to(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

/// Runs one action of the state machine and reports how it went.
async fn act(action: Action, r: &Run, holding: &mut Holding) -> Outcome {
    let c = r.control.clone();
    match action {
        Action::Pause => {
            let target = r.target.clone();
            match to_the_end(move || c.pause(&target)).await {
                Some(Ok(PauseResult::Paused(p))) => {
                    holding.paused = Some(p);
                    Outcome::Done
                }
                Some(Ok(PauseResult::NotPlaying)) => Outcome::Nothing,
                _ => Outcome::Failed,
            }
        }
        Action::Play => {
            let target = r.target.clone();
            match to_the_end(move || c.play(&target)).await {
                Some(Ok(PlayResult::Played)) => Outcome::Done,
                Some(Ok(PlayResult::Nothing)) => Outcome::Nothing,
                _ => Outcome::Failed,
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
                    holding.paused = Some(rest);
                    Outcome::Failed
                }
                _ => {
                    holding.paused = Some(paused);
                    Outcome::Failed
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
                (_, id) => {
                    // Part of it may have happened: repair undoes it.
                    if let Some(id) = id {
                        r.journal.orphan(id);
                    }
                    Outcome::Failed
                }
            }
        }
        Action::Unmute => {
            let Some((muted, id)) = holding.muted.take() else {
                return Outcome::Nothing;
            };
            let m = muted.clone();
            match blocking(move || c.unmute(&m)).await {
                Some(Ok(seen)) => {
                    if seen > 0 {
                        r.journal.forget(id);
                    } else {
                        // No stream to unmute: the app's next one may come up muted.
                        r.journal.orphan(id);
                    }
                    Outcome::Done
                }
                _ => {
                    holding.muted = Some((muted, id));
                    Outcome::Failed
                }
            }
        }
        Action::Check => check(c, r, holding).await,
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
            _ => {
                holding.paused = Some(paused);
                Outcome::Failed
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
            _ => {
                holding.muted = Some((muted, id));
                Outcome::Failed
            }
        };
    }
    Outcome::Nothing
}

#[cfg(test)]
mod tests;
