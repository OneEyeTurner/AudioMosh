//! Stage hand-off: pause or mute the app a member shares while another stream holds the stage, and
//! bring it back when the share is heard again.
//!
//! One [`Handoff`] runs per live share. The engine tells it where the stage is
//! ([`Handoff::stage`]), what the user picked ([`Handoff::set_policy`]), when the share ends
//! ([`Handoff::end`]) and how each action went ([`Handoff::outcome`]). [`Handoff::next`] says what
//! to do now, or when to ask again. It only undoes what it holds, and the platform checks before
//! it resumes that the player is still paused. One rule acts on a player it did not pause: when
//! the share is picked for the stage under *Pause*, it plays the share's paused player once, so
//! the room hears music at once. A second does too: when the share's playing player moves to its
//! next song as the turn passes on ([`Handoff::song_changed`]), it pauses that player once, between
//! the two songs, so the room hears the end of the one and the start of the next whole. No I/O:
//! time enters as `now_ms`. See `docs/design/stage-handoff.md`.
//!
//! The room's presses on the share's player (see `remote`) run through the same machine, with
//! [`Handoff::press`], so a press and a pause, resume or play never run at once or undo each
//! other. A press runs only while the share holds the stage: off stage, the room does not hear the
//! player, and the hand-off owns its pause. A Play/Pause while the hand-off still owes the player
//! its resume is that resume, run at once, so the player plays once and nothing toggles it back.
//! A Play/Pause drops a pick's play not yet run, so the play never undoes it. A pause the room
//! pressed is not the hand-off's to undo: it holds while the stage moves away and back.

use serde::{Deserialize, Serialize};

use crate::ids::StreamKey;
use crate::remote::{MediaAction, MediaResult};
use crate::room::{RoomState, Seat, song_over};
use crate::songwatch::START_MS;
use crate::turns::Over;

/// In a room that takes no turns, the stage must stay elsewhere this long before the app is
/// silenced, so a stage that flips back within a second never touches the player.
pub const SILENCE_AFTER_MS: u64 = 1_000;
/// The share must hold the stage this long before its app comes back.
pub const RESTORE_ON_STAGE_MS: u64 = 250;
/// An empty stage brings the app back only after this long. Between two queued tracks, or while a
/// new queue owner publishes, the stage is empty for a moment.
pub const RESTORE_EMPTY_MS: u64 = 3_000;
/// While something is held, check this often that it still is, so a player the user resumed by
/// hand is not resumed again later.
pub const CHECK_EVERY_MS: u64 = 2_000;
/// A failed resume or unmute is tried again after this long.
pub const RETRY_MS: u64 = 2_000;
/// A move onto the stage is a pick, which plays the share's paused player, only when the share was
/// off the stage this long before it and holds the stage this long after it. A stage that flips or
/// blips never starts a player the user paused. As long as the debounce to silence.
pub const PICK_MS: u64 = 1_000;
/// A resume is tried this many times. A player left paused is safe, and a resume long after the
/// share came back would surprise. An unmute is tried until it works: a muted app is the unsafe
/// state.
pub const RESUME_TRIES: u8 = 3;
/// A player names its next song before the last of the old one has left it: mpv by 0.11 to 0.19 s.
/// The pause at a song's boundary waits this long after the player's event.
pub const TAIL_MS: u64 = 150;
/// A pause at a song's boundary, made while the share still holds the stage, is undone when the
/// stage has not left the share this long after it.
pub const BOUNDARY_HOLD_MS: u64 = 5_000;
/// A pause at a song's boundary that could not run this long after its time is dropped: the new
/// song has played on, and a pause would stop it where it stands.
const BOUNDARY_LATE_MS: u64 = RETRY_MS;

/// What the user picked for one share: "When someone else takes the stage".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    /// Pause the shared app's player. Mutes the app instead when no player can be paused.
    Pause,
    /// Mute the shared app.
    Mute,
    /// Do nothing.
    Off,
}

/// What the platform can do for one share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Support {
    pub pause: bool,
    pub mute: bool,
}

impl Support {
    /// The policy a new share starts with: pause where possible, else mute, else nothing.
    pub fn default_policy(self) -> Policy {
        if self.pause {
            Policy::Pause
        } else if self.mute {
            Policy::Mute
        } else {
            Policy::Off
        }
    }
}

/// Where the stage is, seen from one share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The share holds the stage.
    Mine,
    /// A stream that AudioMosh plays to this member holds the stage: another member's stream, or
    /// this member's own queued track.
    Other,
    /// Nothing that AudioMosh plays to this member holds the stage: no stage at all, or another of
    /// this member's live shares, which AudioMosh never plays back to its owner.
    Empty,
}

impl Stage {
    /// `share` is the share's own stream. Its member is the local member. The share is on stage
    /// when it holds a seat. Without one, the stage is elsewhere while any seat plays a stream
    /// AudioMosh plays to this member.
    pub fn of(stage: &[Seat], share: StreamKey) -> Stage {
        if stage.iter().any(|s| s.key == share) {
            Stage::Mine
        } else if stage.iter().any(|s| s.key.audible_to(share.member)) {
            Stage::Other
        } else {
            Stage::Empty
        }
    }
}

/// Whether another stream holds the stage once the song `share` plays now is over. Only in a room
/// that takes turns (`state.turns`): true when `share` holds the stage and the song's end passes
/// the turn to a stream this member hears, and when such a stream holds the stage already.
pub fn passes_on(state: &RoomState, share: StreamKey) -> bool {
    if state.turns.is_none() {
        return false;
    }
    match Stage::of(&state.stage, share) {
        Stage::Other => true,
        Stage::Empty => false,
        Stage::Mine => {
            let mut after = state.clone();
            song_over(&mut after, share, Over::Ended, state.clock.0);
            Stage::of(&after.stage, share) == Stage::Other
        }
    }
}

/// What the pause at a song's boundary does to the player that just moved to its next song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtStart {
    /// The song is past its start: leave the player alone.
    Leave,
    /// Pause the player where it stands.
    Pause,
    /// Pause the player and put the song back at its start.
    Rewind,
}

/// Decides [`AtStart`] for a player whose new song stands at `position_ms`, `None` when the
/// player does not say. A song more than [`START_MS`] in did not just start. A player that counts
/// down to the song, as mpv does while the last of the old one still sounds, is at its start. Only
/// a song whose position is known, in a player that can seek, is put back.
pub fn at_start(position_ms: Option<i64>, can_seek: bool) -> AtStart {
    match position_ms {
        Some(at) if at > i64::from(START_MS) => AtStart::Leave,
        Some(_) if can_seek => AtStart::Rewind,
        _ => AtStart::Pause,
    }
}

/// What AudioMosh changed for a share and still has to undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Held {
    Nothing,
    Paused,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Pause the app's players that are playing.
    Pause,
    /// Mute the app.
    Mute,
    /// Play the players this share paused, if they are still paused.
    Resume,
    /// Unmute what this share muted.
    Unmute,
    /// Check that what is held is still in place, and keep a mute on streams the app opened since.
    Check,
    /// The share was picked for the stage: play its players that are paused, whoever paused them,
    /// unless one of them plays already. Holds nothing, and runs once per move onto the stage.
    Play,
    /// The share's player moved to its next song as the turn passes: pause it now, and put the
    /// new song back at its start where the player can seek. Holds the pause as `Pause` does.
    PauseAtStart,
    /// A member pressed a media key on the share's player. Only from [`Handoff::press`].
    Press(MediaAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Pause, pause at start: a playing player was paused. Mute: the app is muted. Resume, unmute:
    /// done. Check: what is held is still in place. Play: a paused player plays now.
    Done,
    /// Nothing to change or undo. Pause: a player matched but none was playing. Pause at start:
    /// the player does not play, or its song is past its start. Play: one plays already, or none
    /// is paused. Resume and unmute:
    /// nothing was left to undo, such as an app with no stream left to unmute: the engine keeps
    /// the mute in its journal for repair. Check: the user undid the change, or the player or app
    /// is gone.
    Nothing,
    /// The platform could not do it. After a failed pause, a mute may follow. A pause or mute
    /// reports this only when it changed nothing, or when the engine's journal covers what it
    /// changed: the engine waits for a slow pause or mute to finish rather than give up on it. A
    /// failed pause at start changes nothing in the machine.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Run this, then report it with [`Handoff::outcome`].
    Act(Action),
    /// Nothing to do before this time, unless an input changes.
    Wait(u64),
    /// Nothing to do until an input changes or the pending action reports.
    Idle,
    /// The share ended and nothing is held.
    Finished,
}

#[derive(Debug, Clone)]
pub struct Handoff {
    policy: Policy,
    support: Support,
    stage: Stage,
    /// When `stage` last changed.
    since_ms: u64,
    held: Held,
    /// Silencing ran in this off-stage period, or the user undid it: wait for the next period.
    tried: bool,
    /// A pause failed in this off-stage period, so a pause policy mutes instead.
    pause_failed: bool,
    /// Since the stage last left, the share was heard, or the stage stayed empty, long enough to
    /// restore the app: the next off-stage period is a new one.
    period_over: bool,
    /// The user undid part of a mute: unmute the rest.
    released: bool,
    /// The first stage report came in. The stage a share starts on is not a move onto it.
    known: bool,
    /// Since when the share is off the stage, as the reports show it. `None` while it holds the
    /// stage or before the first report.
    off_since_ms: Option<u64>,
    /// The share was picked under *Pause*, and its paused player is still to be played. Leaving
    /// the stage, a new setting or the end drops it.
    play_due: bool,
    boundary_at_ms: Option<u64>,
    held_on_stage_until_ms: Option<u64>,
    /// The room takes turns, so a stage that left stays away: silence at once.
    turns: bool,
    /// The action running, and the setting it started under.
    pending: Option<(Action, Policy)>,
    check_at_ms: u64,
    retry_at_ms: u64,
    resume_failures: u8,
    ended: bool,
}

impl Handoff {
    /// A share that just started and whose stage is not known yet.
    pub fn new(policy: Policy, support: Support, now_ms: u64) -> Handoff {
        Handoff {
            policy,
            support,
            stage: Stage::Empty,
            since_ms: now_ms,
            held: Held::Nothing,
            tried: false,
            pause_failed: false,
            period_over: false,
            released: false,
            known: false,
            off_since_ms: None,
            play_due: false,
            boundary_at_ms: None,
            held_on_stage_until_ms: None,
            turns: false,
            pending: None,
            check_at_ms: 0,
            retry_at_ms: 0,
            resume_failures: 0,
            ended: false,
        }
    }

