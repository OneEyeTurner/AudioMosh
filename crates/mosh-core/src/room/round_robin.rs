//! Round robin in the room: the glue between [`Turns`] and the room's reducer. The room feeds the
//! turns its events (`step`), picks the stage from the member on turn (`round_robin_stage`), and
//! carries the host's turns to a guest (`accept_turns`, `keep_turns_of`). `mosh_core::turns` holds
//! the rules; see "Round robin turns" in `ARCHITECTURE.md`.

use super::*;

/// `Mode::RoundRobin` as 0.4.0 reads the turn on stage: its time limit and its deadline on the
/// host's clock, which are `u64::MAX` while the stage is idle.
pub(super) fn mode_of(turns: &Turns) -> Mode {
    let (turn_ms, next_at_ms) = match (turns.turn_ms(), turns.deadline_ms()) {
        (Some(limit), Some(at)) => (limit, at),
        _ => (idle_turn_ms(&turns.rule), u64::MAX),
    };
    Mode::RoundRobin {
        turn_ms: turn_ms.clamp(MIN_TURN_MS, MAX_TURN_MS),
        next_at_ms,
    }
}

/// The time limit a turn would have: a song slot's long-song limit, or a time slot's time.
pub(super) fn idle_turn_ms(rule: &TurnRule) -> u64 {
    match rule.slot {
        Slot::Song => u64::from(rule.long_song_ms),
        Slot::Time { ms, .. } => ms,
    }
}

/// Makes `turns` and `mode` agree: turns follow round robin and no other mode, and the mode's
/// numbers follow the turns. [`repair`] ends with it. A state whose round robin has none, which a
/// 0.4.0 host sends, plays In turn with time slots of its `turn_ms`: [`promote`], the one way such
/// a state becomes a host's, converts it first.
pub(super) fn ensure_turns(s: &mut RoomState) {
    match (s.mode, s.turns.take()) {
        (Mode::RoundRobin { .. }, Some(turns)) => set_mode(s, Next::RoundRobin(turns)),
        (Mode::RoundRobin { turn_ms, .. }, None) => {
            let slot = Slot::Time {
                ms: turn_ms.clamp(MIN_TURN_MS, MAX_TURN_MS),
                cut: true,
            };
            let rule = TurnRule::in_turn(slot, &member_ids(s));
            let turns = Turns::new(rule, 0, &roster(s), s.clock.0);
            set_mode(s, Next::RoundRobin(Box::new(turns)));
        }
        (_, _) => {}
    }
}

/// Plays `rule`: outside round robin it starts round robin, and in round robin it plays from the
/// next round.
pub(super) fn play_rule(s: &mut RoomState, rule: TurnRule, seed: u64) {
    if s.turns.is_some() {
        step(s, Event::Save { rule, seed });
    } else {
        let turns = Turns::new(rule, seed, &roster(s), s.clock.0);
        set_mode(s, Next::RoundRobin(Box::new(turns)));
    }
}

/// The room as turns need it: every member in join order, and whether each can take a turn: is
/// connected, and has a queued song or a live share.
pub fn roster(s: &RoomState) -> Vec<(MemberIdx, bool)> {
    let mut order: Vec<(&MemberIdx, &Member)> = s.members.iter().collect();
    order.sort_by_key(|&(&i, m)| (m.joined, i));
    order
        .into_iter()
        .map(|(&i, m)| (i, !m.is_away() && turn_share(s, i).is_some()))
        .collect()
}

/// What `member` plays on their turn: their queue while it has songs, else their first live
/// share. A member on `audiomosh/20` has no queue to play: its queue task publishes nothing here.
pub fn turn_share(s: &RoomState, member: MemberIdx) -> Option<StreamKey> {
    if queue_plays(s, member) {
        return Some(StreamKey {
            member,
            source: SourceId::QUEUE,
        });
    }
    live_share(s, member)
}

/// Whether `member`'s queue can be their turn: it has songs, and its player can play them in round
/// robin.
fn queue_plays(s: &RoomState, member: MemberIdx) -> bool {
    let legacy = s.members.get(&member).is_some_and(|m| m.legacy_queue);
    s.has_queued(member) && !legacy
}

/// `member`'s lowest live share: their lowest published stream that is not the queue's.
pub(super) fn live_share(s: &RoomState, member: MemberIdx) -> Option<StreamKey> {
    let source = s
        .members
        .get(&member)?
        .sources
        .keys()
        .copied()
        .find(|id| *id != SourceId::QUEUE)?;
    Some(StreamKey { member, source })
}

/// Round robin's stage: what the member on turn plays. A song in flight is not cut short: the
/// stream already on stage holds it while it plays, a queue while it has a song and a live share
/// while it is published. A new turn, or a song that ended, picks again: the queue first.
pub(super) fn round_robin_stage(s: &RoomState) -> Option<StreamKey> {
    let member = s.turns.as_ref()?.on_stage()?;
    let plays = |k: &StreamKey| {
        k.member == member
            && if k.source == SourceId::QUEUE {
                queue_plays(s, member)
            } else {
                s.is_published(*k)
            }
    };
    s.stage.filter(plays).or_else(|| turn_share(s, member))
}

