//! The host's pace on its guests' mode changes, so that two members do not switch the room back
//! and forth.

use super::*;

/// After a member other than the host changes the mode, how long every such member waits for the
/// next change.
pub const MODE_PACE_MS: u64 = 5_000;

/// One room's wait. The host holds it beside the state and never sends it, so a new host starts
/// with none. Time is the caller's `now_ms`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModePace {
    /// Guests wait until then.
    until_ms: u64,
}

impl ModePace {
    /// [`apply`], holding back a guest's switch of the mode that comes too soon after the last
    /// one a guest made: a `SetMode`, or a `SetTurns` that enters round robin. A `SetTurns` in
    /// round robin only changes the rule, from the next round, so it neither waits nor starts the
    /// wait. A locked mode is refused as locked, not as too soon. Only an ask that changed the
    /// room starts the wait, and the host is never held back.
    pub fn apply(
        &mut self,
        state: &mut RoomState,
        from: MemberIdx,
        intent: Intent,
        now_ms: u64,
    ) -> Result<(), Reject> {
        let switches = match intent {
            Intent::SetMode(_) => true,
            Intent::SetTurns { .. } => state.turns.is_none(),
            _ => false,
        };
        let paced = from != state.host && switches;
        let epoch = state.epoch;
        if paced {
            may_set_mode(state, from)?;
            if now_ms < self.until_ms {
                return Err(Reject::ModeTooSoon);
            }
        }
        apply(state, from, intent, now_ms)?;
        if paced && state.epoch != epoch {
            self.until_ms = now_ms.saturating_add(MODE_PACE_MS);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::{go, room, rr};

    fn ask(
        pace: &mut ModePace,
        s: &mut RoomState,
        who: u8,
        kind: ModeKind,
        now_ms: u64,
    ) -> Result<(), Reject> {
        pace.apply(s, MemberIdx(who), Intent::SetMode(kind), now_ms)
    }

    #[test]
    fn a_guests_change_holds_every_guest_back_for_the_wait() {
        let mut s = room(3);
        let mut pace = ModePace::default();
        assert_eq!(ask(&mut pace, &mut s, 1, ModeKind::Queue, 100), Ok(()));
        let turns = Intent::SetTurns {
            rule: TurnRule::in_turn(Slot::Song, &[MemberIdx(0)]),
            seed: 1,
        };
        let before = s.clone();
        for who in [1, 2] {
            let soon = 100 + MODE_PACE_MS - 1;
            assert_eq!(
                ask(&mut pace, &mut s, who, ModeKind::Elected, soon),
                Err(Reject::ModeTooSoon),
                "{who}"
            );
            assert_eq!(
                pace.apply(&mut s, MemberIdx(who), turns.clone(), soon),
                Err(Reject::ModeTooSoon),
                "{who}"
            );
        }
        assert_eq!(s, before);
        // The refusals above did not restart the wait.
        let due = 100 + MODE_PACE_MS;
        assert_eq!(pace.apply(&mut s, MemberIdx(2), turns, due), Ok(()));
        assert_eq!(
            ask(&mut pace, &mut s, 1, ModeKind::Open, due + 1),
            Err(Reject::ModeTooSoon),
            "a change of turns starts the wait too"
        );
    }

    #[test]
    fn the_host_neither_waits_nor_starts_the_wait() {
        let mut s = room(2);
        let mut pace = ModePace::default();
        assert_eq!(ask(&mut pace, &mut s, 0, ModeKind::Queue, 0), Ok(()));
        assert_eq!(ask(&mut pace, &mut s, 1, ModeKind::Elected, 1), Ok(()));
        for (t, kind) in [(2, ModeKind::Multi), (3, ModeKind::Open)] {
            assert_eq!(ask(&mut pace, &mut s, 0, kind, t), Ok(()), "{kind:?}");
        }
    }

    #[test]
    fn a_refused_change_does_not_start_the_wait() {
        let mut s = room(2);
        let mut pace = ModePace::default();
        let short = ModeKind::RoundRobin { turn_ms: 1 };
        assert_eq!(ask(&mut pace, &mut s, 1, short, 0), Err(Reject::BadTurn));
        go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
        assert_eq!(ask(&mut pace, &mut s, 1, rr(), 1), Err(Reject::ModeLocked));
        go(&mut s, 0, Intent::SetModeLock(false)).unwrap();
        assert_eq!(ask(&mut pace, &mut s, 1, rr(), 2), Ok(()));
        go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
        assert_eq!(
            ask(&mut pace, &mut s, 1, ModeKind::Open, 3),
            Err(Reject::ModeLocked),
            "the lock is the reason to give, even inside the wait"
        );
    }

    #[test]
    fn an_ask_that_changes_nothing_does_not_start_the_wait() {
        let mut s = room(3);
        let mut pace = ModePace::default();
        assert_eq!(ask(&mut pace, &mut s, 1, ModeKind::Open, 0), Ok(()));
        assert_eq!(ask(&mut pace, &mut s, 2, ModeKind::Queue, 1), Ok(()));
    }

    #[test]
    fn a_new_rule_in_round_robin_neither_waits_nor_starts_the_wait() {
        let mut s = room(3);
        let mut pace = ModePace::default();
        let rule = |slot| Intent::SetTurns {
            rule: TurnRule::in_turn(slot, &[MemberIdx(0), MemberIdx(1), MemberIdx(2)]),
            seed: 1,
        };
        assert_eq!(
            pace.apply(&mut s, MemberIdx(1), rule(Slot::Song), 0),
            Ok(())
        );
        let timed = Slot::Time {
            ms: MIN_TURN_MS,
            cut: true,
        };
        assert_eq!(pace.apply(&mut s, MemberIdx(1), rule(timed), 1), Ok(()));
        assert_eq!(
            ask(&mut pace, &mut s, 2, ModeKind::Open, MODE_PACE_MS - 1),
            Err(Reject::ModeTooSoon),
            "entering round robin at 0 started the wait, and the new rule at 1 did not move it"
        );
        assert_eq!(
            ask(&mut pace, &mut s, 2, ModeKind::Open, MODE_PACE_MS),
            Ok(())
        );
    }

    #[test]
    fn the_pace_holds_back_only_mode_changes() {
        let mut s = room(2);
        let mut pace = ModePace::default();
        assert_eq!(ask(&mut pace, &mut s, 1, ModeKind::Queue, 0), Ok(()));
        let song = Intent::Enqueue {
            title: "a".into(),
            duration_ms: None,
        };
        assert_eq!(pace.apply(&mut s, MemberIdx(1), song, 1), Ok(()));
    }
}