    pub fn held(&self) -> Held {
        self.held
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// The share's view of the stage, after every room snapshot. A snapshot that leaves it where
    /// it was changes nothing, so the debounce runs from the first snapshot of each new value.
    pub fn stage(&mut self, stage: Stage, now_ms: u64) {
        if !self.known && stage != Stage::Mine {
            self.off_since_ms = Some(now_ms);
        }
        self.known = true;
        if stage == self.stage {
            return;
        }
        if self.restore_due(now_ms) {
            self.period_over = true;
        }
        if stage == Stage::Other && self.period_over {
            // A new off-stage period: try again, whatever happened in the last one. A stage that
            // left for less than its restore delay, such as the gap between two queued tracks,
            // keeps the old period, so a player the user resumed by hand stays playing.
            self.tried = false;
            self.pause_failed = false;
            self.period_over = false;
        }
        if self.held_on_stage_until_ms.take().is_some() && stage == Stage::Other {
            self.tried = true;
        }
        // Picked: the share moved onto the stage after it was off it for a second. Not the stage
        // it started on, nor a blip. The play runs once, on the move, so a pause the user presses
        // while on stage stays. A pick that loses the stage before it plays, while still within
        // its time, keeps when the share left, so a flip that ends back on the share still plays.
        if stage == Stage::Mine {
            let picked = self
                .off_since_ms
                .is_some_and(|t| now_ms >= t.saturating_add(PICK_MS));
            self.play_due = picked && self.policy == Policy::Pause && self.support.pause;
            if !self.play_due {
                self.off_since_ms = None;
            }
        } else {
            let live_pick = self.play_due && now_ms <= self.play_by();
            if self.stage == Stage::Mine && !live_pick {
                self.off_since_ms = Some(now_ms);
            }
            self.play_due = false;
        }
        self.stage = stage;
        self.since_ms = now_ms;
        self.resume_failures = 0;
        self.drop_stale_boundary();
    }

    /// Whether the room takes turns (`RoomState::turns`). There the stage moves when a turn ends
    /// and does not flip back, so the app is silenced as soon as the stage is elsewhere, with no
    /// [`SILENCE_AFTER_MS`] wait: the wait would let the player run on over the next turn. A
    /// pause still waiting for its song boundary then runs at once too, so the new song is still
    /// put back at its start.
    pub fn turns(&mut self, turns: bool) {
        self.turns = turns;
    }

    /// The share's player moved to its next song. `passes` is [`passes_on`] for the room as it is
    /// now, false when the room shows no song for the share. Feed it the latest stage first. When
    /// the turn passes on, under *Pause*, with nothing held, and while the share holds the stage
    /// or the stage is elsewhere and this period's silencing has not run, a pause is due
    /// [`TAIL_MS`] later, or as soon as the stage is elsewhere in a room that takes turns
    /// ([`Action::PauseAtStart`]). Otherwise this changes nothing.
    pub fn song_changed(&mut self, passes: bool, now_ms: u64) {
        if passes && self.boundary_allowed() {
            self.boundary_at_ms = Some(now_ms.saturating_add(TAIL_MS));
        }
    }

    /// The user changed the setting. `Off` undoes what is held at once. Any other choice applies
    /// at once if the stage is elsewhere and nothing is held, even after the user undid the last
    /// one by hand: they just asked for it. A pause already held stays when the user switches to
    /// mute: it silences the app too, and keeps the song's place. A play not yet run is dropped:
    /// only a move onto the stage plays.
    pub fn set_policy(&mut self, policy: Policy) {
        if policy == self.policy {
            return;
        }
        self.policy = policy;
        self.play_due = false;
        self.boundary_at_ms = None;
        if self.held == Held::Nothing {
            self.tried = false;
            self.pause_failed = false;
        }
    }

    /// The share stopped, the member left the room or the app is closing: undo what is held now.
    pub fn end(&mut self) {
        self.ended = true;
        self.play_due = false;
        self.boundary_at_ms = None;
    }

    /// A member pressed `action` on the share's player. Gives the action to run now, then report
    /// with [`Handoff::outcome`], or why the press does not run. Feed it the latest stage first.
    pub fn press(&mut self, action: MediaAction) -> Result<Action, MediaResult> {
        if self.ended {
            return Err(MediaResult::NoPlayer);
        }
        if self.stage != Stage::Mine {
            return Err(MediaResult::NotOnStage);
        }
        if self.pending.is_some() {
            return Err(MediaResult::TooFast);
        }
        let run = match (action, self.held) {
            // The share is back on stage and its resume is due within moments, or being retried:
            // play now. Toggling would pause it again once the resume ran.
            (MediaAction::PlayPause, Held::Paused) => Action::Resume,
            _ => Action::Press(action),
        };
        // The room just played with the player on stage, so the next time the stage leaves is a
        // new off-stage period, even if it leaves within the restore delay: else a player the
        // press started would play on off stage.
        self.period_over = true;
        // Play/Pause is the room's word on whether the player plays: a pick's play still to run
        // would undo it. Next and Previous leave the play due, since they say nothing about it.
        if action == MediaAction::PlayPause {
            self.play_due = false;
        }
        self.pending = Some((run, self.policy));
        Ok(run)
    }

    pub fn next(&mut self, now_ms: u64) -> Step {
        if self.pending.is_some() {
            return Step::Idle;
        }
        self.drop_stale_boundary();
        let Some(at) = self.boundary_at_ms else {
            return self.next_usual(now_ms);
        };
        let turn_over = self.turns && self.stage == Stage::Other;
        if turn_over || now_ms >= at {
            self.boundary_at_ms = None;
            return if now_ms <= at.saturating_add(BOUNDARY_LATE_MS) {
                self.act(Action::PauseAtStart)
            } else {
                self.next_usual(now_ms)
            };
        }
        match self.next_usual(now_ms) {
            Step::Wait(until) => Step::Wait(until.min(at)),
            Step::Idle => Step::Wait(at),
            step => step,
        }
    }

    fn next_usual(&mut self, now_ms: u64) -> Step {
        if self.held != Held::Nothing {
            let restore = match self.held {
                Held::Paused => Action::Resume,
                _ => Action::Unmute,
            };
            let restore_at = if self.ended || self.released || self.policy == Policy::Off {
                Some(0)
            } else {
                self.restore_at()
            };
            let held_on_stage = self.held_on_stage_until_ms.is_some();
            return match restore_at.map(|at| at.max(self.retry_at_ms)) {
                Some(at) if now_ms >= at => self.act(restore),
                Some(_) if held_on_stage && now_ms >= self.check_at_ms => self.act(Action::Check),
                Some(at) if held_on_stage => Step::Wait(at.min(self.check_at_ms)),
                Some(at) => Step::Wait(at),
                None if now_ms >= self.check_at_ms => self.act(Action::Check),
                None => Step::Wait(self.check_at_ms),
            };
        }
        if self.ended {
            return Step::Finished;
        }
        if self.play_due {
            // Only on stage: leaving it drops the play.
            let at = self.since_ms.saturating_add(PICK_MS);
            if now_ms < at {
                return Step::Wait(at);
            }
            self.play_due = false;
            // A restore or a slow action that held it up for longer than a retry drops it: a
            // player started late would surprise, and could undo a pause pressed on stage.
            if now_ms <= self.play_by() {
                return self.act(Action::Play);
            }
        }
        if self.stage != Stage::Other || self.tried {
            return Step::Idle;
        }
        let Some(action) = self.silence() else {
            return Step::Idle;
        };
        let wait = if self.turns { 0 } else { SILENCE_AFTER_MS };
        let at = self.since_ms.saturating_add(wait);
        if now_ms >= at {
            self.act(action)
        } else {
            Step::Wait(at)
        }
    }

    /// Reports how the action `next` asked for went. An outcome with no pending action is ignored.
    pub fn outcome(&mut self, outcome: Outcome, now_ms: u64) {
        let Some((action, started_under)) = self.pending.take() else {
            return;
        };
        match (action, outcome) {
            (Action::Pause, Outcome::Done) => self.hold(Held::Paused, now_ms),
            (Action::Mute, Outcome::Done) => self.hold(Held::Muted, now_ms),
            (Action::PauseAtStart, Outcome::Done) => {
                self.hold(Held::Paused, now_ms);
                self.play_due = false;
                if self.stage == Stage::Mine {
                    self.held_on_stage_until_ms = Some(now_ms.saturating_add(BOUNDARY_HOLD_MS));
                }
            }
            (Action::PauseAtStart, _) => {}
            // The user changed the setting while it ran: the new one applies now.
            (Action::Pause | Action::Mute, _) if self.policy != started_under => {}
            (Action::Pause, Outcome::Failed)
                if self.policy == Policy::Pause && self.support.mute =>
            {
                self.pause_failed = true;
            }
            (Action::Pause | Action::Mute, _) => self.tried = true,
            (Action::Resume, Outcome::Failed) if self.resume_failures + 1 < RESUME_TRIES => {
                self.resume_failures += 1;
                self.retry_at_ms = now_ms.saturating_add(RETRY_MS);
            }
            // A resume that played what this share paused takes the place of the play. Out of
            // tries, the player stays paused: safe, and the user can press play. A resume that
            // found nothing left, because the user took the player over, lets the play run.
            (Action::Resume, Outcome::Done | Outcome::Failed) => {
                self.play_due = false;
                self.let_go();
            }
            (Action::Resume, Outcome::Nothing)
            | (Action::Unmute, Outcome::Done | Outcome::Nothing) => {
                self.let_go();
            }
            (Action::Unmute, Outcome::Failed) => self.retry_at_ms = now_ms.saturating_add(RETRY_MS),
            (Action::Check, Outcome::Nothing) => match self.held {
                Held::Muted => self.released = true,
                _ => self.let_go(),
            },
            (Action::Check, _) => self.check_at_ms = now_ms.saturating_add(CHECK_EVERY_MS),
            // Holds nothing and is not tried again: a player started late would surprise.
            (Action::Play, _) => {}
            // A press holds nothing for the hand-off to undo.
            (Action::Press(_), _) => {}
        }
        self.drop_stale_boundary();
    }

    fn act(&mut self, action: Action) -> Step {
        self.pending = Some((action, self.policy));
        Step::Act(action)
    }

    /// The last moment a pick may still play: a retry after it was due.
    fn play_by(&self) -> u64 {
        self.since_ms.saturating_add(PICK_MS + RETRY_MS)
    }

    /// Nothing is held any more.
    fn let_go(&mut self) {
        self.held = Held::Nothing;
        self.released = false;
        self.boundary_at_ms = None;
        self.held_on_stage_until_ms = None;
    }

    fn hold(&mut self, held: Held, now_ms: u64) {
        self.held = held;
        self.tried = true;
        self.boundary_at_ms = None;
        self.held_on_stage_until_ms = None;
        self.check_at_ms = now_ms.saturating_add(CHECK_EVERY_MS);
        self.retry_at_ms = 0;
        self.resume_failures = 0;
    }

    /// When the stage, as it is, brings the app back. `None` while it is elsewhere.
    fn restore_at(&self) -> Option<u64> {
        match self.stage {
            Stage::Other => None,
            Stage::Mine => Some(
                self.held_on_stage_until_ms
                    .unwrap_or_else(|| self.since_ms.saturating_add(RESTORE_ON_STAGE_MS)),
            ),
            Stage::Empty => Some(self.since_ms.saturating_add(RESTORE_EMPTY_MS)),
        }
    }

    fn boundary_allowed(&self) -> bool {
        self.policy == Policy::Pause
            && self.support.pause
            && self.held == Held::Nothing
            && !self.ended
            && match self.stage {
                Stage::Mine => true,
                Stage::Other => !self.tried,
                Stage::Empty => false,
            }
    }

    fn drop_stale_boundary(&mut self) {
        if !self.boundary_allowed() {
            self.boundary_at_ms = None;
        }
    }

    fn restore_due(&self, now_ms: u64) -> bool {
        self.restore_at().is_some_and(|at| now_ms >= at)
    }

    /// The first silencing action the policy and the platform allow in this period.
    fn silence(&self) -> Option<Action> {
        match self.policy {
            Policy::Off => None,
            Policy::Pause if self.support.pause && !self.pause_failed => Some(Action::Pause),
            Policy::Pause | Policy::Mute if self.support.mute => Some(Action::Mute),
            Policy::Pause | Policy::Mute => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{MemberIdx, PeerAddr, PeerId, SourceId};
    use crate::room::{Intent, SourceInfo, SourceKind, apply, join, tick};
    use crate::turns::{Block, DEFAULT_LONG_SONG_MS, Phase, Sequence, Slot, TurnRule};
    use proptest::prelude::*;

    const BOTH: Support = Support {
        pause: true,
        mute: true,
    };

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    /// Runs `h` at `now` and reports `outcome` for any action it takes. Returns the action.
    fn run(h: &mut Handoff, now: u64, outcome: Outcome) -> Option<Action> {
        match h.next(now) {
            Step::Act(a) => {
                h.outcome(outcome, now);
                Some(a)
            }
            _ => None,
        }
    }

    #[test]
    fn stage_of_a_share() {
        let mine = key(1, 2);
        let seats = |keys: &[StreamKey]| keys.iter().copied().map(Seat::new).collect::<Vec<_>>();
        assert_eq!(Stage::of(&seats(&[mine]), mine), Stage::Mine);
        assert_eq!(Stage::of(&seats(&[key(0, 2)]), mine), Stage::Other);
        assert_eq!(
            Stage::of(&seats(&[key(1, SourceId::QUEUE.0)]), mine),
            Stage::Other,
            "my queued track plays to me, so it clashes with my app"
        );
        assert_eq!(
            Stage::of(&seats(&[key(1, 3)]), mine),
            Stage::Empty,
            "my other share never plays to me"
        );
        assert_eq!(Stage::of(&[], mine), Stage::Empty);
    }

    #[test]
    fn the_boundary_pause_rewinds_only_a_song_at_its_start_in_a_player_that_seeks() {
        assert_eq!(at_start(Some(40), true), AtStart::Rewind);
        assert_eq!(
            at_start(Some(-190), true),
            AtStart::Rewind,
            "mpv counts down to the song"
        );
        assert_eq!(
            at_start(Some(40), false),
            AtStart::Pause,
            "a player that cannot seek"
        );
        assert_eq!(
            at_start(None, true),
            AtStart::Pause,
            "a player that tells no position"
        );
        assert_eq!(at_start(Some(3_000), true), AtStart::Rewind);
        assert_eq!(
            at_start(Some(3_001), true),
            AtStart::Leave,
            "past the start"
        );
        assert_eq!(at_start(Some(3_001), false), AtStart::Leave);
    }

    #[test]
    fn a_share_on_any_seat_is_mine_and_one_without_a_seat_hears_the_others() {
        let mine = key(1, 2);
        let seats = |keys: &[StreamKey]| keys.iter().copied().map(Seat::new).collect::<Vec<_>>();
        assert_eq!(
            Stage::of(&seats(&[key(0, 0), mine, key(2, 0)]), mine),
            Stage::Mine
        );
        assert_eq!(
            Stage::of(&seats(&[key(0, 0), key(2, 0)]), mine),
            Stage::Other,
            "another seat plays and mine has none"
        );
        assert_eq!(
            Stage::of(&seats(&[key(1, 3), key(2, 0)]), mine),
            Stage::Other,
            "my other share holds a seat, but a friend's plays too"
        );
        assert_eq!(
            Stage::of(&seats(&[key(1, 3)]), mine),
            Stage::Empty,
            "only my other share plays"
        );
    }

    #[test]
    fn default_policy_prefers_pause_then_mute() {
        assert_eq!(BOTH.default_policy(), Policy::Pause);
        let mute = Support {
            pause: false,
            mute: true,
        };
        assert_eq!(mute.default_policy(), Policy::Mute);
        assert_eq!(Support::default().default_policy(), Policy::Off);
    }

    #[test]
    fn a_stage_taken_for_less_than_a_second_touches_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 100);
        assert_eq!(h.next(100), Step::Wait(100 + SILENCE_AFTER_MS));
        assert_eq!(h.next(1_099), Step::Wait(1_100));
        h.stage(Stage::Mine, 1_099);
        assert_eq!(h.next(5_000), Step::Idle);
        assert_eq!(h.held(), Held::Nothing);
    }

    /// A share on stage in a room that takes turns.
    fn in_turns() -> Handoff {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.turns(true);
        h.stage(Stage::Mine, 0);
        h
    }

    #[test]
    fn in_turns_the_player_pauses_the_moment_the_stage_leaves() {
        let mut h = in_turns();
        for turn in 1..4 {
            let left = turn * 100_000;
            h.stage(Stage::Other, left);
            assert_eq!(run(&mut h, left, Outcome::Done), Some(Action::Pause));
            assert_eq!(h.held(), Held::Paused);
            let back = left + 50_000;
            h.stage(Stage::Mine, back);
            assert_eq!(h.next(back), Step::Wait(back + RESTORE_ON_STAGE_MS));
            let restored = back + RESTORE_ON_STAGE_MS;
            assert_eq!(run(&mut h, restored, Outcome::Done), Some(Action::Resume));
        }
    }

    #[test]
    fn in_turns_a_failed_pause_falls_back_to_mute_at_once() {
        let mut h = in_turns();
        h.stage(Stage::Other, 10_000);
        assert_eq!(run(&mut h, 10_000, Outcome::Failed), Some(Action::Pause));
        assert_eq!(run(&mut h, 10_000, Outcome::Done), Some(Action::Mute));
        assert_eq!(h.held(), Held::Muted);
    }

    #[test]
    fn a_room_that_stops_taking_turns_waits_a_second_again() {
        let mut h = in_turns();
        h.turns(false);
        h.stage(Stage::Other, 10_000);
        assert_eq!(h.next(10_000), Step::Wait(10_000 + SILENCE_AFTER_MS));
        assert_eq!(h.next(10_999), Step::Wait(11_000));
        h.turns(true);
        assert_eq!(h.next(10_999), Step::Act(Action::Pause), "turns again");
    }

    #[test]
    fn pauses_off_stage_and_resumes_back_on_stage() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        assert_eq!(run(&mut h, 11_000, Outcome::Done), Some(Action::Pause));
        assert_eq!(h.held(), Held::Paused);
        h.stage(Stage::Mine, 20_000);
        assert_eq!(h.next(20_000), Step::Wait(20_000 + RESTORE_ON_STAGE_MS));
        assert_eq!(run(&mut h, 20_250, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(30_000), Step::Idle);
    }

    #[test]
    fn a_share_that_starts_off_stage_is_silenced() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(
            run(&mut h, SILENCE_AFTER_MS, Outcome::Done),
            Some(Action::Mute)
        );
        assert_eq!(h.held(), Held::Muted);
    }

