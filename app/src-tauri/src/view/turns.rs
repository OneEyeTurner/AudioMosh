//! Round robin's turns as the UI sees them: the rule, the round bar's blocks and marks, who is on
//! stage and next, and the time left. See `app/src/lib/api.ts`.

use mosh_core::ids::MemberIdx;
use mosh_core::room::{RoomState, turn_share};
use mosh_core::turns::{
    self, Block, Phase, Played, Preset, Roster, Sequence, Slot, TurnRule, Turns,
};
use serde::{Deserialize, Serialize};

use super::KeyView;

/// What happened to one slot, as `turns::Mark`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MarkView {
    Ended,
    Skipped,
    Absent,
    Paused,
    Cut,
    Limit,
    Passed,
    Stopped,
    Dropped,
    Left,
}

impl From<turns::Mark> for MarkView {
    fn from(m: turns::Mark) -> Self {
        match m {
            turns::Mark::Ended => MarkView::Ended,
            turns::Mark::Skipped => MarkView::Skipped,
            turns::Mark::Absent => MarkView::Absent,
            turns::Mark::Paused => MarkView::Paused,
            turns::Mark::Cut => MarkView::Cut,
            turns::Mark::Limit => MarkView::Limit,
            turns::Mark::Passed => MarkView::Passed,
            turns::Mark::Stopped => MarkView::Stopped,
            turns::Mark::Dropped => MarkView::Dropped,
            turns::Mark::Left => MarkView::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockView {
    pub member: u8,
    pub slots: u8,
}

/// What a slot is: `{"kind":"song"}` or `{"kind":"time","ms":30000,"cut":false}`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SlotView {
    Song,
    Time { ms: u64, cut: bool },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PresetView {
    InTurn,
    Snake,
}

/// How the room plays its turns. The UI sends the same shape back in `setTurns`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub blocks: Vec<BlockView>,
    /// `Some` while the row follows the room as a preset fills it.
    pub follows: Option<PresetView>,
    pub each: u8,
    pub shuffle: bool,
    pub slot: SlotView,
    pub long_song_ms: u32,
}

impl From<&TurnRule> for RuleView {
    fn from(r: &TurnRule) -> Self {
        RuleView {
            blocks: r
                .sequence
                .blocks
                .iter()
                .map(|b| BlockView {
                    member: b.member.0,
                    slots: b.slots,
                })
                .collect(),
            follows: r.sequence.follows.map(|p| match p {
                Preset::InTurn => PresetView::InTurn,
                Preset::Snake => PresetView::Snake,
            }),
            each: r.sequence.each,
            shuffle: r.sequence.shuffle,
            slot: match r.slot {
                Slot::Song => SlotView::Song,
                Slot::Time { ms, cut } => SlotView::Time { ms, cut },
            },
            long_song_ms: r.long_song_ms,
        }
    }
}

impl From<RuleView> for TurnRule {
    fn from(r: RuleView) -> Self {
        TurnRule {
            sequence: Sequence {
                blocks: r
                    .blocks
                    .into_iter()
                    .map(|b| Block {
                        member: MemberIdx(b.member),
                        slots: b.slots,
                    })
                    .collect(),
                follows: r.follows.map(|f| match f {
                    PresetView::InTurn => Preset::InTurn,
                    PresetView::Snake => Preset::Snake,
                }),
                each: r.each,
                shuffle: r.shuffle,
            },
            slot: match r.slot {
                SlotView::Song => Slot::Song,
                SlotView::Time { ms, cut } => Slot::Time { ms, cut },
            },
            long_song_ms: r.long_song_ms,
        }
    }
}

/// One block as it plays: `member` is None once its member left.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlayedView {
    pub member: Option<u8>,
    pub slots: u8,
    pub marks: Vec<MarkView>,
}

impl From<&Played> for PlayedView {
    fn from(p: &Played) -> Self {
        PlayedView {
            member: p.member.map(|m| m.0),
            slots: p.slots,
            marks: p.marks.iter().copied().map(Into::into).collect(),
        }
    }
}

fn played(round: &[Played]) -> Vec<PlayedView> {
    round.iter().map(Into::into).collect()
}

/// Round robin's turns for the UI. See `app/src/lib/api.ts`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TurnsView {
    /// The rule this round plays.
    pub rule: RuleView,
    /// A saved change, which plays from the next round.
    pub next: Option<RuleView>,
    pub round: u32,
    /// This round in play order.
    pub now: Vec<PlayedView>,
    /// The block on stage, or about to be.
    pub at: u8,
    /// Up to 3 rounds before this one, oldest first.
    pub past: Vec<Vec<PlayedView>>,
    /// The room's members in join order: the first is "A", the second "B".
    pub order: Vec<u8>,
    pub on_stage: Option<u8>,
    /// The stream the next member plays, as the host's reducer picks it.
    pub next_key: Option<KeyView>,
    /// Slots of the block on stage that have a mark.
    pub marked: u8,
    pub slots_left: u8,
    pub phase: PhaseView,
    /// Time slots: the turn's whole length, for the time bar.
    pub turn_time_ms: Option<u64>,
    /// Time slots: the deadline less `now_ms`, on the clock the turns live on.
    pub time_left_ms: Option<u64>,
}

