//! Stage hand-off: pause or mute the app a member shares while another stream holds the stage, and
//! bring it back when the share is heard again.
//!
//! One [`Handoff`] runs per live share. The engine tells it where the stage is
//! ([`Handoff::stage`]), what the user picked ([`Handoff::set_policy`]), when the share ends
//! ([`Handoff::end`]) and how each action went ([`Handoff::outcome`]). [`Handoff::next`] says what
//! to do now, or when to ask again. It never acts on a player it did not pause or an app it did not
//! mute: it only undoes what it holds, and the platform checks before it resumes that the player is
//! still paused. No I/O: time enters as `now_ms`. See `docs/design/stage-handoff.md`.

use serde::{Deserialize, Serialize};

use crate::ids::StreamKey;

/// The stage must stay elsewhere this long before the app is silenced, so a stage that flips back
/// within a second never touches the player.
pub const SILENCE_AFTER_MS: u64 = 1_000;
/// The share must hold the stage this long before its app comes back.
pub const RESTORE_ON_STAGE_MS: u64 = 250;
/// An empty stage brings the app back only after this long. Between two queued tracks, or while a
/// new queue owner publishes, the stage is empty for a moment.
pub const RESTORE_EMPTY_MS: u64 = 3_000;
/// While something is held, check this often that it still is, so a player the user resumed by
/// hand is not resumed again later.
pub const CHECK_EVERY_MS: u64 = 2_000;
/// A failed unmute is tried again after this long. A muted app is the unsafe state.
pub const RETRY_MS: u64 = 2_000;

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
    /// `share` is the share's own stream. Its member is the local member.
    pub fn of(stage: Option<StreamKey>, share: StreamKey) -> Stage {
        match stage {
            Some(k) if k == share => Stage::Mine,
            Some(k) if k.audible_to(share.member) => Stage::Other,
            _ => Stage::Empty,
        }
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Pause: a playing player was paused. Mute: the app is muted. Resume, unmute: done. Check:
    /// what is held is still in place.
    Done,
    /// Nothing to change or undo. Pause: a player matched but none was playing. Resume and unmute:
    /// nothing was left to undo. Check: the user undid the change, or the player or app is gone.
    Nothing,
    /// The platform could not do it. After a failed pause, a mute may follow.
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
    /// The user undid part of a mute: unmute the rest.
    released: bool,
    pending: Option<Action>,
    check_at_ms: u64,
    retry_at_ms: u64,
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
            released: false,
            pending: None,
            check_at_ms: 0,
            retry_at_ms: 0,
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
        if stage == self.stage {
            return;
        }
        if stage == Stage::Other {
            // A new off-stage period: try again, whatever happened in the last one.
            self.tried = false;
            self.pause_failed = false;
        }
        self.stage = stage;
        self.since_ms = now_ms;
    }

    /// The user changed the setting. `Off` undoes what is held at once. Any other choice applies
    /// at once if the stage is elsewhere and nothing is held. A pause already held stays when the
    /// user switches to mute: it silences the app too, and keeps the song's place.
    pub fn set_policy(&mut self, policy: Policy, _now_ms: u64) {
        if policy == self.policy {
            return;
        }
        self.policy = policy;
        if self.held == Held::Nothing {
            self.tried = false;
            self.pause_failed = false;
        }
    }

    /// The share stopped, the member left the room or the app is closing: undo what is held now.
    pub fn end(&mut self) {
        self.ended = true;
    }

    pub fn next(&mut self, now_ms: u64) -> Step {
        if self.pending.is_some() {
            return Step::Idle;
        }
        if self.held != Held::Nothing {
            let restore = match self.held {
                Held::Paused => Action::Resume,
                _ => Action::Unmute,
            };
            let restore_at = if self.ended || self.released || self.policy == Policy::Off {
                Some(0)
            } else {
                match self.stage {
                    Stage::Other => None,
                    Stage::Mine => Some(self.since_ms.saturating_add(RESTORE_ON_STAGE_MS)),
                    Stage::Empty => Some(self.since_ms.saturating_add(RESTORE_EMPTY_MS)),
                }
            };
            return match restore_at.map(|at| at.max(self.retry_at_ms)) {
                Some(at) if now_ms >= at => self.act(restore),
                Some(at) => Step::Wait(at),
                None if now_ms >= self.check_at_ms => self.act(Action::Check),
                None => Step::Wait(self.check_at_ms),
            };
        }
        if self.ended {
            return Step::Finished;
        }
        if self.stage != Stage::Other || self.tried {
            return Step::Idle;
        }
        let Some(action) = self.silence() else {
            return Step::Idle;
        };
        let at = self.since_ms.saturating_add(SILENCE_AFTER_MS);
        if now_ms >= at {
            self.act(action)
        } else {
            Step::Wait(at)
        }
    }

    /// Reports how the action `next` asked for went. An outcome with no pending action is ignored.
    pub fn outcome(&mut self, outcome: Outcome, now_ms: u64) {
        let Some(action) = self.pending.take() else {
            return;
        };
        match (action, outcome) {
            (Action::Pause, Outcome::Done) => self.hold(Held::Paused, now_ms),
            (Action::Pause, Outcome::Failed)
                if self.policy == Policy::Pause && self.support.mute =>
            {
                self.pause_failed = true;
            }
            (Action::Mute, Outcome::Done) => self.hold(Held::Muted, now_ms),
            (Action::Pause | Action::Mute, _) => self.tried = true,
            // A failed resume leaves the player paused, which is safe, and a resume much later
            // would surprise the user. So it is not tried again.
            (Action::Resume, _) | (Action::Unmute, Outcome::Done | Outcome::Nothing) => {
                self.held = Held::Nothing;
                self.released = false;
            }
            (Action::Unmute, Outcome::Failed) => self.retry_at_ms = now_ms.saturating_add(RETRY_MS),
            (Action::Check, Outcome::Nothing) => match self.held {
                Held::Muted => self.released = true,
                _ => self.held = Held::Nothing,
            },
            (Action::Check, _) => self.check_at_ms = now_ms.saturating_add(CHECK_EVERY_MS),
        }
    }

    fn act(&mut self, action: Action) -> Step {
        self.pending = Some(action);
        Step::Act(action)
    }

    fn hold(&mut self, held: Held, now_ms: u64) {
        self.held = held;
        self.tried = true;
        self.check_at_ms = now_ms.saturating_add(CHECK_EVERY_MS);
        self.retry_at_ms = 0;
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
    use crate::ids::{MemberIdx, SourceId};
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
        assert_eq!(Stage::of(Some(mine), mine), Stage::Mine);
        assert_eq!(Stage::of(Some(key(0, 2)), mine), Stage::Other);
        assert_eq!(
            Stage::of(Some(key(1, SourceId::QUEUE.0)), mine),
            Stage::Other,
            "my queued track plays to me, so it clashes with my app"
        );
        assert_eq!(
            Stage::of(Some(key(1, 3)), mine),
            Stage::Empty,
            "my other share never plays to me"
        );
        assert_eq!(Stage::of(None, mine), Stage::Empty);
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
        assert_eq!(h.next(70_000), Step::Idle, "nothing to resume");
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
        h.set_policy(Policy::Off, 1_500);
        assert_eq!(run(&mut h, 1_500, Outcome::Done), Some(Action::Resume));
        assert_eq!(h.next(60_000), Step::Idle);
    }

    #[test]
    fn a_new_choice_applies_at_once_off_stage() {
        let mut h = Handoff::new(Policy::Off, BOTH, 0);
        h.stage(Stage::Other, 0);
        assert_eq!(h.next(30_000), Step::Idle);
        h.set_policy(Policy::Mute, 30_000);
        assert_eq!(h.next(30_000), Step::Act(Action::Mute));
    }

    #[test]
    fn a_held_pause_stays_when_the_user_switches_to_mute() {
        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.set_policy(Policy::Mute, 1_500);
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
        assert_eq!(h.next(61_000), Step::Idle, "nothing to resume");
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
    fn a_failed_unmute_is_retried_and_a_failed_resume_is_not() {
        let mut h = Handoff::new(Policy::Mute, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(run(&mut h, 5_250, Outcome::Failed), Some(Action::Unmute));
        assert_eq!(h.next(5_250), Step::Wait(5_250 + RETRY_MS));
        assert_eq!(run(&mut h, 7_250, Outcome::Failed), Some(Action::Unmute));
        assert_eq!(run(&mut h, 9_250, Outcome::Done), Some(Action::Unmute));
        assert_eq!(h.held(), Held::Nothing);

        let mut h = Handoff::new(Policy::Pause, BOTH, 0);
        h.stage(Stage::Other, 0);
        run(&mut h, 1_000, Outcome::Done);
        h.stage(Stage::Mine, 5_000);
        assert_eq!(run(&mut h, 5_250, Outcome::Failed), Some(Action::Resume));
        assert_eq!(h.held(), Held::Nothing, "the player stays paused");
        assert_eq!(h.next(60_000), Step::Idle);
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
    }

    #[derive(Debug, Clone)]
    enum Input {
        Stage(u8),
        Policy(u8),
        Advance(u16),
        Outcome(u8),
        End,
    }

    fn input() -> impl Strategy<Value = Input> {
        prop_oneof![
            (0u8..3).prop_map(Input::Stage),
            (0u8..3).prop_map(Input::Policy),
            any::<u16>().prop_map(Input::Advance),
            (0u8..3).prop_map(Input::Outcome),
            Just(Input::End),
        ]
    }

    fn outcome_of(n: u8) -> Outcome {
        [Outcome::Done, Outcome::Nothing, Outcome::Failed][usize::from(n % 3)]
    }

    proptest! {
        /// Whatever the stage, the setting and the platform do: it pauses or mutes only while the
        /// stage is elsewhere and nothing is held, resumes only a pause and unmutes only a mute it
        /// holds, runs one action at a time, and once the share ends and every restore succeeds
        /// it finishes.
        #[test]
        fn actions_respect_what_is_held(
            inputs in prop::collection::vec(input(), 0..200),
            pause in any::<bool>(),
            mute in any::<bool>(),
        ) {
            let support = Support { pause, mute };
            let mut h = Handoff::new(Policy::Pause, support, 0);
            let mut now = 0u64;
            let mut pending: Option<Action> = None;
            for i in inputs {
                match i {
                    Input::Stage(n) => {
                        h.stage([Stage::Mine, Stage::Other, Stage::Empty][usize::from(n)], now)
                    }
                    Input::Policy(n) => {
                        h.set_policy([Policy::Pause, Policy::Mute, Policy::Off][usize::from(n)], now)
                    }
                    Input::Advance(ms) => now += u64::from(ms),
                    Input::Outcome(n) => {
                        h.outcome(outcome_of(n), now);
                        pending = None;
                    }
                    Input::End => h.end(),
                }
                let held = h.held();
                match h.next(now) {
                    Step::Act(a) => {
                        prop_assert!(pending.is_none(), "{a:?} while {pending:?} runs");
                        match a {
                            Action::Pause | Action::Mute => {
                                prop_assert_eq!(held, Held::Nothing);
                                prop_assert_eq!(h.stage, Stage::Other);
                                prop_assert!(!h.ended);
                                prop_assert!(h.policy != Policy::Off);
                                let can = if a == Action::Pause { pause } else { mute };
                                prop_assert!(can, "{a:?} is not supported");
                            }
                            Action::Resume => prop_assert_eq!(held, Held::Paused),
                            Action::Unmute => prop_assert_eq!(held, Held::Muted),
                            Action::Check => prop_assert!(held != Held::Nothing),
                        }
                        pending = Some(a);
                    }
                    Step::Wait(at) => prop_assert!(at > now),
                    Step::Idle | Step::Finished => {}
                }
            }
            // Drain: report every action as done.
            if pending.take().is_some() {
                h.outcome(Outcome::Done, now);
            }
            h.end();
            for _ in 0..4 {
                match h.next(now) {
                    Step::Act(_) => h.outcome(Outcome::Done, now),
                    Step::Wait(at) => now = at,
                    Step::Finished => break,
                    Step::Idle => prop_assert!(false, "idle after end"),
                }
            }
            prop_assert_eq!(h.next(now), Step::Finished);
        }
    }
}