    #[test]
    fn a_failed_pause_falls_back_to_mute() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Failed), Some(Action::Pause));
        assert_eq!(run(&mut h, 1_000, Outcome::Done), Some(Action::Mute));
        assert_eq!(h.held(), Held::Muted);
        h.stage(Stage::Mine, 2_000);
        assert_eq!(run(&mut h, 2_250, Outcome::Done), Some(Action::Unmute));
        // The next period tries a pause first again.
        h.stage(Stage::Other, 3_000);
        assert_eq!(run(&mut h, 4_000, Outcome::Done), Some(Action::Pause));
    }

    #[test]
    fn a_failed_pause_without_mute_gives_up_for_the_period() {
        let pause_only = Support {
            pause: true,
            mute: false,
        };
        let mut h = Handoff::new(Policy::Pause, pause_only, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Failed), Some(Action::Pause));
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn a_player_that_was_not_playing_is_left_alone() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Nothing), Some(Action::Pause));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(60_000), Step::Idle, "no mute, no second try");
        h.stage(Stage::Mine, 60_000);
        assert_eq!(h.next(60_000), Step::Wait(61_000));
        assert_eq!(
            run(&mut h, 61_000, Outcome::Done),
            Some(Action::Play),
            "nothing to resume: picked, it plays"
        );
    }

    #[test]
    fn mute_policy_never_pauses_and_pause_falls_to_mute_without_pause_support() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Mute));
        let mute_only = Support {
            pause: false,
            mute: true,
        };
        let mut h = Handoff::new(Policy::Pause, mute_only, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Mute));
    }

    #[test]
    fn off_or_no_support_does_nothing() {
        for (policy, support) in [
            (Policy::Off, BOTH),
            (Policy::Pause, Support::default()),
            (Policy::Mute, Support::default()),
        ] {
            let mut h = Handoff::new(policy, support, 0);
            h.stage(Stage::Other, 0);
            assert_eq!(h.next(60_000), Step::Idle, "{policy:?} {support:?}");
        }
    }

    #[test]
    fn turning_it_off_restores_at_once() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.set_policy(Policy::Off);
        assert_eq!(run(&mut h, 1_500, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn a_new_choice_applies_at_once_off_stage() {
        let mut h = Handoff::new(Policy::Off, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(30_000), Step::Idle);
        h.set_policy(Policy::Mute);
        assert_eq!(h.next(30_000), Step::Act(Action::Mute));
    }

    #[test]
    fn a_held_pause_stays_when_the_user_switches_to_mute() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.set_policy(Policy::Mute);
        assert_eq!(h.next(1_500), Step::Wait(1_000 + CHECK_EVERY_MS));
        assert_eq!(h.held(), Held::Paused);
    }

    #[test]
    fn an_empty_stage_restores_only_after_three_seconds() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        // Between two queued tracks.
        h.stage(Stage::Empty, 5_000);
        assert_eq!(h.next(5_000), Step::Wait(5_000 + RESTORE_EMPTY_MS));
        h.stage(Stage::Other, 5_600);
        assert_eq!(h.next(8_100), Step::Act(Action::Check));
        h.outcome(Outcome::Done, 8_100);
        assert_eq!(h.held(), Held::Paused);
        // The queue ran out.
        h.stage(Stage::Empty, 9_000);
        assert_eq!(run(&mut h, 12_000, Outcome::Done), Some(Action::Resume));
    }

    #[test]
    fn a_player_resumed_by_hand_is_not_paused_again_this_period() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        assert_eq!(h.next(2_000), Step::Wait(3_000));
        assert_eq!(run(&mut h, 3_000, Outcome::Nothing), Some(Action::Check));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(60_000), Step::Idle);
        h.stage(Stage::Mine, 60_000);
        assert_eq!(
            run(&mut h, 61_000, Outcome::Nothing),
            Some(Action::Play),
            "nothing to resume: a play, which finds it playing"
        );
        h.stage(Stage::Other, 70_000);
        assert_eq!(h.next(71_000), Step::Act(Action::Pause), "a new period");
    }

    #[test]
    fn a_mute_undone_in_part_unmutes_the_rest() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        assert_eq!(run(&mut h, 3_000, Outcome::Nothing), Some(Action::Check));
        assert_eq!(run(&mut h, 3_000, Outcome::Done), Some(Action::Unmute));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn a_failed_unmute_is_retried_until_it_works() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 5_000);
        let mut now = 5_250;
        for _ in 0..10 {
            assert_eq!(run(&mut h, now, Outcome::Failed), Some(Action::Unmute));
            assert_eq!(h.next(now), Step::Wait(now + RETRY_MS));
            now += RETRY_MS;
        }
        assert_eq!(run(&mut h, now, Outcome::Done), Some(Action::Unmute));
        assert_eq!(h.held(), Held::Nothing);
    }

    #[test]
    fn a_failed_resume_is_tried_three_times() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(run(&mut h, 5_250, Outcome::Failed), Some(Action::Resume));
        assert_eq!(h.held(), Held::Paused);
        assert_eq!(h.next(5_250), Step::Wait(5_250 + RETRY_MS));
        assert_eq!(run(&mut h, 7_250, Outcome::Failed), Some(Action::Resume));
        assert_eq!(run(&mut h, 9_250, Outcome::Failed), Some(Action::Resume));
        assert_eq!(
            h.held(),
            Held::Nothing,
            "out of tries: the player stays paused"
        );
        assert_eq!(h.next(60_000), Step::Idle);

        // A retry that works.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.end();
        assert_eq!(run(&mut h, 1_000, Outcome::Failed), Some(Action::Resume));
        assert_eq!(run(&mut h, 3_000, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.next(3_000), Step::Finished);
    }

    #[test]
    fn a_short_gap_in_the_stage_keeps_a_player_the_user_resumed_playing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        assert_eq!(run(&mut h, 3_000, Outcome::Nothing), Some(Action::Check));
        // Between two queued tracks, then a share on stage for less than its restore delay.
        h.stage(Stage::Empty, 10_000);
        h.stage(Stage::Other, 10_100);
        assert_eq!(h.next(20_000), Step::Idle);
        h.stage(Stage::Mine, 20_000);
        h.stage(Stage::Other, 20_200);
        assert_eq!(h.next(30_000), Step::Idle);
        // An empty stage for 3 s ends the period.
        h.stage(Stage::Empty, 30_000);
        h.stage(Stage::Other, 33_000);
        assert_eq!(h.next(34_000), Step::Act(Action::Pause));
    }

    #[test]
    fn a_failed_check_keeps_what_is_held_and_checks_again() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        assert_eq!(run(&mut h, 3_000, Outcome::Failed), Some(Action::Check));
        assert_eq!(h.held(), Held::Paused);
        assert_eq!(h.next(3_000), Step::Wait(3_000 + CHECK_EVERY_MS));
    }

    #[test]
    fn a_setting_changed_while_a_pause_runs_applies_when_it_fails() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Pause));
        h.set_policy(Policy::Mute);
        h.outcome(Outcome::Nothing, 1_200);
        assert_eq!(h.next(1_200), Step::Act(Action::Mute));

        // A pause that lands after a switch to Off is undone at once.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Pause));
        h.set_policy(Policy::Off);
        h.outcome(Outcome::Done, 1_200);
        assert_eq!(h.next(1_200), Step::Act(Action::Resume));
    }

    #[test]
    fn ending_restores_at_once_and_then_finishes() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.end();
        assert_eq!(run(&mut h, 1_001, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.next(1_001), Step::Finished);

        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.end();
        assert_eq!(h.next(0), Step::Finished);
    }

    #[test]
    fn ending_during_an_action_waits_for_it_then_restores() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Mute));
        h.end();
        assert_eq!(h.next(1_000), Step::Idle);
        h.outcome(Outcome::Done, 1_010);
        assert_eq!(run(&mut h, 1_010, Outcome::Done), Some(Action::Unmute));
        assert_eq!(h.next(1_010), Step::Finished);
    }

    #[test]
    fn a_stage_that_moves_between_others_keeps_the_pause() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        // Stage::Other again, for another member: no change.
        h.stage(Stage::Other, 1_500);
        assert_eq!(h.next(1_500), Step::Wait(3_000));
        assert_eq!(h.held(), Held::Paused);
    }

    #[test]
    fn a_stage_that_flips_every_half_second_never_touches_the_player() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        for i in 0..100u64 {
            let stage = if i % 2 == 0 {
                Stage::Other
            } else {
                Stage::Mine
            };
            h.stage(stage, i * 500);
            assert!(!matches!(h.next(i * 500 + 499), Step::Act(_)), "{i}");
        }
    }

    #[test]
    fn an_outcome_without_an_action_is_ignored() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.outcome(Outcome::Done, 0);
        assert_eq!(h.held(), Held::Nothing);
        // A second report of one action.
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 2_000);
        assert_eq!(run(&mut h, 2_250, Outcome::Done), Some(Action::Resume));
        h.outcome(Outcome::Done, 2_300);
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(2_300), Step::Idle);
    }

    #[test]
    fn a_press_runs_only_while_the_share_holds_the_stage() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        for stage in [Stage::Empty, Stage::Other] {
            h.stage(stage, 0);
            for a in MediaAction::ALL {
                assert_eq!(h.press(a), Err(MediaResult::NotOnStage), "{stage:?}");
            }
        }
        h.stage(Stage::Mine, 0);
        assert_eq!(
            h.press(MediaAction::Next),
            Ok(Action::Press(MediaAction::Next))
        );
        assert_eq!(
            h.press(MediaAction::Next),
            Err(MediaResult::TooFast),
            "one runs already"
        );
        h.outcome(Outcome::Done, 10);
        assert_eq!(h.held(), Held::Nothing, "a press holds nothing to undo");
        assert_eq!(h.next(10), Step::Idle);
        h.end();
        assert_eq!(h.press(MediaAction::Next), Err(MediaResult::NoPlayer));
    }

    #[test]
    fn no_press_runs_while_a_pause_or_resume_does() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Pause));
        h.outcome(Outcome::Done, 1_000);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(h.next(5_250), Step::Act(Action::Resume));
        for a in MediaAction::ALL {
            assert_eq!(h.press(a), Err(MediaResult::TooFast));
        }
        h.outcome(Outcome::Done, 5_300);
        assert_eq!(
            h.press(MediaAction::PlayPause),
            Ok(Action::Press(MediaAction::PlayPause)),
            "resumed: Play/Pause now pauses"
        );
    }

    #[test]
    fn play_pause_while_the_resume_is_due_is_the_resume_and_nothing_resumes_after() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Done), Some(Action::Pause));
        h.stage(Stage::Mine, 5_000);
        // The resume is due at 5,250. The room presses Play/Pause first.
        assert_eq!(h.press(MediaAction::PlayPause), Ok(Action::Resume));
        h.outcome(Outcome::Done, 5_100);
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(
            h.next(5_250),
            Step::Idle,
            "no second resume, no toggle back"
        );
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn next_while_the_resume_is_due_skips_and_the_resume_still_comes() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Done), Some(Action::Pause));
        h.stage(Stage::Mine, 5_000);
        assert_eq!(
            h.press(MediaAction::Next),
            Ok(Action::Press(MediaAction::Next))
        );
        h.outcome(Outcome::Done, 5_050);
        assert_eq!(h.held(), Held::Paused);
        assert_eq!(run(&mut h, 5_250, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing);
    }

    #[test]
    fn a_pause_the_room_pressed_on_stage_is_left_alone() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        assert_eq!(
            h.press(MediaAction::PlayPause),
            Ok(Action::Press(MediaAction::PlayPause))
        );
        h.outcome(Outcome::Done, 100);
        // Nothing is held, so the hand-off neither checks nor resumes it while on stage.
        assert_eq!(h.next(100_000), Step::Idle);
        assert_eq!(h.held(), Held::Nothing);
    }

    #[test]
    fn play_pause_before_a_pick_plays_drops_the_play_and_next_keeps_it() {
        // Picked from an empty stage: the play is due at 6,000. The room pauses first.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(
            h.press(MediaAction::PlayPause),
            Ok(Action::Press(MediaAction::PlayPause))
        );
        h.outcome(Outcome::Done, 5_100);
        assert_eq!(h.next(6_000), Step::Idle, "the room's word stands");
        assert_eq!(h.next(60_000), Step::Idle);

        // Next says nothing about playing: the pick still plays.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(
            h.press(MediaAction::Next),
            Ok(Action::Press(MediaAction::Next))
        );
        h.outcome(Outcome::Done, 5_100);
        assert_eq!(run(&mut h, 6_000, Outcome::Done), Some(Action::Play));
    }

    /// The bug the owner reported: the user paused the player, then their share was picked.
    #[test]
    fn a_player_the_user_paused_plays_when_the_share_is_picked() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        // Not playing: nothing to pause, nothing held.
        assert_eq!(run(&mut h, 11_000, Outcome::Nothing), Some(Action::Pause));
        h.stage(Stage::Mine, 20_000);
        assert_eq!(h.next(20_000), Step::Wait(20_000 + PICK_MS));
        assert_eq!(run(&mut h, 21_000, Outcome::Done), Some(Action::Play));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(60_000), Step::Idle);

        // Picked from an empty stage, with no pause tried before.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(run(&mut h, 6_000, Outcome::Done), Some(Action::Play));
    }

    #[test]
    fn a_player_the_handoff_paused_resumes_when_picked_and_is_not_played_again() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        assert_eq!(run(&mut h, 11_000, Outcome::Done), Some(Action::Pause));
        h.stage(Stage::Mine, 20_000);
        assert_eq!(run(&mut h, 20_250, Outcome::Done), Some(Action::Resume));
        assert_eq!(
            h.next(21_000),
            Step::Idle,
            "the resume took the place of the play"
        );
    }

    #[test]
    fn a_resume_that_finds_the_player_taken_over_lets_the_play_run() {
        // The player quit and came back paused while off stage: not the one this share paused.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        run(&mut h, 11_000, Outcome::Done);
        h.stage(Stage::Mine, 20_000);
        assert_eq!(run(&mut h, 20_250, Outcome::Nothing), Some(Action::Resume));
        assert_eq!(run(&mut h, 21_000, Outcome::Done), Some(Action::Play));
    }

    #[test]
    fn a_resume_that_gives_up_leaves_the_player_paused() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 10_000);
        run(&mut h, 11_000, Outcome::Done);
        h.stage(Stage::Mine, 20_000);
        for at in [20_250, 22_250, 24_250] {
            assert_eq!(run(&mut h, at, Outcome::Failed), Some(Action::Resume));
        }
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(60_000), Step::Idle, "no fourth try as a play");
    }

    #[test]
    fn a_pause_pressed_while_on_stage_stays() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Nothing);
        h.stage(Stage::Mine, 10_000);
        assert_eq!(run(&mut h, 11_000, Outcome::Done), Some(Action::Play));
        // The user pauses. Snapshots that keep the share on stage change nothing.
        for t in [12_000, 30_000, 300_000] {
            h.stage(Stage::Mine, t);
            assert_eq!(h.next(t), Step::Idle);
        }
        // Picked again after someone else held the stage: a new pick, so it plays.
        h.stage(Stage::Other, 400_000);
        assert_eq!(run(&mut h, 401_000, Outcome::Nothing), Some(Action::Pause));
        h.stage(Stage::Mine, 500_000);
        assert_eq!(run(&mut h, 501_000, Outcome::Done), Some(Action::Play));
    }

    #[test]
    fn the_stage_a_share_starts_on_plays_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn a_pick_that_does_not_hold_for_a_second_plays_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Nothing);
        h.stage(Stage::Mine, 10_000);
        assert_eq!(h.next(10_999), Step::Wait(11_000));
        h.stage(Stage::Empty, 10_999);
        assert_eq!(h.next(60_000), Step::Idle, "an empty stage plays nothing");
    }

    #[test]
    fn a_flip_that_ends_back_on_the_share_still_plays() {
        // Two friends grab the stage: the share is picked, loses it, and gets it back.
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Nothing);
        h.stage(Stage::Mine, 10_000);
        h.stage(Stage::Other, 10_400);
        h.stage(Stage::Mine, 10_800);
        assert_eq!(h.next(11_000), Step::Wait(11_800));
        assert_eq!(run(&mut h, 11_800, Outcome::Done), Some(Action::Play));
        assert_eq!(h.next(120_000), Step::Idle);
    }

    #[test]
    fn a_play_held_up_by_a_restore_for_longer_than_a_retry_is_dropped() {
        // The pause failed and fell back to a mute, which must come off before the play.
        let picked = |unmute_failures: usize| {
            let mut h = Handoff::new(Policy::Pause, BOTH, 0);
            h.stage(Stage::Other, 0);
            assert_eq!(run(&mut h, 1_000, Outcome::Failed), Some(Action::Pause));
            assert_eq!(run(&mut h, 1_000, Outcome::Done), Some(Action::Mute));
            h.stage(Stage::Mine, 20_000);
            let mut now = 20_250;
            for _ in 0..unmute_failures {
                assert_eq!(run(&mut h, now, Outcome::Failed), Some(Action::Unmute));
                now += RETRY_MS;
            }
            assert_eq!(run(&mut h, now, Outcome::Done), Some(Action::Unmute));
            (h, now)
        };
        // One retry: the play runs at once, still within a retry of its time.
        let (mut h, now) = picked(1);
        assert_eq!(run(&mut h, now, Outcome::Done), Some(Action::Play));
        // Two: too late, and the user may have pressed pause on stage meanwhile.
        let (mut h, now) = picked(2);
        assert_eq!(h.next(now), Step::Idle);
        assert_eq!(h.next(120_000), Step::Idle);
    }

    #[test]
    fn a_blip_does_not_bring_back_a_play_past_its_time() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Failed), Some(Action::Pause));
        assert_eq!(run(&mut h, 1_000, Outcome::Done), Some(Action::Mute));
        h.stage(Stage::Mine, 20_000);
        // The unmute fails for a minute, then the stage blips away and back.
        let mut now = 20_250;
        while now < 80_000 {
            assert_eq!(run(&mut h, now, Outcome::Failed), Some(Action::Unmute));
            now += RETRY_MS;
        }
        h.stage(Stage::Other, 80_000);
        h.stage(Stage::Mine, 80_500);
        assert_eq!(run(&mut h, 80_750, Outcome::Done), Some(Action::Unmute));
        assert_eq!(h.next(81_500), Step::Idle);
        assert_eq!(h.next(120_000), Step::Idle);
    }

    #[test]
    fn a_share_back_on_stage_after_a_blip_plays_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Nothing);
        h.stage(Stage::Mine, 10_000);
        assert_eq!(run(&mut h, 11_000, Outcome::Done), Some(Action::Play));
        // The user pauses on stage. The stage leaves for less than a second, through another
        // member or an empty stage, and comes back.
        h.stage(Stage::Other, 20_000);
        h.stage(Stage::Empty, 20_400);
        h.stage(Stage::Mine, 20_999);
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn only_the_pause_setting_plays_and_a_new_setting_drops_the_play() {
        let mute_only = Support {
            pause: false,
            mute: true,
        };
        for (policy, support) in [
            (Policy::Mute, BOTH),
            (Policy::Off, BOTH),
            (Policy::Pause, mute_only),
        ] {
            let mut h = Handoff::new(policy, support, 0);
            h.stage(Stage::Empty, 0);
            h.stage(Stage::Mine, 10_000);
            assert_eq!(h.next(60_000), Step::Idle, "{policy:?} {support:?}");
        }
        for policy in [Policy::Mute, Policy::Off] {
            let mut h = Handoff::new(Policy::Pause, BOTH, 0);
            h.stage(Stage::Empty, 0);
            h.stage(Stage::Mine, 10_000);
            h.set_policy(policy);
            h.set_policy(Policy::Pause);
            assert_eq!(h.next(60_000), Step::Idle, "{policy:?}");
        }
    }

    #[test]
    fn a_share_that_ends_before_the_play_plays_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 10_000);
        h.end();
        assert_eq!(h.next(11_000), Step::Finished);
    }

    #[test]
    fn a_play_runs_one_action_at_a_time_and_is_not_retried() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 10_000);
        assert_eq!(h.next(11_000), Step::Act(Action::Play));
        assert_eq!(h.next(11_000), Step::Idle);
        h.outcome(Outcome::Failed, 11_500);
        assert_eq!(h.next(60_000), Step::Idle);
    }

    fn at_a_boundary() -> Handoff {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.song_changed(true, 100_000);
        h
    }

    #[test]
    fn a_turn_that_passes_pauses_the_player_between_the_two_songs() {
        let mut h = at_a_boundary();
        assert_eq!(h.next(100_000), Step::Wait(100_000 + TAIL_MS));
        assert_eq!(h.next(100_149), Step::Wait(100_150));
        assert_eq!(
            run(&mut h, 100_150, Outcome::Done),
            Some(Action::PauseAtStart)
        );
        assert_eq!(h.held(), Held::Paused);
        h.stage(Stage::Other, 101_000);
        assert_eq!(h.next(101_000), Step::Wait(100_150 + CHECK_EVERY_MS));
        assert_eq!(run(&mut h, 102_150, Outcome::Done), Some(Action::Check));
        assert_eq!(
            h.next(130_000),
            Step::Act(Action::Check),
            "held while the stage is elsewhere, and never paused a second time"
        );
        h.outcome(Outcome::Done, 130_000);
        h.stage(Stage::Mine, 200_000);
        assert_eq!(h.next(200_000), Step::Wait(200_000 + RESTORE_ON_STAGE_MS));
        assert_eq!(run(&mut h, 200_250, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(300_000), Step::Idle);
    }

    #[test]
    fn a_player_the_user_resumes_after_the_boundary_pause_stays_resumed() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.stage(Stage::Other, 101_000);
        assert_eq!(run(&mut h, 102_150, Outcome::Nothing), Some(Action::Check));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(
            h.next(120_000),
            Step::Idle,
            "not paused again in this period"
        );
        h.song_changed(true, 121_000);
        assert_eq!(
            h.next(130_000),
            Step::Idle,
            "this period's silencing has run"
        );
    }

    #[test]
    fn a_player_the_user_resumes_on_stage_during_the_hold_is_forgotten() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        assert_eq!(
            h.next(101_000),
            Step::Wait(100_150 + CHECK_EVERY_MS),
            "a pause held on stage is checked too"
        );
        assert_eq!(run(&mut h, 102_150, Outcome::Nothing), Some(Action::Check));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(105_150), Step::Idle, "nothing comes back later");
        h.stage(Stage::Other, 110_000);
        assert_eq!(h.next(111_000), Step::Act(Action::Pause));
    }

    #[test]
    fn a_boundary_pause_waits_out_the_hold_on_stage_and_then_resumes() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        let back = 100_150 + BOUNDARY_HOLD_MS;
        assert_eq!(
            h.next(100_150 + RESTORE_ON_STAGE_MS),
            Step::Wait(100_150 + CHECK_EVERY_MS),
            "not the usual restore delay"
        );
        assert_eq!(run(&mut h, 102_150, Outcome::Done), Some(Action::Check));
        assert_eq!(run(&mut h, 104_150, Outcome::Done), Some(Action::Check));
        assert_eq!(h.next(104_151), Step::Wait(back));
        assert_eq!(run(&mut h, back, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(back + 60_000), Step::Idle);
    }

    #[test]
    fn a_boundary_pause_that_fails_to_resume_on_stage_is_tried_again() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        let back = 100_150 + BOUNDARY_HOLD_MS;
        run(&mut h, 102_150, Outcome::Done);
        run(&mut h, 104_150, Outcome::Done);
        assert_eq!(run(&mut h, back, Outcome::Failed), Some(Action::Resume));
        assert_eq!(h.held(), Held::Paused);
        assert_eq!(h.next(back + 1), Step::Wait(back + 1_000), "the check");
        assert_eq!(
            run(&mut h, back + 1_000, Outcome::Done),
            Some(Action::Check)
        );
        assert_eq!(h.next(back + 1_001), Step::Wait(back + RETRY_MS));
        assert_eq!(
            run(&mut h, back + RETRY_MS, Outcome::Done),
            Some(Action::Resume)
        );
        assert_eq!(h.held(), Held::Nothing);
    }

    #[test]
    fn the_next_turn_resumes_a_boundary_pause_as_always() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.stage(Stage::Other, 100_900);
        h.stage(Stage::Mine, 160_000);
        assert_eq!(h.next(160_000), Step::Wait(160_250));
        h.stage(Stage::Other, 160_100);
        h.stage(Stage::Mine, 160_200);
        assert_eq!(
            run(&mut h, 160_450, Outcome::Done),
            Some(Action::Resume),
            "250 ms after the share is back, not after the boundary hold"
        );
    }

    #[test]
    fn a_boundary_pause_that_finds_nothing_leaves_the_usual_rule() {
        for outcome in [Outcome::Nothing, Outcome::Failed] {
            let mut h = at_a_boundary();
            assert_eq!(
                run(&mut h, 100_150, outcome),
                Some(Action::PauseAtStart),
                "{outcome:?}"
            );
            assert_eq!(h.held(), Held::Nothing, "{outcome:?}");
            assert_eq!(h.next(100_160), Step::Idle, "{outcome:?}");
            h.stage(Stage::Other, 101_000);
            assert_eq!(h.next(101_000), Step::Wait(102_000), "{outcome:?}");
            assert_eq!(
                run(&mut h, 102_000, Outcome::Done),
                Some(Action::Pause),
                "the pause comes a second after the stage left: {outcome:?}"
            );
            assert_eq!(h.held(), Held::Paused);
        }
    }

    #[test]
    fn a_stage_elsewhere_with_the_debounce_pending_pauses_at_the_boundary() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.stage(Stage::Other, 100_000);
        h.song_changed(true, 100_300);
        assert_eq!(
            h.next(100_300),
            Step::Wait(100_300 + TAIL_MS),
            "before the debounce at 101,000"
        );
        assert_eq!(
            run(&mut h, 100_450, Outcome::Done),
            Some(Action::PauseAtStart)
        );
        assert_eq!(h.held(), Held::Paused);
        assert_eq!(h.next(101_000), Step::Wait(100_450 + CHECK_EVERY_MS));
        assert_eq!(h.next(110_000), Step::Act(Action::Check));
        h.outcome(Outcome::Done, 110_000);
        h.stage(Stage::Mine, 120_000);
        assert_eq!(run(&mut h, 120_250, Outcome::Done), Some(Action::Resume));
    }

    #[test]
    fn in_turns_a_stage_that_leaves_before_the_boundary_pause_runs_it_at_once() {
        let mut h = in_turns();
        h.song_changed(true, 100_000);
        assert_eq!(h.next(100_000), Step::Wait(100_000 + TAIL_MS));
        h.stage(Stage::Other, 100_050);
        assert_eq!(
            run(&mut h, 100_050, Outcome::Nothing),
            Some(Action::PauseAtStart),
            "the new song still goes back to its start"
        );
        assert_eq!(
            run(&mut h, 100_050, Outcome::Done),
            Some(Action::Pause),
            "a boundary pause that finds nothing leaves the usual one"
        );
    }

    #[test]
    fn a_stage_elsewhere_whose_silencing_ran_arms_no_boundary_pause() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(run(&mut h, 1_000, Outcome::Nothing), Some(Action::Pause));
        h.song_changed(true, 5_000);
        assert_eq!(h.next(5_150), Step::Idle);
        h.stage(Stage::Empty, 6_000);
        h.song_changed(true, 6_100);
        assert_eq!(h.next(6_250), Step::Idle, "an empty stage plays no turn");
    }

    #[test]
    fn a_song_that_does_not_pass_the_turn_changes_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.song_changed(false, 100_000);
        assert_eq!(h.next(100_000), Step::Idle);
        assert_eq!(h.next(200_000), Step::Idle);
        h.stage(Stage::Other, 300_000);
        h.song_changed(false, 300_100);
        assert_eq!(h.next(300_100), Step::Wait(301_000), "only the usual pause");
    }

    #[test]
    fn mute_off_and_a_platform_that_cannot_pause_take_no_boundary_pause() {
        let mute_only = Support {
            pause: false,
            mute: true,
        };
        for (policy, support) in [
            (Policy::Mute, BOTH),
            (Policy::Off, BOTH),
            (Policy::Pause, mute_only),
            (Policy::Pause, Support::default()),
        ] {
            let mut h = Handoff::new(policy, support, 0);
            h.stage(Stage::Mine, 0);
            h.song_changed(true, 100_000);
            assert_eq!(h.next(100_150), Step::Idle, "{policy:?} {support:?}");
            h.stage(Stage::Other, 100_200);
            h.song_changed(true, 100_300);
            assert!(
                !matches!(h.next(100_450), Step::Act(Action::PauseAtStart)),
                "{policy:?} {support:?}"
            );
        }
    }

    #[test]
    fn a_song_change_after_the_end_or_with_something_held_changes_nothing() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        h.end();
        h.song_changed(true, 100_000);
        assert_eq!(h.next(100_150), Step::Finished);

        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 5_000);
        h.song_changed(true, 5_100);
        assert_eq!(
            h.next(5_250),
            Step::Act(Action::Resume),
            "a pause is held already: its resume comes"
        );
    }

    #[test]
    fn a_second_song_change_moves_the_pause_to_its_own_boundary() {
        let mut h = at_a_boundary();
        h.song_changed(true, 100_100);
        assert_eq!(h.next(100_150), Step::Wait(100_250));
        h.song_changed(false, 100_200);
        assert_eq!(
            h.next(100_200),
            Step::Wait(100_250),
            "a change that passes nothing leaves the pause due"
        );
        assert_eq!(
            run(&mut h, 100_250, Outcome::Done),
            Some(Action::PauseAtStart)
        );
        assert_eq!(h.next(100_260), Step::Wait(102_250));
    }

    #[test]
    fn a_new_setting_the_end_or_a_stage_that_left_drop_the_boundary_pause() {
        let mut h = at_a_boundary();
        h.set_policy(Policy::Mute);
        h.set_policy(Policy::Pause);
        assert_eq!(h.next(100_150), Step::Idle, "a new setting");

        let mut h = at_a_boundary();
        h.end();
        assert_eq!(h.next(100_150), Step::Finished, "the end");

        let mut h = at_a_boundary();
        h.stage(Stage::Empty, 100_050);
        h.stage(Stage::Mine, 100_100);
        assert_eq!(h.next(100_150), Step::Idle, "an empty stage");

        let mut h = at_a_boundary();
        h.stage(Stage::Other, 100_050);
        assert_eq!(
            h.next(100_050),
            Step::Wait(100_150),
            "the stage left, and the silencing is still to come"
        );
        h.stage(Stage::Mine, 100_100);
        h.stage(Stage::Other, 100_120);
        h.outcome(Outcome::Done, 100_120);
        assert_eq!(
            run(&mut h, 100_150, Outcome::Nothing),
            Some(Action::PauseAtStart)
        );
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Pause));
        h.song_changed(true, 1_050);
        h.outcome(Outcome::Nothing, 1_100);
        assert_eq!(h.next(1_200), Step::Idle);
    }

    #[test]
    fn a_boundary_pause_that_a_slow_action_held_up_for_a_retry_is_dropped() {
        let mut h = at_a_boundary();
        assert_eq!(h.next(100_150 + RETRY_MS), Step::Act(Action::PauseAtStart));
        h.outcome(Outcome::Nothing, 100_150 + RETRY_MS);

        let mut h = at_a_boundary();
        assert_eq!(h.next(100_150 + RETRY_MS + 1), Step::Idle);
        assert_eq!(h.next(101_000), Step::Idle, "and not armed again");
    }

    #[test]
    fn a_pause_that_lands_after_a_boundary_was_armed_leaves_nothing_armed() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(1_000), Step::Act(Action::Pause));
        h.song_changed(true, 1_100);
        h.outcome(Outcome::Done, 1_300);
        h.stage(Stage::Mine, 1_310);
        assert_eq!(run(&mut h, 1_560, Outcome::Done), Some(Action::Resume));
        assert_eq!(
            h.next(1_600),
            Step::Idle,
            "the pause was held and let go: the boundary it covered is past"
        );
    }

    #[test]
    fn a_boundary_pause_takes_the_place_of_a_pick_that_would_play_the_player() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        h.song_changed(true, 5_200);
        assert_eq!(
            run(&mut h, 5_350, Outcome::Done),
            Some(Action::PauseAtStart)
        );
        assert_eq!(h.next(6_000), Step::Wait(7_350), "no play is left to run");
        assert_eq!(
            run(&mut h, 5_350 + BOUNDARY_HOLD_MS, Outcome::Done),
            Some(Action::Resume)
        );
        assert_eq!(h.next(60_000), Step::Idle);

        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        h.song_changed(true, 5_200);
        run(&mut h, 5_350, Outcome::Done);
        assert_eq!(run(&mut h, 7_350, Outcome::Nothing), Some(Action::Check));
        assert_eq!(h.next(7_400), Step::Idle);
    }

    #[test]
    fn a_boundary_pause_after_a_press_is_still_the_pause_of_its_period() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Mine, 0);
        assert_eq!(
            h.press(MediaAction::Next),
            Ok(Action::Press(MediaAction::Next))
        );
        h.outcome(Outcome::Done, 99_000);
        h.song_changed(true, 100_000);
        run(&mut h, 100_150, Outcome::Done);
        h.stage(Stage::Other, 101_000);
        assert_eq!(run(&mut h, 102_150, Outcome::Nothing), Some(Action::Check));
        assert_eq!(
            h.next(102_150),
            Step::Idle,
            "a player the user resumed is not paused again in this period"
        );
    }

    #[test]
    fn a_boundary_pause_that_finds_nothing_leaves_the_pick_to_play() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Empty, 0);
        h.stage(Stage::Mine, 5_000);
        h.song_changed(true, 5_200);
        assert_eq!(
            run(&mut h, 5_350, Outcome::Nothing),
            Some(Action::PauseAtStart)
        );
        assert_eq!(run(&mut h, 6_000, Outcome::Done), Some(Action::Play));
    }

    #[test]
    fn a_play_pause_press_during_the_boundary_hold_is_the_resume() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        assert_eq!(h.press(MediaAction::PlayPause), Ok(Action::Resume));
        h.outcome(Outcome::Done, 101_000);
        assert_eq!(h.held(), Held::Nothing);
        assert_eq!(h.next(101_000), Step::Idle, "no second resume");

        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        assert_eq!(
            h.press(MediaAction::Next),
            Ok(Action::Press(MediaAction::Next))
        );
        h.outcome(Outcome::Done, 100_500);
        assert_eq!(h.held(), Held::Paused, "a skip leaves the hold in place");
        assert_eq!(h.next(100_500), Step::Wait(102_150));
    }

    #[test]
    fn nothing_else_runs_while_the_boundary_pause_does() {
        let mut h = at_a_boundary();
        assert_eq!(h.next(100_150), Step::Act(Action::PauseAtStart));
        assert_eq!(h.next(100_150), Step::Idle);
        for a in MediaAction::ALL {
            assert_eq!(h.press(a), Err(MediaResult::TooFast));
        }
        h.outcome(Outcome::Done, 100_200);
        assert_eq!(h.held(), Held::Paused);
    }

    #[test]
    fn turning_it_off_or_ending_during_a_boundary_hold_restores_at_once() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.set_policy(Policy::Off);
        assert_eq!(run(&mut h, 100_300, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing);

        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.end();
        assert_eq!(run(&mut h, 100_300, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.next(100_300), Step::Finished);
    }

    #[test]
    fn an_empty_stage_after_a_boundary_pause_restores_after_three_seconds() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.stage(Stage::Empty, 101_000);
        assert_eq!(h.next(101_000), Step::Wait(101_000 + RESTORE_EMPTY_MS));
        assert_eq!(
            run(&mut h, 101_000 + RESTORE_EMPTY_MS, Outcome::Done),
            Some(Action::Resume)
        );
    }

    #[test]
    fn a_stage_that_leaves_and_returns_during_the_boundary_hold_is_the_usual_restore() {
        let mut h = at_a_boundary();
        run(&mut h, 100_150, Outcome::Done);
        h.stage(Stage::Other, 100_500);
        h.stage(Stage::Mine, 100_800);
        assert_eq!(h.next(100_800), Step::Wait(100_800 + RESTORE_ON_STAGE_MS));
    }

    fn the_room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            let name = format!("m{i}");
            join(&mut s, PeerId([i; 32]), name.into(), PeerAddr::default()).unwrap();
        }
        s
    }

    fn share_for(s: &mut RoomState, who: u8) {
        let info = SourceInfo {
            label: "x".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(s, MemberIdx(who), Intent::Publish(SourceId(0), info), 0).unwrap();
    }

    fn take_turns(s: &mut RoomState, blocks: &[(u8, u8)], slot: Slot) {
        let blocks = blocks
            .iter()
            .map(|&(member, slots)| Block {
                member: MemberIdx(member),
                slots,
            })
            .collect();
        let rule = TurnRule {
            sequence: Sequence {
                blocks,
                follows: None,
                each: 1,
                shuffle: false,
            },
            slot,
            long_song_ms: DEFAULT_LONG_SONG_MS,
        };
        apply(s, MemberIdx(0), Intent::SetTurns { rule, seed: 7 }, 0).unwrap();
    }

    #[test]
    fn the_turn_passes_when_the_next_member_is_ready_and_the_song_fills_the_block() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        share_for(&mut s, 1);
        take_turns(&mut s, &[(0, 1), (1, 1)], Slot::Song);
        assert_eq!(s.first_seat(), Some(key(0, 0)));
        assert!(passes_on(&s, key(0, 0)));
        assert_eq!(s.first_seat(), Some(key(0, 0)), "the room is left alone");
        assert!(
            passes_on(&s, key(1, 0)),
            "another member's stream holds the stage already"
        );
    }

    #[test]
    fn the_turn_stays_while_the_block_has_slots_left() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        share_for(&mut s, 1);
        take_turns(&mut s, &[(0, 2), (1, 1)], Slot::Song);
        assert!(!passes_on(&s, key(0, 0)));
    }

    #[test]
    fn the_turn_stays_when_nobody_else_is_ready() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        take_turns(&mut s, &[(0, 1), (1, 1)], Slot::Song);
        assert_eq!(s.first_seat(), Some(key(0, 0)));
        assert!(
            !passes_on(&s, key(0, 0)),
            "the next song is the share's own again"
        );

        let mut s = the_room(2);
        share_for(&mut s, 1);
        take_turns(&mut s, &[(0, 1), (1, 1)], Slot::Song);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        assert!(!passes_on(&s, key(1, 0)), "member 0 has nothing to play");
    }

    #[test]
    fn a_time_slot_turn_passes_only_once_it_waits_for_the_song() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        share_for(&mut s, 1);
        let slot = Slot::Time {
            ms: crate::wire::MIN_TURN_MS,
            cut: false,
        };
        take_turns(&mut s, &[(0, 1), (1, 1)], slot);
        tick(&mut s, 5_000);
        assert!(
            !passes_on(&s, key(0, 0)),
            "the time is not up: the song's end moves nothing"
        );
        tick(&mut s, crate::wire::MIN_TURN_MS);
        assert!(matches!(
            s.turns.as_ref().map(|t| t.phase),
            Some(Phase::Finishing { .. })
        ));
        assert_eq!(s.first_seat(), Some(key(0, 0)), "it waits for the song");
        assert!(passes_on(&s, key(0, 0)), "and the song's end passes it on");
    }

    #[test]
    fn a_room_that_takes_no_turns_passes_nothing() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        share_for(&mut s, 1);
        assert!(s.turns.is_none());
        assert_eq!(s.first_seat(), Some(key(0, 0)));
        assert!(!passes_on(&s, key(0, 0)));
        assert!(
            !passes_on(&s, key(1, 0)),
            "another stream holds the stage, but nobody moves it at a song's end"
        );
    }

    #[test]
    fn a_share_off_the_stage_hears_the_turn_pass_already_or_not_at_all() {
        let mut s = the_room(2);
        share_for(&mut s, 0);
        share_for(&mut s, 1);
        take_turns(&mut s, &[(0, 1), (1, 1)], Slot::Song);
        assert!(passes_on(&s, key(1, 0)), "member 0's stream plays to it");

        let mut s = the_room(2);
        take_turns(&mut s, &[(0, 1), (1, 1)], Slot::Song);
        assert_eq!(s.first_seat(), None, "nobody is ready");
        assert!(!passes_on(&s, key(0, 0)));
    }

    #[derive(Debug, Clone)]
    enum Input {
        Stage(u8),
        Policy(u8),
        Advance(u16),
        Outcome(u8),
        Song(bool),
        Turns(bool),
        End,
    }

    /// Ending and changing the setting are rare, as they are in use: either one restores at once,
    /// which would hide the timing rules. Most steps are near the debounce and restore delays.
    fn input() -> impl Strategy<Value = Input> {
        prop_oneof![
            6 => (0u8..3).prop_map(Input::Stage),
            2 => (0u8..3).prop_map(Input::Policy),
            6 => prop_oneof![0u16..400, 0u16..4_000, any::<u16>()].prop_map(Input::Advance),
            6 => (0u8..3).prop_map(Input::Outcome),
            4 => any::<bool>().prop_map(Input::Song),
            1 => any::<bool>().prop_map(Input::Turns),
            1 => Just(Input::End),
        ]
    }

    fn outcome_of(n: u8) -> Outcome {
        [Outcome::Done, Outcome::Nothing, Outcome::Failed][usize::from(n % 3)]
    }

    const STAGES: [Stage; 3] = [Stage::Mine, Stage::Other, Stage::Empty];
    const POLICIES: [Policy; 3] = [Policy::Pause, Policy::Mute, Policy::Off];

    /// How long the stage has to be elsewhere before the app may be silenced.
    fn silence_after(turns: bool) -> u64 {
        if turns { 0 } else { SILENCE_AFTER_MS }
    }

    /// The stage as the test set it, and when it last changed.
    struct Seen {
        turns: bool,
        stage: Stage,
        since: u64,
        support: Support,
        pending: Option<Action>,
        /// A stage was reported.
        known: bool,
        /// Since when the share is off the stage, after the first report.
        off_since: Option<u64>,
        /// The share moved onto the stage under Pause after a second off it, and nothing played
        /// since: one play is allowed.
        armed: bool,
        changed: Option<u64>,
        early: Option<u64>,
    }

    impl Seen {
        fn new(support: Support) -> Seen {
            Seen {
                turns: false,
                stage: Stage::Empty,
                since: 0,
                support,
                pending: None,
                known: false,
                off_since: None,
                armed: false,
                changed: None,
                early: None,
            }
        }

        fn stage(&mut self, h: &mut Handoff, stage: Stage, now: u64) {
            if !self.known && stage != Stage::Mine {
                self.off_since = Some(now);
            }
            self.known = true;
            if stage != self.stage {
                if stage == Stage::Mine {
                    let off_long = self.off_since.is_some_and(|t| now >= t + PICK_MS);
                    self.armed = off_long && h.policy == Policy::Pause && self.support.pause;
                    if !self.armed {
                        self.off_since = None;
                    }
                } else {
                    let live = self.armed && now <= self.since + PICK_MS + RETRY_MS;
                    if self.stage == Stage::Mine && !live {
                        self.off_since = Some(now);
                    }
                    self.armed = false;
                }
                self.stage = stage;
                self.since = now;
                self.early = None;
            }
            h.stage(stage, now);
        }

        fn turns(&mut self, h: &mut Handoff, turns: bool) {
            self.turns = turns;
            h.turns(turns);
        }

        fn song(&mut self, h: &mut Handoff, passes: bool, now: u64) {
            if passes {
                self.changed = Some(now);
            }
            h.song_changed(passes, now);
        }

        fn outcome(&mut self, h: &mut Handoff, outcome: Outcome, now: u64) {
            if self.pending == Some(Action::PauseAtStart) && outcome == Outcome::Done {
                self.armed = false;
                if self.stage == Stage::Mine {
                    self.early = Some(now);
                }
            }
            self.pending = None;
            h.outcome(outcome, now);
        }

        fn policy(&mut self, h: &mut Handoff, policy: Policy) {
            if policy != h.policy {
                self.armed = false;
            }
            h.set_policy(policy);
        }

        fn end(&mut self, h: &mut Handoff) {
            self.armed = false;
            h.end();
        }

        /// Asks `h` for its next step and checks it against the rules.
        fn next(&mut self, h: &mut Handoff, now: u64) -> Result<Step, TestCaseError> {
            let held = h.held();
            let at_once = h.ended || h.policy == Policy::Off || h.released;
            let step = h.next(now);
            match step {
                Step::Act(a) => {
                    prop_assert!(
                        self.pending.is_none(),
                        "{a:?} while {:?} runs",
                        self.pending
                    );
                    match a {
                        Action::Pause | Action::Mute => {
                            prop_assert_eq!(held, Held::Nothing);
                            prop_assert_eq!(self.stage, Stage::Other);
                            prop_assert!(
                                now >= self.since + silence_after(self.turns),
                                "{a:?} {} ms after the stage left",
                                now - self.since
                            );
                            prop_assert!(!h.ended);
                            prop_assert!(h.policy != Policy::Off);
                            let can = if a == Action::Pause {
                                self.support.pause
                            } else {
                                self.support.mute
                            };
                            prop_assert!(can, "{a:?} is not supported");
                        }
                        Action::Resume | Action::Unmute => {
                            let undoes = if a == Action::Resume {
                                Held::Paused
                            } else {
                                Held::Muted
                            };
                            prop_assert_eq!(held, undoes);
                            let (from, delay) = match (self.stage, self.early) {
                                _ if at_once => (self.since, 0),
                                (Stage::Mine, Some(paused)) => (paused, BOUNDARY_HOLD_MS),
                                (Stage::Mine, None) => (self.since, RESTORE_ON_STAGE_MS),
                                (Stage::Empty, _) => (self.since, RESTORE_EMPTY_MS),
                                (Stage::Other, _) => {
                                    return Err(TestCaseError::fail(format!(
                                        "{a:?} while the stage is elsewhere"
                                    )));
                                }
                            };
                            prop_assert!(
                                now >= from + delay,
                                "{a:?} {} ms after {:?}",
                                now - from,
                                self.stage
                            );
                        }
                        Action::PauseAtStart => {
                            prop_assert_eq!(held, Held::Nothing);
                            prop_assert_eq!(h.policy, Policy::Pause);
                            prop_assert!(self.support.pause);
                            prop_assert!(!h.ended);
                            prop_assert!(
                                self.stage == Stage::Mine
                                    || (self.stage == Stage::Other && !h.tried),
                                "a pause at a boundary with the stage {:?}",
                                self.stage
                            );
                            let changed =
                                self.changed.expect("a boundary pause with no song change");
                            let from = if self.turns && self.stage == Stage::Other {
                                changed
                            } else {
                                changed + TAIL_MS
                            };
                            prop_assert!(
                                now >= from && now <= changed + TAIL_MS + RETRY_MS,
                                "a boundary pause {} ms after the song changed",
                                now - changed
                            );
                        }
                        Action::Check => prop_assert!(held != Held::Nothing),
                        Action::Play => {
                            prop_assert!(self.armed, "a play with no pick");
                            prop_assert_eq!(held, Held::Nothing);
                            prop_assert_eq!(self.stage, Stage::Mine);
                            prop_assert!(
                                now >= self.since + PICK_MS
                                    && now <= self.since + PICK_MS + RETRY_MS,
                                "a play {} ms after the move",
                                now - self.since
                            );
                            prop_assert!(!h.ended);
                            prop_assert_eq!(h.policy, Policy::Pause);
                            prop_assert!(self.support.pause);
                            self.armed = false;
                        }
                        Action::Press(_) => {
                            return Err(TestCaseError::fail("next ran a press on its own"));
                        }
                    }
                    self.pending = Some(a);
                }
                Step::Wait(at) => {
                    prop_assert!(at > now);
                    let waits_to_silence = self.turns
                        && self.stage == Stage::Other
                        && h.held() == Held::Nothing
                        && !h.tried
                        && h.silence().is_some();
                    prop_assert!(!waits_to_silence, "a turn is over and the app plays on");
                }
                Step::Idle | Step::Finished => {}
            }
            Ok(step)
        }
    }

    proptest! {
        /// Whatever the stage, the setting and the platform do, it pauses or mutes only after the
        /// stage has been elsewhere for a second, or at once in a room that takes turns, with nothing held, and only as the platform
        /// allows. It undoes only what it holds, and not before the restore delay unless the share
        /// ended, the setting is Off or the user undid part of a mute. It plays at most once per
        /// pick, under Pause, with nothing held, one to three seconds after a move onto the stage
        /// that came a second or more after the share left it. It runs
        /// one action at a time. Then, once the share is heard again, turned off or ended, and the
        /// platform fails at most twice, it holds nothing.
        #[test]
        fn every_action_is_allowed_and_everything_comes_back(
            inputs in prop::collection::vec(input(), 0..200),
            pause in any::<bool>(),
            mute in any::<bool>(),
            first in 0usize..3,
            last in 0u8..3,
            failures in 0usize..3,
        ) {
            let support = Support { pause, mute };
            let mut h = Handoff::new(POLICIES[first], support, 0);
            let mut seen = Seen::new(support);
            let (mut now, mut ended) = (0u64, false);
            for i in inputs {
                match i {
                    Input::Stage(n) => seen.stage(&mut h, STAGES[usize::from(n)], now),
                    Input::Policy(n) => seen.policy(&mut h, POLICIES[usize::from(n)]),
                    Input::Advance(ms) => now += u64::from(ms),
                    Input::Outcome(n) => seen.outcome(&mut h, outcome_of(n), now),
                    Input::Song(passes) => seen.song(&mut h, passes, now),
                    Input::Turns(on) => seen.turns(&mut h, on),
                    Input::End => {
                        seen.end(&mut h);
                        ended = true;
                    }
                }
                seen.next(&mut h, now)?;
            }

            match last {
                0 => seen.stage(&mut h, Stage::Mine, now),
                1 => seen.policy(&mut h, Policy::Off),
                _ => {
                    seen.end(&mut h);
                    ended = true;
                }
            }
            let mut failures = failures;
            let mut report = || {
                if failures > 0 { failures -= 1; Outcome::Failed } else { Outcome::Done }
            };
            if seen.pending.is_some() {
                seen.outcome(&mut h, report(), now);
            }
            for _ in 0..30 {
                match seen.next(&mut h, now)? {
                    Step::Act(_) => seen.outcome(&mut h, report(), now),
                    Step::Wait(at) => now = at,
                    Step::Idle | Step::Finished => break,
                }
            }
            prop_assert_eq!(h.held(), Held::Nothing);
            let rest = if ended { Step::Finished } else { Step::Idle };
            prop_assert_eq!(h.next(now), rest);
        }
    }

    /// A player as the platform sees it, and what the hand-off paused of it.
    #[derive(Debug, Default)]
    struct Player {
        playing: bool,
        track: i64,
        /// The hand-off paused it and holds that pause, as the engine's `Holding` does.
        held_pause: bool,
    }

    impl Player {
        /// Runs `a` as the platform would, with no failures, and says how it went.
        fn run(&mut self, a: Action) -> Outcome {
            match a {
                Action::Pause | Action::PauseAtStart if self.playing => {
                    self.playing = false;
                    self.held_pause = true;
                    Outcome::Done
                }
                Action::Pause | Action::PauseAtStart => Outcome::Nothing,
                Action::Resume => {
                    let ours = std::mem::take(&mut self.held_pause);
                    if ours && !self.playing {
                        self.playing = true;
                        Outcome::Done
                    } else {
                        Outcome::Nothing
                    }
                }
                Action::Play if !self.playing => {
                    self.playing = true;
                    Outcome::Done
                }
                Action::Play => Outcome::Nothing,
                Action::Check if self.held_pause && !self.playing => Outcome::Done,
                Action::Check => {
                    self.held_pause = false;
                    Outcome::Nothing
                }
                Action::Press(MediaAction::PlayPause) => {
                    self.playing = !self.playing;
                    Outcome::Done
                }
                Action::Press(MediaAction::Next) => {
                    self.track += 1;
                    Outcome::Done
                }
                Action::Press(MediaAction::Previous) => {
                    self.track -= 1;
                    Outcome::Done
                }
                Action::Mute | Action::Unmute => unreachable!("this platform cannot mute"),
            }
        }
    }

    #[derive(Debug, Clone)]
    enum Room {
        Stage(u8),
        Policy(bool),
        Advance(u16),
        Press(u8),
        Song(bool),
        Turns(bool),
    }

    fn room_input() -> impl Strategy<Value = Room> {
        prop_oneof![
            4 => (0u8..3).prop_map(Room::Stage),
            1 => any::<bool>().prop_map(Room::Policy),
            6 => prop_oneof![0u16..300, 0u16..4_000].prop_map(Room::Advance),
            5 => (0u8..3).prop_map(Room::Press),
            3 => any::<bool>().prop_map(Room::Song),
            1 => any::<bool>().prop_map(Room::Turns),
        ]
    }

    proptest! {
        /// The room's presses and the hand-off share one player and never fight over it. A press
        /// runs exactly while the share holds the stage. Once the share has held the stage past
        /// the restore delay, the player plays exactly when the room last left it playing, or a
        /// pick played it since: a pause the room pressed is never resumed by the hand-off, a
        /// hand-off pause is always resumed, a Play/Pause pressed while that resume was due plays
        /// it once, and a pick's play never runs after a Play/Pause until the next pick. A pause at
        /// a song's boundary is the exception for BOUNDARY_HOLD_MS after it, while the share holds
        /// the stage. Once the stage has been elsewhere past the debounce under Pause, or at once
        /// in a room that takes turns, the player is paused.
        #[test]
        fn presses_and_the_hand_off_leave_the_player_as_the_room_left_it(
            inputs in prop::collection::vec(room_input(), 0..200),
        ) {
            let pause_only = Support { pause: true, mute: false };
            let mut h = Handoff::new(Policy::Pause, pause_only, 0);
            let mut player = Player { playing: true, ..Player::default() };
            let mut wanted = true;
            let (mut stage, mut since, mut now) = (Stage::Empty, 0u64, 0u64);
            let mut policy = Policy::Pause;
            let mut turns = false;
            // When the share last left the stage, and whether the room pressed Play/Pause since
            // the last pick: a move onto the stage after a second off it.
            let (mut left, mut room_said) = (Some(0u64), false);
            let mut early: Option<u64> = None;
            h.stage(stage, now);
            for i in inputs {
                match i {
                    Room::Stage(n) => {
                        let next = STAGES[usize::from(n)];
                        if next != stage {
                            if next == Stage::Mine && left.is_some_and(|t| now >= t + PICK_MS) {
                                room_said = false;
                            }
                            if stage == Stage::Mine {
                                left = Some(now);
                            }
                            stage = next;
                            since = now;
                            early = None;
                        }
                        h.stage(stage, now);
                    }
                    Room::Song(passes) => h.song_changed(passes, now),
                    Room::Turns(on) => {
                        turns = on;
                        h.turns(on);
                    }
                    Room::Policy(on) => {
                        policy = if on { Policy::Pause } else { Policy::Off };
                        h.set_policy(policy);
                    }
                    Room::Advance(ms) => now += u64::from(ms),
                    Room::Press(n) => {
                        let action = MediaAction::ALL[usize::from(n)];
                        match h.press(action) {
                            Ok(run) => {
                                prop_assert_eq!(stage, Stage::Mine, "a press ran off stage");
                                let outcome = player.run(run);
                                h.outcome(outcome, now);
                                if action == MediaAction::PlayPause {
                                    wanted = player.playing;
                                    room_said = true;
                                }
                            }
                            Err(why) => {
                                prop_assert!(stage != Stage::Mine, "refused on stage: {:?}", why);
                                prop_assert_eq!(why, MediaResult::NotOnStage);
                            }
                        }
                    }
                }
                // Everything due by now runs.
                for _ in 0..8 {
                    match h.next(now) {
                        Step::Act(a) => {
                            if a == Action::Play {
                                prop_assert!(!room_said, "a pick's play undid the room's Play/Pause");
                                wanted = true;
                            }
                            let outcome = player.run(a);
                            h.outcome(outcome, now);
                            if a == Action::PauseAtStart && outcome == Outcome::Done && stage == Stage::Mine {
                                early = Some(now);
                            }
                        }
                        Step::Wait(_) | Step::Idle | Step::Finished => break,
                    }
                }
                let at_a_boundary = early.is_some_and(|t| now < t + BOUNDARY_HOLD_MS)
                    && h.held() == Held::Paused;
                if stage == Stage::Mine && now >= since + RESTORE_ON_STAGE_MS {
                    if at_a_boundary {
                        prop_assert!(!player.playing, "a pause at a boundary, and it plays");
                    } else {
                        prop_assert_eq!(player.playing, wanted, "on stage, the room's word stands");
                        prop_assert_eq!(h.held(), Held::Nothing);
                    }
                }
                if stage == Stage::Other && policy == Policy::Pause && now >= since + silence_after(turns) {
                    prop_assert!(!player.playing, "off stage under Pause, still playing");
                }
            }
        }
    }
}