/// Gives the turns `event` and moves the stage with them: a turn that moved, or a song that
/// ended, picks the stream on stage again. The turns run on the clock of the last call that
/// carried one. A member on turn with nothing left to play passes at once. Without turns, in any
/// other mode, nothing happens.
pub(super) fn step(s: &mut RoomState, event: Event) -> Step {
    let Some(mut turns) = s.turns.take() else {
        return Step::default();
    };
    let now_ms = s.clock.0;
    let roster = roster(s);
    let song_over = matches!(event, Event::SongOver(_));
    let mut out = turns.step(event, &roster, now_ms);
    // Each pass ends a turn and starts one for a member who can play, so this ends at once.
    for _ in 0..=MAX_SEQUENCE_SLOTS {
        if turns.on_stage().is_none_or(|m| turn_share(s, m).is_some()) {
            break;
        }
        let more = turns.step(Event::Empty, &roster, now_ms);
        out.moved |= more.moved;
    }
    s.turns = Some(turns);
    if out.moved || song_over {
        s.stage = None;
    }
    out
}

/// The host's engine says the song on stage is over: `key` is a live share whose song watch saw
/// it end, change or run past the long-song limit. It acts only when `key` is the stage in round
/// robin, and returns whether anything changed. A queue's songs end through the room's own
/// intents (`TrackEnded`, `Skip`, `RemoveQueued`), and the watch says only the limit of one, which
/// plays the song out as `TrackEnded` does.
pub fn song_over(state: &mut RoomState, key: StreamKey, how: Over, now_ms: u64) -> bool {
    on_stage(state, key, Event::SongOver(how), now_ms)
}

/// The host's engine says the player of the share on stage stayed paused for `STALL_MS`. It acts
/// only when `key` is the stage in round robin, and returns whether anything changed.
pub fn stalled(state: &mut RoomState, key: StreamKey, now_ms: u64) -> bool {
    on_stage(state, key, Event::Stalled, now_ms)
}

fn on_stage(state: &mut RoomState, key: StreamKey, event: Event, now_ms: u64) -> bool {
    let before = state.epoch;
    let _ = transact(state, |s| {
        s.clock = Clock(now_ms);
        if s.turns.is_some() && s.stage == Some(key) {
            // A queued song that reached the long-song limit counts as played, as when it ends:
            // the queue moves on, and a repeat plays again in the next turn.
            if key.source == SourceId::QUEUE
                && event == Event::SongOver(Over::Limit)
                && let Some(id) = s.current_track().map(|e| e.id)
                && let Some(at) = s.queue.iter().position(|e| e.id == id)
            {
                played_out(&mut s.queue, at);
            }
            step(s, event);
            repair(s);
        }
        Ok(())
    });
    state.epoch != before
}

/// A guest takes the turns the host sent, stamped on arrival with its own clock `now_ms`. They
/// are kept only in round robin, and only if they name members the guest's state holds: a message
/// that does not fit is dropped, and the return value says so. `None` clears them.
pub fn accept_turns(state: &mut RoomState, turns: Option<TurnsAt>, now_ms: u64) -> bool {
    let Some(turns) = turns else {
        state.turns = None;
        return true;
    };
    let fits =
        matches!(state.mode, Mode::RoundRobin { .. }) && turns.check(&member_ids(state)).is_ok();
    if fits {
        state.turns = Some(Box::new(turns.land(now_ms)));
    }
    fits
}

impl RoomState {
    /// The turns as the host sends them to a member at `now_ms`, or `None` outside round robin.
    pub fn turns_at(&self, now_ms: u64) -> Option<TurnsAt> {
        self.turns.as_ref().map(|t| TurnsAt::new(t, now_ms))
    }