/// What the stage is doing: nobody in the sequence is ready, a turn plays, or (time slots) the
/// time is up and the turn waits for the song that plays.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PhaseView {
    Idle,
    Playing,
    Finishing,
}

/// `turns` as the UI sees them. `now_ms` is the clock they live on: the host's own on the host
/// (`RoomState::clock`), `mosh_engine::turns_clock_ms()` on a guest.
pub(super) fn turns_view(s: &RoomState, turns: &Turns, now_ms: u64) -> TurnsView {
    let roster: Vec<(MemberIdx, bool)> = mosh_core::room::roster(s);
    let roster: &Roster = &roster;
    let timed = match (turns.phase, turns.rule.slot) {
        (Phase::Timed { .. } | Phase::Finishing { .. }, Slot::Time { ms, .. }) => {
            let slots = turns
                .now
                .get(usize::from(turns.at))
                .map_or(0, |p| u64::from(p.slots));
            Some(slots * ms)
        }
        _ => None,
    };
    let time_left_ms = match turns.phase {
        Phase::Timed { .. } => turns.deadline_ms().map(|d| d.saturating_sub(now_ms)),
        Phase::Finishing { .. } => Some(0),
        _ => None,
    };
    TurnsView {
        rule: (&turns.rule).into(),
        next: turns.next.as_ref().map(Into::into),
        round: turns.round,
        now: played(&turns.now),
        at: turns.at,
        past: turns.past.iter().map(|r| played(r)).collect(),
        order: roster.iter().map(|&(m, _)| m.0).collect(),
        on_stage: turns.on_stage().map(|m| m.0),
        next_key: turns
            .next_up(roster)
            .and_then(|m| turn_share(s, m))
            .map(Into::into),
        marked: turns.marked(),
        slots_left: turns.slots_left(),
        phase: match turns.phase {
            Phase::Idle => PhaseView::Idle,
            Phase::Songs { .. } | Phase::Timed { .. } => PhaseView::Playing,
            Phase::Finishing { .. } => PhaseView::Finishing,
        },
        turn_time_ms: timed,
        time_left_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PeerId, SourceId, SourceKind, reject_text, room_view};
    use super::*;
    use mosh_core::ids::PeerAddr;
    use mosh_core::room::{Intent, Reject, SourceInfo, apply, join};

    /// A host and two guests: the host shares nothing, guest 1 shares source 3, guest 2 nothing.
    fn turns_room(rule: TurnRule) -> (RoomState, MemberIdx, MemberIdx) {
        turns_room_at(rule, mosh_engine::turns_clock_ms())
    }

    /// As [`turns_room`], with the host's last intent at `at_ms` on the turns clock.
    fn turns_room_at(rule: TurnRule, at_ms: u64) -> (RoomState, MemberIdx, MemberIdx) {
        let mut s = RoomState::default();
        let host = join(&mut s, PeerId([0xab; 32]), "h".into(), PeerAddr::default()).unwrap();
        let a = join(&mut s, PeerId([1; 32]), "a".into(), PeerAddr::default()).unwrap();
        let info = SourceInfo {
            label: "tone".into(),
            kind: SourceKind::Device,
            remote: Default::default(),
        };
        apply(&mut s, a, Intent::Publish(SourceId(3), info), 0).unwrap();
        apply(&mut s, host, Intent::SetTurns { rule, seed: 7 }, at_ms).unwrap();
        (s, host, a)
    }

    fn rule(slot: Slot) -> TurnRule {
        TurnRule {
            sequence: Sequence::preset(Preset::InTurn, &[MemberIdx(0), MemberIdx(1)], 2, false),
            slot,
            long_song_ms: 600_000,
        }
    }

    #[test]
    fn round_robin_carries_its_turns_in_the_documented_shape() {
        let (s, host, a) = turns_room(rule(Slot::Song));
        let v = serde_json::to_value(room_view(&s, host)).unwrap();
        let t = &v["turns"];
        assert_eq!(
            t["rule"],
            serde_json::json!({
                "blocks": [{"member": 0, "slots": 2}, {"member": 1, "slots": 2}],
                "follows": "inTurn",
                "each": 2,
                "shuffle": false,
                "slot": {"kind": "song"},
                "longSongMs": 600_000,
            })
        );
        assert_eq!(t["next"], serde_json::Value::Null);
        assert_eq!((t["round"].as_u64(), t["at"].as_u64()), (Some(1), Some(1)));
        assert_eq!(t["order"], serde_json::json!([0, 1]));
        assert_eq!(
            t["now"][0],
            serde_json::json!({"member": 0, "slots": 2, "marks": ["absent", "absent"]})
        );
        assert_eq!(
            t["now"][1],
            serde_json::json!({"member": 1, "slots": 2, "marks": []})
        );
        assert_eq!(
            (t["onStage"].as_u64(), t["nextKey"].clone()),
            (Some(1), serde_json::json!({"member": 1, "source": 3}))
        );
        assert_eq!(
            (t["marked"].as_u64(), t["slotsLeft"].as_u64()),
            (Some(0), Some(2))
        );
        assert_eq!(t["phase"], "playing");
        assert_eq!(
            (&t["turnTimeMs"], &t["timeLeftMs"]),
            (&serde_json::Value::Null, &serde_json::Value::Null)
        );
        assert_eq!(room_view(&s, a).turns, room_view(&s, host).turns);
    }

    /// The view at `now_ms` on the turns clock.
    fn view_at(s: &RoomState, now_ms: u64) -> TurnsView {
        turns_view(s, s.turns.as_ref().unwrap(), now_ms)
    }

    #[test]
    fn time_slots_give_the_turn_length_and_the_time_left() {
        let (mut s, _, _) = turns_room(rule(Slot::Time {
            ms: 30_000,
            cut: false,
        }));
        let since = s.turns.as_ref().unwrap().since_ms().unwrap();
        let t = view_at(&s, since);
        assert_eq!(
            (t.turn_time_ms, t.time_left_ms),
            (Some(60_000), Some(60_000))
        );
        mosh_core::room::tick(&mut s, since + 21_000);
        let t = view_at(&s, since + 21_000);
        assert_eq!(
            (t.turn_time_ms, t.time_left_ms, t.phase),
            (Some(60_000), Some(39_000), PhaseView::Playing)
        );
        mosh_core::room::tick(&mut s, since + 70_000);
        let t = view_at(&s, since + 70_000);
        assert_eq!(
            (t.phase, t.time_left_ms),
            (PhaseView::Finishing, Some(0)),
            "the time is up, the song finishes"
        );
    }

    #[test]
    fn a_view_built_later_counts_from_the_clock_at_that_time() {
        // The host's state last changed 10 s ago, as when a page reloads or a link is queued.
        let ago = mosh_engine::turns_clock_ms() - 10_000;
        let (s, host, _) = turns_room_at(
            rule(Slot::Time {
                ms: 30_000,
                cut: false,
            }),
            ago,
        );
        let left = room_view(&s, host).turns.unwrap().time_left_ms.unwrap();
        assert!((49_000..=50_000).contains(&left), "{left}");
    }

    #[test]
    fn a_guest_counts_the_time_left_on_the_clock_the_turns_landed_on() {
        let (host_state, _, a) = turns_room(rule(Slot::Time {
            ms: 30_000,
            cut: false,
        }));
        let since = host_state.turns.as_ref().unwrap().since_ms().unwrap();
        let sent = host_state.turns_at(since + 10_000).unwrap();
        assert_eq!(sent.ran_ms, 10_000);
        let mut guest = host_state.clone();
        guest.turns = None;
        mosh_core::room::accept_turns(&mut guest, Some(sent), mosh_engine::turns_clock_ms());
        let left = room_view(&guest, a).turns.unwrap().time_left_ms.unwrap();
        assert!((49_000..=50_000).contains(&left), "{left}");
    }

    #[test]
    fn a_rule_goes_to_the_room_and_back() {
        let r = rule(Slot::Time {
            ms: 45_000,
            cut: true,
        });
        let view = RuleView::from(&r);
        assert_eq!(TurnRule::from(view.clone()), r);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(serde_json::from_value::<RuleView>(json).unwrap(), view);
        let custom = TurnRule {
            sequence: Sequence {
                blocks: vec![Block {
                    member: MemberIdx(1),
                    slots: 3,
                }],
                follows: None,
                each: 1,
                shuffle: true,
            },
            slot: Slot::Song,
            long_song_ms: 300_000,
        };
        assert_eq!(TurnRule::from(RuleView::from(&custom)), custom);
        assert_eq!(RuleView::from(&custom).follows, None);
    }

    #[test]
    fn marks_are_named_in_camel_case() {
        let all = [
            (turns::Mark::Ended, "ended"),
            (turns::Mark::Skipped, "skipped"),
            (turns::Mark::Absent, "absent"),
            (turns::Mark::Paused, "paused"),
            (turns::Mark::Cut, "cut"),
            (turns::Mark::Limit, "limit"),
            (turns::Mark::Passed, "passed"),
            (turns::Mark::Stopped, "stopped"),
            (turns::Mark::Dropped, "dropped"),
            (turns::Mark::Left, "left"),
        ];
        for (m, name) in all {
            assert_eq!(serde_json::to_value(MarkView::from(m)).unwrap(), name);
        }
    }

    #[test]
    fn a_rule_that_does_not_fit_the_room_says_so() {
        let mut bad = RuleView::from(&rule(Slot::Song));
        bad.each = 10;
        assert!(TurnRule::from(bad).check(&[MemberIdx(0)]).is_err());
        assert_eq!(
            reject_text(&Reject::BadTurns),
            "Those turns do not fit the room."
        );
    }
}