    /// A state read off the wire holds no turns. A guest keeps those it has while this state is
    /// round robin too: members this state lacks have left (as when the host hands off, and its
    /// own member goes), so each gets `Left` in the kept turns, as [`remove`] does on the host.
    /// The host sends new turns when they change. `now_ms` is the guest's clock.
    pub fn keep_turns_of(&mut self, old: &RoomState, now_ms: u64) {
        if !matches!(self.mode, Mode::RoundRobin { .. }) || self.turns.is_some() {
            return;
        }
        let Some(mut turns) = old.turns.as_deref().cloned() else {
            return;
        };
        let roster = roster(self);
        for gone in old.members.keys().filter(|i| !self.members.contains_key(i)) {
            turns.step(Event::Left(*gone), &roster, now_ms);
        }
        if turns.check(&member_ids(self)).is_ok() {
            self.turns = Some(Box::new(turns));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room::tests::*;
    use crate::turns::{Block, DEFAULT_LONG_SONG_MS, Mark, Phase, Preset, Sequence};

    /// A Custom row of `(member, slots)` blocks, one song per slot.
    fn row(blocks: &[(u8, u8)]) -> TurnRule {
        TurnRule {
            sequence: Sequence {
                blocks: blocks
                    .iter()
                    .map(|&(m, slots)| Block {
                        member: MemberIdx(m),
                        slots,
                    })
                    .collect(),
                follows: None,
                each: 1,
                shuffle: false,
            },
            slot: Slot::Song,
            long_song_ms: DEFAULT_LONG_SONG_MS,
        }
    }
    fn play(s: &mut RoomState, rule: TurnRule) {
        go(s, 0, Intent::SetTurns { rule, seed: 7 }).unwrap();
    }
    fn turns(s: &RoomState) -> &Turns {
        s.turns.as_ref().expect("round robin has turns")
    }
    /// The marks of this round's blocks, in play order.
    fn marks(s: &RoomState) -> Vec<Vec<Mark>> {
        turns(s).now.iter().map(|p| p.marks.clone()).collect()
    }
    fn queue_of(m: u8) -> StreamKey {
        key(m, SourceId::QUEUE.0)
    }
    /// Member `who` joins again on a connection that speaks `audiomosh/20`.
    fn legacy(s: &mut RoomState, who: u8) {
        let name = format!("m{who}");
        join_as(s, peer(who), name.into(), PeerAddr::default(), true).unwrap();
    }
    /// The owner of the song on stage plays it to its end.
    fn end_song(s: &mut RoomState) {
        let e = s.current_track().cloned().expect("a song is on stage");
        go(s, e.owner.0, ended(e.id, e.played)).unwrap();
    }
    fn title_on_stage(s: &RoomState) -> Option<String> {
        s.current_track().map(|e| e.title.clone())
    }

    #[test]
    fn a_round_robin_of_queues_follows_the_songs() {
        use Mark::Ended;
        let mut s = room(2);
        for t in ["a1", "a2", "a3"] {
            enqueue(&mut s, 0, t);
        }
        for t in ["b1", "b2"] {
            enqueue(&mut s, 1, t);
        }
        // A plays 2 songs, then B plays 1.
        play(&mut s, row(&[(0, 2), (1, 1)]));
        assert!(matches!(s.mode, Mode::RoundRobin { .. }));
        assert_eq!(s.stage, Some(queue_of(0)));
        assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));

        end_song(&mut s);
        assert_eq!(marks(&s), [vec![Ended], vec![]]);
        assert_eq!(s.stage, Some(queue_of(0)), "A has a slot left");
        assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));

        end_song(&mut s);
        assert_eq!(marks(&s), [vec![Ended, Ended], vec![]]);
        assert_eq!(s.stage, Some(queue_of(1)), "A's block is over");
        assert_eq!(title_on_stage(&s).as_deref(), Some("b1"));

        // B's one song ends the round, and the next round starts with A's next song.
        end_song(&mut s);
        let t = turns(&s);
        assert_eq!(t.round, 2);
        assert_eq!(
            t.past[0]
                .iter()
                .map(|p| p.marks.clone())
                .collect::<Vec<_>>(),
            [vec![Ended, Ended], vec![Ended]]
        );
        assert_eq!(s.stage, Some(queue_of(0)));
        assert_eq!(title_on_stage(&s).as_deref(), Some("a3"));
        assert_eq!(
            (
                s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count(),
                s.queue.len()
            ),
            (1, 2),
            "only the songs that have not played are left"
        );
    }

    #[test]
    fn a_repeating_song_counts_each_play() {
        use Mark::Ended;
        let mut s = room(2);
        let a = enqueue(&mut s, 0, "a");
        enqueue(&mut s, 1, "b");
        set_repeat(&mut s, 0, a, Repeat::Times(1)).unwrap();
        play(&mut s, row(&[(0, 2), (1, 1)]));
        assert_eq!(title_on_stage(&s).as_deref(), Some("a"));
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended]);
        assert_eq!(
            s.stage,
            Some(queue_of(0)),
            "the repeat plays in the same turn"
        );
        assert_eq!(s.current_track().map(|e| (e.id, e.played)), Some((a, 1)));
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended, Ended]);
        assert_eq!(s.stage, Some(queue_of(1)));

        // A loop fills every slot of the block, and the next round starts it over.
        let mut s = room(2);
        let a = enqueue(&mut s, 0, "a");
        set_repeat(&mut s, 0, a, Repeat::Loop).unwrap();
        play(&mut s, row(&[(0, 2)]));
        end_song(&mut s);
        end_song(&mut s);
        assert_eq!(turns(&s).round, 2);
        assert_eq!(s.stage, Some(queue_of(0)));
        assert!(marks(&s)[0].is_empty());
    }

    #[test]
    fn skip_ends_the_song_on_stage_and_remove_does_too() {
        use Mark::Skipped;
        let mut s = room(3);
        for (who, t) in [(0, "a1"), (0, "a2"), (1, "b1"), (2, "c1")] {
            enqueue(&mut s, who, t);
        }
        play(&mut s, row(&[(0, 2), (1, 1), (2, 1)]));
        let on = s.current_track().unwrap().id;
        // A skip of a song that is not on stage changes nothing.
        let before = s.clone();
        go(&mut s, 1, Intent::Skip(on + 99)).unwrap();
        assert_eq!(s, before);
        // Anyone may skip the song on stage.
        go(&mut s, 2, Intent::Skip(on)).unwrap();
        assert_eq!(marks(&s)[0], [Skipped]);
        assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));
        assert!(!s.queue.iter().any(|e| e.id == on), "the song is gone");

        // The host removing the song on stage skips it too.
        let on = s.current_track().unwrap().id;
        go(&mut s, 0, Intent::RemoveQueued(on)).unwrap();
        assert_eq!(marks(&s)[0], [Skipped, Skipped]);
        assert_eq!(s.stage, Some(queue_of(1)));
        // A song waiting behind the one on stage leaves without a mark.
        let b2 = enqueue(&mut s, 1, "b2");
        go(&mut s, 1, Intent::RemoveQueued(b2)).unwrap();
        assert_eq!(marks(&s)[1], Vec::<Mark>::new());

        // Its owner removing the song on stage, with nothing else to play, passes the turn.
        let on = s.current_track().unwrap().id;
        go(&mut s, 1, Intent::RemoveQueued(on)).unwrap();
        assert_eq!(marks(&s)[1], [Skipped]);
        assert_eq!(s.stage, Some(queue_of(2)));
        let on = s.current_track().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(on)).unwrap();
        let t = turns(&s);
        assert_eq!(t.round, 2, "the round is over");
        assert_eq!(t.past[0][2].marks, [Skipped]);
        assert_eq!(s.stage, None, "nobody has a song left");
        assert!(matches!(t.phase, Phase::Idle));
    }

    #[test]
    fn pass_is_for_the_member_on_turn_and_the_host() {
        let mut s = room(3);
        for who in 0..3 {
            enqueue(&mut s, who, "x");
        }
        assert_eq!(
            go(&mut s, 0, Intent::PassTurn),
            Err(Reject::WrongMode),
            "outside round robin"
        );
        go(&mut s, 0, Intent::SetMode(ModeKind::Elected)).unwrap();
        assert_eq!(go(&mut s, 1, Intent::PassTurn), Err(Reject::WrongMode));
        play(&mut s, row(&[(1, 2), (2, 1), (0, 1)]));
        assert_eq!(s.stage, Some(queue_of(1)));
        let before = s.clone();
        assert_eq!(go(&mut s, 2, Intent::PassTurn), Err(Reject::NotYours));
        assert_eq!(s, before, "a refusal changes nothing");
        // The member on turn passes: both their slots are marked passed.
        go(&mut s, 1, Intent::PassTurn).unwrap();
        assert_eq!(marks(&s)[0], [Mark::Passed, Mark::Passed]);
        assert_eq!(s.stage, Some(queue_of(2)));
        // The host passes a turn that is not theirs.
        go(&mut s, 0, Intent::PassTurn).unwrap();
        assert_eq!(marks(&s)[1], [Mark::Passed]);
        assert_eq!(s.stage, Some(queue_of(0)));
        // A song that Pass stopped stays first in its owner's queue.
        assert_eq!(
            s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count(),
            1
        );
    }

    #[test]
    fn a_queue_that_runs_out_hands_the_block_to_the_live_share() {
        use Mark::{Absent, Ended};
        let mut s = room(3);
        mode(&mut s, ModeKind::Elected);
        publish(&mut s, 0, 1);
        publish(&mut s, 1, 0);
        enqueue(&mut s, 0, "a1");
        enqueue(&mut s, 1, "b1");
        play(&mut s, row(&[(0, 3), (1, 2), (2, 1)]));
        assert_eq!(s.stage, Some(queue_of(0)), "the queue plays first");
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended]);
        assert_eq!(s.stage, Some(key(0, 1)), "then A's live share");
        assert_eq!(s.current_track(), None);
        // A queues another song during the turn: it plays once this song is over.
        enqueue(&mut s, 0, "a2");
        assert_eq!(
            s.stage,
            Some(key(0, 1)),
            "the song in flight is not cut short"
        );
        assert!(song_over(&mut s, key(0, 1), Over::Ended, 10));
        assert_eq!(marks(&s)[0], [Ended, Ended]);
        assert_eq!(s.stage, Some(queue_of(0)), "the new song, in the same turn");
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended, Ended, Ended]);
        assert_eq!(s.stage, Some(queue_of(1)));

        // B has a song and a live share. Their second slot plays the share.
        end_song(&mut s);
        assert_eq!(s.stage, Some(key(1, 0)));
        assert!(song_over(&mut s, key(1, 0), Over::Ended, 20));
        // C has neither: the turn passes at once, marked as skipped.
        let t = turns(&s);
        assert_eq!(t.round, 2);
        assert_eq!(t.past[0][2].marks, [Absent]);
    }

    #[test]
    fn a_member_with_nothing_left_to_play_passes_at_once() {
        use Mark::{Absent, Ended};
        let mut s = room(2);
        enqueue(&mut s, 0, "a1");
        enqueue(&mut s, 1, "b1");
        play(&mut s, row(&[(0, 3), (1, 1)]));
        end_song(&mut s);
        let t = turns(&s);
        assert_eq!(t.past.len(), 0);
        assert_eq!(
            t.now[0].marks,
            [Ended, Absent, Absent],
            "A has no more songs and no share"
        );
        assert_eq!(s.stage, Some(queue_of(1)), "B is on stage at once");
    }

    #[test]
    fn a_live_shares_turn_moves_only_through_the_engine() {
        use Mark::{Ended, Paused};
        let mut s = room(3);
        publish(&mut s, 0, 1);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        play(&mut s, row(&[(0, 2), (1, 1), (2, 1)]));
        assert_eq!(s.stage, Some(key(0, 1)));
        // Time passing, and a song that ends elsewhere, do not move it.
        let before = s.clone();
        assert!(!tick(&mut s, 60_000));
        assert!(
            !song_over(&mut s, key(1, 0), Over::Ended, 60_000),
            "not the stage"
        );
        assert!(!stalled(&mut s, key(1, 0), 60_000));
        assert!(!song_over(&mut s, key(0, 9), Over::Ended, 60_000));
        assert_eq!(s, before);
        // A queue's songs end through the room, not through the engine.
        assert!(!song_over(&mut s, queue_of(0), Over::Ended, 60_000));
        // The engine sees a song end: one slot done, the turn goes on.
        assert!(song_over(&mut s, key(0, 1), Over::Ended, 61_000));
        assert_eq!(marks(&s)[0], [Ended]);
        assert_eq!(s.stage, Some(key(0, 1)));
        // The player stayed paused: the turn passes.
        assert!(stalled(&mut s, key(0, 1), 100_000));
        assert_eq!(marks(&s)[0], [Ended, Paused]);
        assert_eq!(s.stage, Some(key(1, 0)));
        // A song that ran past the limit ends the block.
        assert!(song_over(&mut s, key(1, 0), Over::Limit, 200_000));
        assert_eq!(marks(&s)[1], [Mark::Limit]);
        assert_eq!(s.stage, Some(key(2, 0)));
        // Outside round robin the engine's word changes nothing.
        mode(&mut s, ModeKind::Open);
        let before = s.clone();
        let stage = s.stage.unwrap();
        assert!(!song_over(&mut s, stage, Over::Ended, 300_000));
        assert_eq!(s, before);
    }

    #[test]
    fn a_queue_on_stage_ends_its_block_at_the_limit() {
        use Mark::Limit;
        let mut s = room(2);
        enqueue(&mut s, 0, "a1");
        enqueue(&mut s, 0, "a2");
        enqueue(&mut s, 1, "b1");
        play(&mut s, row(&[(0, 2), (1, 1)]));
        assert_eq!(s.stage, Some(queue_of(0)));
        // A song that has played to the limit ends the block, and the song with it.
        assert!(song_over(&mut s, queue_of(0), Over::Limit, 600_000));
        assert_eq!(marks(&s)[0], [Limit, Limit]);
        assert_eq!(s.stage, Some(queue_of(1)));
        assert_eq!(title_on_stage(&s).as_deref(), Some("b1"));
    }

    #[test]
    fn a_queued_song_that_reaches_the_limit_counts_as_played() {
        let mut s = room(2);
        let a = enqueue(&mut s, 0, "a1");
        enqueue(&mut s, 0, "a2");
        enqueue(&mut s, 1, "b1");
        set_repeat(&mut s, 0, a, Repeat::Times(1)).unwrap();
        play(&mut s, row(&[(0, 1), (1, 1)]));
        assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));
        assert!(song_over(&mut s, queue_of(0), Over::Limit, 600_000));
        // The song counted as played, and its repeat is the next play.
        assert_eq!(s.stage, Some(queue_of(1)));
        let a_queue: Vec<_> = s
            .queue
            .iter()
            .filter(|e| e.owner == MemberIdx(0))
            .map(|e| (e.title.as_str(), e.played))
            .collect();
        assert_eq!(a_queue, [("a1", 1), ("a2", 0)]);
        // Its last play is gone for good, so A's turn after plays what follows.
        end_song(&mut s);
        assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));
        assert!(song_over(&mut s, queue_of(0), Over::Limit, 1_200_000));
        assert_eq!(
            s.queue
                .iter()
                .filter(|e| e.owner == MemberIdx(0))
                .map(|e| e.title.as_str())
                .collect::<Vec<_>>(),
            ["a2"]
        );
    }

    #[test]
    fn the_share_on_stage_stopping_ends_the_turn() {
        let mut s = room(3);
        publish(&mut s, 0, 1);
        publish(&mut s, 0, 2);
        publish(&mut s, 1, 0);
        play(&mut s, row(&[(0, 2), (1, 1)]));
        assert_eq!(s.stage, Some(key(0, 1)));
        // A share that is not on stage stopping changes nothing.
        go(&mut s, 0, Intent::Unpublish(SourceId(2))).unwrap();
        assert_eq!(s.stage, Some(key(0, 1)));
        assert!(marks(&s)[0].is_empty());
        go(&mut s, 0, Intent::Unpublish(SourceId(1))).unwrap();
        assert_eq!(marks(&s)[0], [Mark::Stopped, Mark::Stopped]);
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn a_member_who_leaves_ends_their_turn_and_their_blocks() {
        let mut s = room(3);
        for who in 0..3 {
            publish(&mut s, who, 0);
        }
        go(
            &mut s,
            0,
            Intent::SetTurns {
                rule: row(&[(0, 1), (1, 2), (2, 1), (1, 1)]),
                seed: 1,
            },
        )
        .unwrap();
        assert_eq!(s.stage, Some(key(0, 0)));
        assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
        assert_eq!(s.stage, Some(key(1, 0)));
        leave(&mut s, MemberIdx(1));
        let t = turns(&s);
        assert_eq!(t.now[1].member, None, "the leaver's block has no member");
        assert_eq!(t.now[1].marks, [Mark::Left, Mark::Left]);
        assert_eq!(t.now[3].member, None);
        assert_eq!(s.stage, Some(key(2, 0)), "the next block starts at once");
        assert!(
            t.rule
                .sequence
                .blocks
                .iter()
                .all(|b| b.member != MemberIdx(1))
        );
    }

    #[test]
    fn a_dropped_connection_ends_the_turn_as_dropped() {
        let mut s = room(3);
        for who in 0..3 {
            publish(&mut s, who, 0);
        }
        play(&mut s, row(&[(1, 2), (2, 1), (1, 1)]));
        assert_eq!(s.stage, Some(key(1, 0)));
        // A member who is not on turn dropping moves nothing, but their block is skipped.
        away(&mut s, MemberIdx(2), 5_000);
        assert_eq!(s.stage, Some(key(1, 0)));
        let old = s.epoch;
        away(&mut s, MemberIdx(1), 5_000);
        assert_eq!(s.epoch, old + 1);
        let last = &turns(&s).past[0];
        assert_eq!(last[0].marks, [Mark::Dropped, Mark::Dropped]);
        assert_eq!(last[1].marks, [Mark::Absent], "C is away, so skipped");
        assert_eq!(last[2].marks, [Mark::Absent], "and so is B's other block");
        assert_eq!(s.stage, None, "nobody in the row is here");
        // A member back from away plays: the next round starts at once.
        join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(turns(&s).round, 2);
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn a_member_who_joins_gets_a_block_at_the_end_of_a_custom_row() {
        let mut s = room(2);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        play(&mut s, row(&[(0, 1), (1, 1)]));
        join(&mut s, peer(5), "new".into(), PeerAddr::default()).unwrap();
        let t = turns(&s);
        assert_eq!(
            t.rule.sequence.blocks.last().map(|b| (b.member, b.slots)),
            Some((MemberIdx(2), 1))
        );
        assert_eq!(t.now.last().and_then(|p| p.member), Some(MemberIdx(2)));
        // They play when they share: their block is reached after the others'.
        publish(&mut s, 2, 0);
        assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
        assert!(song_over(&mut s, key(1, 0), Over::Ended, 2));
        assert_eq!(s.stage, Some(key(2, 0)));
    }

    #[test]
    fn a_preset_follows_the_room_as_friends_join() {
        let mut s = room(2);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        let rule = TurnRule {
            sequence: Sequence::preset(Preset::Snake, &[MemberIdx(0), MemberIdx(1)], 1, false),
            ..row(&[(0, 1)])
        };
        play(&mut s, rule);
        let order = |s: &RoomState| {
            turns(s)
                .now
                .iter()
                .map(|p| p.member.unwrap().0)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&s), [0, 1, 1, 0]);
        join(&mut s, peer(5), "new".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            order(&s),
            [0, 1, 1, 0, 2],
            "a block at the end of this round"
        );
        // The next round is rebuilt from the room: both halves of the snake.
        for k in [key(0, 0), key(1, 0), key(1, 0), key(0, 0)] {
            assert!(song_over(&mut s, k, Over::Ended, 1));
        }
        assert_eq!(turns(&s).round, 2);
        assert_eq!(order(&s), [0, 1, 2, 2, 1, 0]);
    }

    #[test]
    fn only_the_host_sets_turns_and_they_must_fit_the_room() {
        let mut s = room(3);
        let before = s.clone();
        let set = |rule| Intent::SetTurns { rule, seed: 1 };
        assert_eq!(go(&mut s, 1, set(row(&[(0, 1)]))), Err(Reject::NotHost));
        assert_eq!(s, before);
        // A member who is not in the room, a block of 0 slots or of 10, too many slots, an
        // empty row, and a time or long-song limit out of range.
        let mut bad = vec![
            row(&[(0, 1), (7, 1)]),
            row(&[(0, 0)]),
            row(&[(0, 10)]),
            row(&[]),
        ];
        bad.push(row(&[(0, 9); 8]));
        let mut r = row(&[(0, 1)]);
        r.slot = Slot::Time {
            ms: MIN_TURN_MS - 1,
            cut: true,
        };
        bad.push(r);
        let mut r = row(&[(0, 1)]);
        r.long_song_ms = crate::turns::MAX_LONG_SONG_MS + 1;
        bad.push(r);
        for rule in bad {
            assert_eq!(
                go(&mut s, 0, set(rule.clone())),
                Err(Reject::BadTurns),
                "{rule:?}"
            );
            assert_eq!(s, before);
        }
        // A member who left while the host edited: the rule names a stale index.
        leave(&mut s, MemberIdx(2));
        assert_eq!(
            go(&mut s, 0, set(row(&[(0, 1), (2, 1)]))),
            Err(Reject::BadTurns)
        );
        assert_eq!(go(&mut s, 0, set(row(&[(0, 1), (1, 1)]))), Ok(()));
    }

    #[test]
    fn set_turns_outside_round_robin_enters_it() {
        for from in [ModeKind::Open, ModeKind::Elected, ModeKind::Queue] {
            let mut s = room(2);
            publish(&mut s, 1, 0);
            mode(&mut s, from);
            go(
                &mut s,
                0,
                Intent::SetTurns {
                    rule: row(&[(1, 2), (0, 1)]),
                    seed: 9,
                },
            )
            .unwrap();
            assert!(matches!(s.mode, Mode::RoundRobin { .. }), "{from:?}");
            assert_eq!(turns(&s).seed, 9);
            assert_eq!(s.stage, Some(key(1, 0)), "{from:?}");
            assert_eq!(s.fallback, None);
        }
    }

    #[test]
    fn set_turns_in_round_robin_plays_from_the_next_round() {
        use Mark::Ended;
        let mut s = room(3);
        for who in 0..3 {
            enqueue(&mut s, who, "x");
            enqueue(&mut s, who, "y");
        }
        play(&mut s, row(&[(0, 1), (1, 1)]));
        end_song(&mut s);
        let saved = row(&[(2, 1), (1, 2)]);
        go(
            &mut s,
            0,
            Intent::SetTurns {
                rule: saved.clone(),
                seed: 5,
            },
        )
        .unwrap();
        let t = turns(&s);
        assert_eq!(t.next.as_ref(), Some(&saved));
        assert_eq!((t.seed, t.round), (5, 1));
        assert_eq!(
            marks(&s),
            [vec![Ended], vec![]],
            "the round on stage keeps its marks"
        );
        assert_eq!(s.stage, Some(queue_of(1)), "and its order");
        end_song(&mut s);
        let t = turns(&s);
        assert_eq!(t.round, 2);
        assert_eq!(t.rule, saved);
        assert_eq!(s.stage, Some(queue_of(2)), "the saved row plays now");
        assert_eq!(t.now.iter().map(|p| p.slots).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn set_mode_round_robin_gives_todays_timed_turns() {
        let mut s = room(4);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        publish(&mut s, 3, 0);
        apply(&mut s, MemberIdx(0), Intent::SetMode(rr()), 1_000).unwrap();
        let want = TurnRule::in_turn(
            Slot::Time { ms: T, cut: true },
            &(0..4).map(MemberIdx).collect::<Vec<_>>(),
        );
        assert_eq!(turns(&s).rule, want);
        assert_eq!(s.stage, Some(key(1, 0)));
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 11_000
            }
        );
        assert!(!tick(&mut s, 10_999));
        assert!(tick(&mut s, 11_000));
        assert_eq!(s.stage, Some(key(2, 0)));
        assert_eq!(marks(&s)[1], [Mark::Cut], "the time was up");
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
        // A saved length plays from the next round.
        apply(
            &mut s,
            MemberIdx(0),
            Intent::SetMode(ModeKind::RoundRobin { turn_ms: 2 * T }),
            12_000,
        )
        .unwrap();
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
        assert!(tick(&mut s, 21_000));
        assert!(tick(&mut s, 31_000));
        assert_eq!(turns(&s).round, 2);
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: 2 * T,
                next_at_ms: 51_000
            }
        );
    }

    #[test]
    fn a_new_host_keeps_the_turns_and_restarts_the_clock() {
        let mut s = room(3);
        for who in 0..3 {
            enqueue(&mut s, who, "x");
            enqueue(&mut s, who, "y");
        }
        go(
            &mut s,
            0,
            Intent::SetTurns {
                rule: row(&[(0, 2), (1, 2), (2, 1)]),
                seed: 3,
            },
        )
        .unwrap();
        end_song(&mut s);
        end_song(&mut s);
        let kept = turns(&s).clone();
        assert_eq!(s.stage, Some(queue_of(1)));
        move_host(&mut s, MemberIdx(1)).unwrap();
        let t = turns(&s);
        assert_eq!(t.now[0].member, None, "the old host left its blocks");
        promote(&mut s, MemberIdx(1), 40_000, 70_000).unwrap();
        let t = turns(&s);
        assert_eq!(t.round, kept.round);
        assert_eq!(t.seed, 3);
        assert_eq!(t.since_ms(), Some(40_000), "the clock restarted");
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: DEFAULT_LONG_SONG_MS as u64 * 2,
                next_at_ms: 40_000 + DEFAULT_LONG_SONG_MS as u64 * 2
            }
        );
    }

    #[test]
    fn a_state_from_a_0_4_0_host_gets_in_turn_time_slots() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        // What a 0.4.0 host sends: round robin, no turns, a deadline on its own clock.
        s.mode = Mode::RoundRobin {
            turn_ms: 20_000,
            next_at_ms: 777,
        };
        s.stage = Some(key(2, 0));
        move_host(&mut s, MemberIdx(1)).unwrap();
        promote(&mut s, MemberIdx(1), 1_000, 31_000).unwrap();
        let t = turns(&s);
        let slot = Slot::Time {
            ms: 20_000,
            cut: true,
        };
        assert_eq!(t.rule.slot, slot);
        assert_eq!(t.rule.sequence.follows, Some(Preset::InTurn));
        assert_eq!(t.rule.sequence.each, 1);
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: 20_000,
                next_at_ms: 21_000
            }
        );
        assert_eq!(
            s.stage,
            Some(key(1, 0)),
            "the new host's own turn: the others are away"
        );
    }

    #[test]
    fn a_queue_that_does_not_start_passes_the_turn() {
        let mut s = room(3);
        enqueue(&mut s, 1, "b");
        publish(&mut s, 2, 0);
        let at = |s: &mut RoomState, who, i| apply(s, MemberIdx(who), i, 100).unwrap();
        at(
            &mut s,
            0,
            Intent::SetTurns {
                rule: row(&[(1, 1), (2, 1)]),
                seed: 0,
            },
        );
        // B's queue holds the stage before B publishes its source, and the host waits.
        let wait = StartWait::after_move(&s, Some(MemberIdx(0)), None, 100).unwrap();
        assert_eq!(wait.key, queue_of(1));
        assert_eq!(
            check_start(&mut s, wait, 100 + START_WAIT_MS - 1),
            Start::Waits
        );
        assert_eq!(s.stage, Some(queue_of(1)));
        // B never starts it: the turn passes to C, marked as skipped.
        assert_eq!(check_start(&mut s, wait, 100 + START_WAIT_MS), Start::Late);
        assert_eq!(marks(&s)[0], [Mark::Absent]);
        assert_eq!(s.stage, Some(key(2, 0)));
        assert_eq!(crate::wire::validate_state(&s), Ok(()));
    }

    #[test]
    fn a_0_4_0_members_queue_is_no_turn_but_its_live_share_is() {
        let mut s = room(3);
        enqueue(&mut s, 1, "b");
        enqueue(&mut s, 2, "c");
        publish(&mut s, 1, 0);
        legacy(&mut s, 1);
        go(
            &mut s,
            0,
            Intent::SetTurns {
                rule: row(&[(1, 1), (2, 1)]),
                seed: 0,
            },
        )
        .unwrap();
        // B has a queued song and a live share: its turn plays the share, not the queue.
        assert_eq!(s.stage, Some(key(1, 0)));
        // B unpublishes: with only a queue it has nothing to play, so C has the turn.
        apply(&mut s, MemberIdx(1), Intent::Unpublish(SourceId(0)), 10).unwrap();
        assert_eq!(s.stage, Some(queue_of(2)));
        assert_eq!(marks(&s)[0], [Mark::Stopped]);
        // The mark never travels.
        let back: RoomState = postcard::from_bytes(&postcard::to_stdvec(&s).unwrap()).unwrap();
        assert!(!back.members[&MemberIdx(1)].legacy_queue);
    }

    #[test]
    fn a_member_the_host_left_out_stays_out_when_it_comes_back_from_away() {
        let mut s = room(3);
        publish(&mut s, 2, 0);
        play(&mut s, row(&[(0, 1), (1, 1)]));
        away(&mut s, MemberIdx(2), 50_000);
        join(&mut s, peer(2), "m2".into(), PeerAddr::default()).unwrap();
        let t = turns(&s);
        assert_eq!(t.rule.sequence.blocks.len(), 2, "no block ×1 for C");
        assert!(t.now.iter().all(|p| p.member != Some(MemberIdx(2))));
        assert_eq!(s.stage, None, "C has no turn");
    }

    #[test]
    fn a_hand_off_keeps_the_rule_on_a_guest_and_the_new_host_plays_it() {
        use Mark::Ended;
        let mut host = room(3);
        enqueue(&mut host, 1, "b1");
        enqueue(&mut host, 1, "b2");
        enqueue(&mut host, 2, "c1");
        let rule = TurnRule {
            sequence: Sequence::preset(
                Preset::Snake,
                &[MemberIdx(0), MemberIdx(1), MemberIdx(2)],
                2,
                false,
            ),
            slot: Slot::Song,
            long_song_ms: 7 * 60_000,
        };
        play(&mut host, rule.clone());
        end_song(&mut host);
        // The guest holds the turns the host sent, then reads the hand-off's state, which has
        // no turns and lacks the old host.
        let guest = host.clone();
        move_host(&mut host, MemberIdx(1)).unwrap();
        let mut state = host.clone();
        state.turns = None;
        state.keep_turns_of(&guest, 90);
        let kept = state
            .turns
            .as_ref()
            .expect("the guest keeps the round robin");
        assert_eq!(kept.rule.sequence.follows, Some(Preset::Snake));
        assert_eq!(kept.rule.sequence.each, 2);
        assert_eq!(kept.rule.slot, Slot::Song);
        assert_eq!(kept.rule.long_song_ms, 7 * 60_000);
        assert_eq!(kept.round, 1);
        assert_eq!(kept.now[1].marks, [Ended]);
        assert_eq!(state.turns, host.turns);
        // It promotes and plays the rule: B's second song, then the rest of the round.
        promote(&mut state, MemberIdx(1), 500, 5_500).unwrap();
        let t = turns(&state);
        assert_eq!(t.rule.sequence.follows, Some(Preset::Snake));
        assert_eq!(t.rule.long_song_ms, 7 * 60_000);
        assert_eq!(state.stage, Some(queue_of(1)));
        assert_eq!(title_on_stage(&state).as_deref(), Some("b2"));
    }

    #[test]
    fn the_stage_leaves_the_queue_of_a_0_4_0_member_when_round_robin_starts() {
        let mut s = room(2);
        legacy(&mut s, 1);
        enqueue(&mut s, 1, "b");
        publish(&mut s, 1, 0);
        // In Open, B's queue holds the stage.
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(s.stage, Some(queue_of(1)));
        play(&mut s, row(&[(1, 1)]));
        assert_eq!(s.stage, Some(key(1, 0)), "its live share is its turn");
    }

    #[test]
    fn a_member_who_rejoins_on_0_4_0_leaves_its_queue_in_the_same_step() {
        let mut s = room(2);
        enqueue(&mut s, 1, "b");
        enqueue(&mut s, 0, "a");
        play(&mut s, row(&[(1, 1), (0, 1)]));
        assert_eq!(s.stage, Some(queue_of(1)));
        let epoch = s.epoch;
        legacy(&mut s, 1);
        assert_eq!(s.epoch, epoch + 1, "one step, with no turn started between");
        assert_eq!(s.stage, Some(queue_of(0)), "B has nothing to play on 0.4.0");
        assert_eq!(marks(&s)[0], [Mark::Absent]);
    }

    #[test]
    fn a_following_rule_fills_its_row_from_the_room() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        let rule = TurnRule::following(Preset::Snake, 2, false, Slot::Song, DEFAULT_LONG_SONG_MS);
        assert_eq!(rule.check(&[]), Ok(()));
        play(&mut s, rule);
        let t = turns(&s);
        assert_eq!(t.rule.sequence.follows, Some(Preset::Snake));
        assert_eq!(t.now.len(), 6, "each of the three members, there and back");
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn a_guest_takes_the_turns_the_host_sent_on_its_own_clock() {
        let mut host = room(2);
        publish(&mut host, 1, 0);
        apply(&mut host, MemberIdx(0), Intent::SetMode(rr()), 5_000).unwrap();
        // The guest reads a state, which holds no turns, then the turns, at its own time 90.
        let mut guest = host.clone();
        guest.turns = None;
        assert!(!accept_turns(&mut guest, None, 90) || guest.turns.is_none());
        let sent = host.turns_at(9_000).unwrap();
        assert_eq!(sent.ran_ms, 4_000);
        assert!(accept_turns(&mut guest, Some(sent.clone()), 90));
        let t = guest.turns.as_ref().unwrap();
        assert_eq!(
            t.since_ms(),
            Some(0),
            "90 less the 4 s that had run: before its time 0"
        );
        assert_eq!(
            t.deadline_ms(),
            Some(T),
            "the turn ends 10 s in, 6 s from now"
        );
        // A later state of the same round keeps them.
        let mut next = host.clone();
        next.turns = None;
        next.keep_turns_of(&guest, 90);
        assert_eq!(next.turns, guest.turns);
        // Turns that name a member the guest lacks, or arrive outside round robin, are dropped.
        let mut lost = guest.clone();
        leave(&mut lost, MemberIdx(1));
        lost.turns = None;
        assert!(!accept_turns(&mut lost, Some(sent.clone()), 90));
        assert_eq!(lost.turns, None);
        let mut open = guest.clone();
        mode(&mut open, ModeKind::Open);
        assert!(!accept_turns(&mut open, Some(sent), 90));
        assert_eq!(open.turns, None);
        // A guest that becomes host keeps the turns, on its own clock.
        let mut me = guest.clone();
        move_host(&mut me, MemberIdx(1)).unwrap();
        promote(&mut me, MemberIdx(1), 500, 5_500).unwrap();
        assert_eq!(me.turns.as_ref().unwrap().since_ms(), Some(500));
    }
}
