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

pub(super) fn idle_turn_ms(rule: &TurnRule) -> u64 {
    match rule.slot {
        Slot::Song => u64::from(rule.long_song_ms),
        Slot::Time { ms, .. } => ms,
    }
}

/// A state whose round robin has no turns, which a 0.4.0 host sends, plays In turn with time slots
/// of its `turn_ms`. [`promote`] converts it before it restarts the turn's clock, and `repair`
/// ends here, so a state never holds round robin without turns or turns without round robin.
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
/// share. A member before `audiomosh/27` has no queue to play: its queue task publishes nothing here.
pub fn turn_share(s: &RoomState, member: MemberIdx) -> Option<StreamKey> {
    if queue_plays(s, member) {
        return Some(StreamKey {
            member,
            source: SourceId::QUEUE,
        });
    }
    live_share(s, member)
}

fn queue_plays(s: &RoomState, member: MemberIdx) -> bool {
    let legacy = s.members.get(&member).is_some_and(|m| m.legacy_queue);
    s.has_queued(member) && !legacy
}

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
    s.first_seat()
        .filter(plays)
        .or_else(|| turn_share(s, member))
}

pub(super) fn step(s: &mut RoomState, event: Event) -> Step {
    let Some(mut turns) = s.turns.take() else {
        return Step::default();
    };
    let now_ms = s.clock.0;
    let roster = roster(s);
    let song_over = matches!(event, Event::SongOver(_));
    let mut out = turns.step(event, &roster, now_ms);
    for _ in 0..=MAX_SEQUENCE_SLOTS {
        if turns.on_stage().is_none_or(|m| turn_share(s, m).is_some()) {
            break;
        }
        let more = turns.step(Event::Empty, &roster, now_ms);
        out.moved |= more.moved;
    }
    s.turns = Some(turns);
    if out.moved || song_over {
        s.stage.clear();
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
        if s.turns.is_some() && s.first_seat() == Some(key) {
            if event == Event::SongOver(Over::Limit) {
                play_out_queue_on_stage(s);
            }
            step(s, event);
            repair(s);
        }
        Ok(())
    });
    state.epoch != before
}

/// A song-slot turn on a queue that reaches its deadline plays its song out first, as the long-song
/// limit does: the host's tick can read the clock before its song watch does.
pub(super) fn play_out_at_deadline(s: &mut RoomState) {
    if s.turns
        .as_deref()
        .is_some_and(|t| t.song_limit_due(s.clock.0))
    {
        play_out_queue_on_stage(s);
    }
}

fn play_out_queue_on_stage(s: &mut RoomState) {
    if let Some(k) = s.first_seat().filter(|k| k.source == SourceId::QUEUE)
        && let Some(id) = s.playing_track(k.member).map(|e| e.id)
        && let Some(at) = s.queue.iter().position(|e| e.id == id)
    {
        played_out(&mut s.queue, at);
    }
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
    /// The host sends new turns when they change. When this state names a new host, the guest
    /// closes on it, and takes the turns behind it only when they come in time. Without them only
    /// the new host is ready: it is the one member connected to itself, and [`promote`] marks the
    /// rest away, so no turn passes to a member whose build may not play its queue. `now_ms` is
    /// the guest's clock.
    pub fn keep_turns_of(&mut self, old: &RoomState, now_ms: u64) {
        if !matches!(self.mode, Mode::RoundRobin { .. }) || self.turns.is_some() {
            return;
        }
        let Some(mut turns) = old.turns.as_deref().cloned() else {
            return;
        };
        let moved = self.host != old.host;
        let roster: Vec<(MemberIdx, bool)> = roster(self)
            .into_iter()
            .map(|(i, ready)| (i, ready && (!moved || i == self.host)))
            .collect();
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
    fn marks(s: &RoomState) -> Vec<Vec<Mark>> {
        turns(s).now.iter().map(|p| p.marks.clone()).collect()
    }
    fn queue_of(m: u8) -> StreamKey {
        key(m, SourceId::QUEUE.0)
    }
    fn legacy(s: &mut RoomState, who: u8) {
        let name = format!("m{who}");
        let old = Checked {
            legacy_queue: true,
            ..Checked::default()
        };
        join_as(s, peer(who), name.into(), PeerAddr::default(), old).unwrap();
    }
    fn end_song(s: &mut RoomState) {
        let e = s
            .playing_tracks()
            .next()
            .cloned()
            .expect("a song is on stage");
        go(s, e.owner.0, ended(e.id, e.played)).unwrap();
    }
    fn title_on_stage(s: &RoomState) -> Option<String> {
        s.playing_tracks().next().map(|e| e.title.clone())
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
        play(&mut s, row(&[(0, 2), (1, 1)]));
        assert!(matches!(s.mode, Mode::RoundRobin { .. }));
        assert_eq!(s.first_seat(), Some(queue_of(0)));
        assert_eq!(title_on_stage(&s).as_deref(), Some("a1"));

        end_song(&mut s);
        assert_eq!(marks(&s), [vec![Ended], vec![]]);
        assert_eq!(s.first_seat(), Some(queue_of(0)), "A has a slot left");
        assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));

        end_song(&mut s);
        assert_eq!(marks(&s), [vec![Ended, Ended], vec![]]);
        assert_eq!(s.first_seat(), Some(queue_of(1)), "A's block is over");
        assert_eq!(title_on_stage(&s).as_deref(), Some("b1"));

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
        assert_eq!(s.first_seat(), Some(queue_of(0)));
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
            s.first_seat(),
            Some(queue_of(0)),
            "the repeat plays in the same turn"
        );
        assert_eq!(
            s.playing_tracks().next().map(|e| (e.id, e.played)),
            Some((a, 1))
        );
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended, Ended]);
        assert_eq!(s.first_seat(), Some(queue_of(1)));

        let mut s = room(2);
        let a = enqueue(&mut s, 0, "a");
        set_repeat(&mut s, 0, a, Repeat::Loop).unwrap();
        play(&mut s, row(&[(0, 2)]));
        end_song(&mut s);
        end_song(&mut s);
        assert_eq!(turns(&s).round, 2);
        assert_eq!(s.first_seat(), Some(queue_of(0)));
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
        let on = s.playing_tracks().next().unwrap().id;
        let before = s.clone();
        go(&mut s, 1, Intent::Skip(on + 99)).unwrap();
        assert_eq!(s, before);
        go(&mut s, 2, Intent::Skip(on)).unwrap();
        assert_eq!(marks(&s)[0], [Skipped]);
        assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));
        assert!(!s.queue.iter().any(|e| e.id == on), "the song is gone");

        let on = s.playing_tracks().next().unwrap().id;
        go(&mut s, 0, Intent::RemoveQueued(on)).unwrap();
        assert_eq!(marks(&s)[0], [Skipped, Skipped]);
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        let b2 = enqueue(&mut s, 1, "b2");
        go(&mut s, 1, Intent::RemoveQueued(b2)).unwrap();
        assert_eq!(marks(&s)[1], Vec::<Mark>::new());

        let on = s.playing_tracks().next().unwrap().id;
        go(&mut s, 1, Intent::RemoveQueued(on)).unwrap();
        assert_eq!(marks(&s)[1], [Skipped]);
        assert_eq!(s.first_seat(), Some(queue_of(2)));
        let on = s.playing_tracks().next().unwrap().id;
        go(&mut s, 2, Intent::RemoveQueued(on)).unwrap();
        let t = turns(&s);
        assert_eq!(t.round, 2, "the round is over");
        assert_eq!(t.past[0][2].marks, [Skipped]);
        assert_eq!(s.first_seat(), None, "nobody has a song left");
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
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        let before = s.clone();
        assert_eq!(go(&mut s, 2, Intent::PassTurn), Err(Reject::NotYours));
        assert_eq!(s, before, "a refusal changes nothing");
        go(&mut s, 1, Intent::PassTurn).unwrap();
        assert_eq!(marks(&s)[0], [Mark::Passed, Mark::Passed]);
        assert_eq!(s.first_seat(), Some(queue_of(2)));
        go(&mut s, 0, Intent::PassTurn).unwrap();
        assert_eq!(marks(&s)[1], [Mark::Passed]);
        assert_eq!(s.first_seat(), Some(queue_of(0)));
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
        assert_eq!(s.first_seat(), Some(queue_of(0)), "the queue plays first");
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended]);
        assert_eq!(s.first_seat(), Some(key(0, 1)), "then A's live share");
        assert_eq!(s.playing_tracks().next(), None);
        enqueue(&mut s, 0, "a2");
        assert_eq!(
            s.first_seat(),
            Some(key(0, 1)),
            "the song in flight is not cut short"
        );
        assert!(song_over(&mut s, key(0, 1), Over::Ended, 10));
        assert_eq!(marks(&s)[0], [Ended, Ended]);
        assert_eq!(
            s.first_seat(),
            Some(queue_of(0)),
            "the new song, in the same turn"
        );
        end_song(&mut s);
        assert_eq!(marks(&s)[0], [Ended, Ended, Ended]);
        assert_eq!(s.first_seat(), Some(queue_of(1)));

        end_song(&mut s);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        assert!(song_over(&mut s, key(1, 0), Over::Ended, 20));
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
        assert_eq!(s.first_seat(), Some(queue_of(1)), "B is on stage at once");
    }

    #[test]
    fn a_live_shares_turn_moves_only_through_the_engine() {
        use Mark::{Ended, Paused};
        let mut s = room(3);
        publish(&mut s, 0, 1);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        play(&mut s, row(&[(0, 2), (1, 1), (2, 1)]));
        assert_eq!(s.first_seat(), Some(key(0, 1)));
        let before = s.clone();
        assert!(!tick(&mut s, 60_000));
        assert!(
            !song_over(&mut s, key(1, 0), Over::Ended, 60_000),
            "not the stage"
        );
        assert!(!stalled(&mut s, key(1, 0), 60_000));
        assert!(!song_over(&mut s, key(0, 9), Over::Ended, 60_000));
        assert_eq!(s, before);
        assert!(!song_over(&mut s, queue_of(0), Over::Ended, 60_000));
        assert!(song_over(&mut s, key(0, 1), Over::Ended, 61_000));
        assert_eq!(marks(&s)[0], [Ended]);
        assert_eq!(s.first_seat(), Some(key(0, 1)));
        assert!(stalled(&mut s, key(0, 1), 100_000));
        assert_eq!(marks(&s)[0], [Ended, Paused]);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        assert!(song_over(&mut s, key(1, 0), Over::Limit, 200_000));
        assert_eq!(marks(&s)[1], [Mark::Limit]);
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        mode(&mut s, ModeKind::Open);
        let before = s.clone();
        let stage = s.first_seat().unwrap();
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
        assert_eq!(s.first_seat(), Some(queue_of(0)));
        assert!(song_over(&mut s, queue_of(0), Over::Limit, 600_000));
        assert_eq!(marks(&s)[0], [Limit, Limit]);
        assert_eq!(s.first_seat(), Some(queue_of(1)));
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
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        let a_queue: Vec<_> = s
            .queue
            .iter()
            .filter(|e| e.owner == MemberIdx(0))
            .map(|e| (e.title.as_str(), e.played))
            .collect();
        assert_eq!(a_queue, [("a1", 1), ("a2", 0)]);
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
        assert_eq!(s.first_seat(), Some(key(0, 1)));
        go(&mut s, 0, Intent::Unpublish(SourceId(2))).unwrap();
        assert_eq!(s.first_seat(), Some(key(0, 1)));
        assert!(marks(&s)[0].is_empty());
        go(&mut s, 0, Intent::Unpublish(SourceId(1))).unwrap();
        assert_eq!(marks(&s)[0], [Mark::Stopped, Mark::Stopped]);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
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
        assert_eq!(s.first_seat(), Some(key(0, 0)));
        assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        leave(&mut s, MemberIdx(1));
        let t = turns(&s);
        assert_eq!(t.now[1].member, None, "the leaver's block has no member");
        assert_eq!(t.now[1].marks, [Mark::Left, Mark::Left]);
        assert_eq!(t.now[3].member, None);
        assert_eq!(
            s.first_seat(),
            Some(key(2, 0)),
            "the next block starts at once"
        );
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        away(&mut s, MemberIdx(2), 5_000);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        let old = s.epoch;
        away(&mut s, MemberIdx(1), 5_000);
        assert_eq!(s.epoch, old + 1);
        let last = &turns(&s).past[0];
        assert_eq!(last[0].marks, [Mark::Dropped, Mark::Dropped]);
        assert_eq!(last[1].marks, [Mark::Absent], "C is away, so skipped");
        assert_eq!(last[2].marks, [Mark::Absent], "and so is B's other block");
        assert_eq!(s.first_seat(), None, "nobody in the row is here");
        join(&mut s, peer(1), "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(turns(&s).round, 2);
        assert_eq!(s.first_seat(), Some(key(1, 0)));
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
        publish(&mut s, 2, 0);
        assert!(song_over(&mut s, key(0, 0), Over::Ended, 1));
        assert!(song_over(&mut s, key(1, 0), Over::Ended, 2));
        assert_eq!(s.first_seat(), Some(key(2, 0)));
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
        for k in [key(0, 0), key(1, 0), key(1, 0), key(0, 0)] {
            assert!(song_over(&mut s, k, Over::Ended, 1));
        }
        assert_eq!(turns(&s).round, 2);
        assert_eq!(order(&s), [0, 1, 2, 2, 1, 0]);
    }

    #[test]
    fn only_the_host_sets_locked_turns_and_they_must_fit_the_room() {
        let mut s = room(3);
        go(&mut s, 0, Intent::SetModeLock(true)).unwrap();
        let before = s.clone();
        let set = |rule| Intent::SetTurns { rule, seed: 1 };
        assert_eq!(go(&mut s, 1, set(row(&[(0, 1)]))), Err(Reject::ModeLocked));
        assert_eq!(s, before);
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
            assert_eq!(s.first_seat(), Some(key(1, 0)), "{from:?}");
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
        assert_eq!(s.first_seat(), Some(queue_of(1)), "and its order");
        end_song(&mut s);
        let t = turns(&s);
        assert_eq!(t.round, 2);
        assert_eq!(t.rule, saved);
        assert_eq!(s.first_seat(), Some(queue_of(2)), "the saved row plays now");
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 11_000
            }
        );
        assert!(!tick(&mut s, 10_999));
        assert!(tick(&mut s, 11_000));
        assert_eq!(s.first_seat(), Some(key(2, 0)));
        assert_eq!(marks(&s)[1], [Mark::Cut], "the time was up");
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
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
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        move_host(&mut s, MemberIdx(1)).unwrap();
        let t = turns(&s);
        assert_eq!(t.now[0].member, None, "the old host left its blocks");
        promote(&mut s, MemberIdx(1), false, 40_000, 70_000).unwrap();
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
        s.stage = vec![Seat::new(key(2, 0))];
        move_host(&mut s, MemberIdx(1)).unwrap();
        promote(&mut s, MemberIdx(1), false, 1_000, 31_000).unwrap();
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
            s.first_seat(),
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
        let wait = StartWait::after_move(&s, Some(MemberIdx(0)), None, 100).unwrap();
        assert_eq!(wait.key, queue_of(1));
        assert_eq!(
            check_start(&mut s, wait, 100 + START_WAIT_MS - 1),
            Start::Waits
        );
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        assert_eq!(check_start(&mut s, wait, 100 + START_WAIT_MS), Start::Late);
        assert_eq!(marks(&s)[0], [Mark::Absent]);
        assert_eq!(s.first_seat(), Some(key(2, 0)));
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        apply(&mut s, MemberIdx(1), Intent::Unpublish(SourceId(0)), 10).unwrap();
        assert_eq!(s.first_seat(), Some(queue_of(2)));
        assert_eq!(marks(&s)[0], [Mark::Stopped]);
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
        assert_eq!(s.first_seat(), None, "C has no turn");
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
        promote(&mut state, MemberIdx(1), false, 500, 5_500).unwrap();
        let t = turns(&state);
        assert_eq!(t.rule.sequence.follows, Some(Preset::Snake));
        assert_eq!(t.rule.long_song_ms, 7 * 60_000);
        assert_eq!(state.first_seat(), Some(queue_of(1)));
        assert_eq!(title_on_stage(&state).as_deref(), Some("b2"));
    }

    #[test]
    fn the_stage_leaves_the_queue_of_a_0_4_0_member_when_round_robin_starts() {
        let mut s = room(2);
        legacy(&mut s, 1);
        enqueue(&mut s, 1, "b");
        publish(&mut s, 1, 0);
        go(&mut s, 1, Intent::TakeStage(queue_of(1))).unwrap();
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        play(&mut s, row(&[(1, 1)]));
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "its live share is its turn"
        );
    }

    #[test]
    fn a_member_who_rejoins_on_0_4_0_leaves_its_queue_in_the_same_step() {
        let mut s = room(2);
        enqueue(&mut s, 1, "b");
        enqueue(&mut s, 0, "a");
        play(&mut s, row(&[(1, 1), (0, 1)]));
        assert_eq!(s.first_seat(), Some(queue_of(1)));
        let epoch = s.epoch;
        legacy(&mut s, 1);
        assert_eq!(s.epoch, epoch + 1, "one step, with no turn started between");
        assert_eq!(
            s.first_seat(),
            Some(queue_of(0)),
            "B has nothing to play on 0.4.0"
        );
        assert_eq!(marks(&s)[0], [Mark::Absent]);
    }

    #[test]
    fn a_new_host_learns_a_members_version_before_its_queue_can_take_a_turn() {
        let mut host = room(3);
        enqueue(&mut host, 1, "b");
        enqueue(&mut host, 2, "c");
        legacy(&mut host, 1);
        play(&mut host, row(&[(2, 1), (1, 1)]));
        assert_eq!(title_on_stage(&host).as_deref(), Some("c"));
        // C takes over from its own copy: a frame carries neither the turns nor `legacy_queue`.
        let mut state: RoomState =
            postcard::from_bytes(&postcard::to_stdvec(&host).unwrap()).unwrap();
        state.keep_turns_of(&host, 90);
        assert!(!state.members[&MemberIdx(1)].legacy_queue);
        promote(&mut state, MemberIdx(2), false, 500, 5_500).unwrap();
        assert!(
            state.members[&MemberIdx(1)].is_away(),
            "B is away until it reconnects"
        );
        end_song(&mut state);
        assert_ne!(
            state.first_seat(),
            Some(queue_of(1)),
            "so its queue takes no turn"
        );
        let mut on_new = state.clone();
        join_as(
            &mut on_new,
            peer(1),
            "m1".into(),
            PeerAddr::default(),
            Checked::default(),
        )
        .unwrap();
        assert_eq!(
            on_new.first_seat(),
            Some(queue_of(1)),
            "B back on a new build plays it"
        );
        legacy(&mut state, 1);
        assert_ne!(
            state.first_seat(),
            Some(queue_of(1)),
            "B back on 0.4.0 does not"
        );
    }

    #[test]
    fn a_host_who_vanishes_on_its_own_turn_hands_no_turn_to_a_member_still_away() {
        let mut host = room(3);
        enqueue(&mut host, 0, "a");
        enqueue(&mut host, 1, "b");
        legacy(&mut host, 1);
        play(&mut host, row(&[(0, 1), (1, 1), (2, 1)]));
        assert_eq!(title_on_stage(&host).as_deref(), Some("a"));
        let mut state: RoomState =
            postcard::from_bytes(&postcard::to_stdvec(&host).unwrap()).unwrap();
        state.keep_turns_of(&host, 90);
        promote(&mut state, MemberIdx(2), false, 500, 5_500).unwrap();
        assert!(state.members[&MemberIdx(1)].is_away());
        assert_ne!(
            state.first_seat(),
            Some(queue_of(1)),
            "B has not reconnected, so the old host's turn does not pass to its queue"
        );
        assert_ne!(turns(&state).on_stage(), Some(MemberIdx(1)));
        assert_eq!(crate::wire::validate_state(&state), Ok(()));
    }

    #[test]
    fn a_0_4_0_hosts_state_starts_no_turn_on_a_member_still_away() {
        let mut s = room(3);
        enqueue(&mut s, 1, "b");
        // What a 0.4.0 host sends: round robin, no turns, nobody on stage.
        s.mode = Mode::RoundRobin {
            turn_ms: 20_000,
            next_at_ms: 777,
        };
        s.stage.clear();
        promote(&mut s, MemberIdx(2), false, 1_000, 21_000).unwrap();
        assert!(s.members[&MemberIdx(1)].is_away());
        assert_ne!(
            s.first_seat(),
            Some(queue_of(1)),
            "round 1 starts on nobody who has not reconnected"
        );
        assert_ne!(turns(&s).on_stage(), Some(MemberIdx(1)));
    }

    #[test]
    fn a_hand_off_on_the_hosts_own_turn_starts_no_turn_on_a_member_still_away() {
        let mut host = room(3);
        enqueue(&mut host, 0, "a");
        enqueue(&mut host, 1, "b");
        legacy(&mut host, 1);
        play(&mut host, row(&[(0, 1), (1, 1), (2, 1)]));
        assert_eq!(title_on_stage(&host).as_deref(), Some("a"));
        // C's copy, with the turns the host last sent.
        let mut copy: RoomState =
            postcard::from_bytes(&postcard::to_stdvec(&host).unwrap()).unwrap();
        copy.keep_turns_of(&host, 90);
        // A leaves on its own turn and hands the room to C, which closes on the moved state
        // before the `Turns` behind it, so it steps A's `Left` on its own copy.
        move_host(&mut host, MemberIdx(2)).unwrap();
        let mut state: RoomState =
            postcard::from_bytes(&postcard::to_stdvec(&host).unwrap()).unwrap();
        state.keep_turns_of(&copy, 100);
        assert_ne!(
            turns(&state).on_stage(),
            Some(MemberIdx(1)),
            "B has not reconnected to C"
        );
        promote(&mut state, MemberIdx(2), false, 500, 5_500).unwrap();
        assert_ne!(turns(&state).on_stage(), Some(MemberIdx(1)));
        assert_ne!(state.first_seat(), Some(queue_of(1)));
        assert_eq!(crate::wire::validate_state(&state), Ok(()));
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
        assert_eq!(s.first_seat(), Some(key(1, 0)));
    }

    #[test]
    fn a_guest_takes_the_turns_the_host_sent_on_its_own_clock() {
        let mut host = room(2);
        publish(&mut host, 1, 0);
        apply(&mut host, MemberIdx(0), Intent::SetMode(rr()), 5_000).unwrap();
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
        let mut next = host.clone();
        next.turns = None;
        next.keep_turns_of(&guest, 90);
        assert_eq!(next.turns, guest.turns);
        let mut lost = guest.clone();
        leave(&mut lost, MemberIdx(1));
        lost.turns = None;
        assert!(!accept_turns(&mut lost, Some(sent.clone()), 90));
        assert_eq!(lost.turns, None);
        let mut open = guest.clone();
        mode(&mut open, ModeKind::Open);
        assert!(!accept_turns(&mut open, Some(sent), 90));
        assert_eq!(open.turns, None);
        let mut me = guest.clone();
        move_host(&mut me, MemberIdx(1)).unwrap();
        promote(&mut me, MemberIdx(1), false, 500, 5_500).unwrap();
        assert_eq!(me.turns.as_ref().unwrap().since_ms(), Some(500));
    }

    mod the_long_song_limit {
        use super::*;
        use crate::playing::Playing;
        use crate::progress::{Progress, Stamped};
        use crate::room::tick;
        use crate::songwatch::{Seen, SongWatch, Verdict};

        const LIMIT: u64 = DEFAULT_LONG_SONG_MS as u64;

        /// The host actor's ticker arm at `now`: `tick`, then the song watch reads what the boards
        /// show `late` ms later, and its verdict goes to `song_over` or `stalled`.
        fn host_tick(
            s: &mut RoomState,
            w: &mut SongWatch,
            playing: Option<&Playing>,
            progress: Option<Stamped>,
            now: u64,
            late: u64,
        ) {
            tick(s, now);
            let now = now + late;
            let turns = s.turns.as_deref();
            let stage = turns.and(s.first_seat());
            let seen = turns.zip(stage).map(|(t, key)| {
                let seen = Seen {
                    key,
                    playing,
                    progress,
                };
                (seen, t.into())
            });
            match (w.watch(seen, now), stage) {
                (Some(Verdict::Over(how)), Some(key)) => {
                    song_over(s, key, how, now);
                }
                (Some(Verdict::Stalled), Some(key)) => {
                    stalled(s, key, now);
                }
                _ => {}
            }
        }

        fn twelve_minutes_from(at_ms: u64) -> Option<Stamped> {
            let progress = Progress {
                at_ms: 0,
                length_ms: 12 * 60_000,
                paused: false,
            };
            Some(Stamped { progress, at_ms })
        }

        fn titles(s: &RoomState) -> Vec<&str> {
            s.queue.iter().map(|e| e.title.as_str()).collect()
        }

        #[test]
        fn a_queued_song_past_the_limit_ends_one_turn_and_no_song_that_did_not_play() {
            for (slots, late) in [(2, 0), (1, 1)] {
                let mut s = room(2);
                for t in ["a1", "a2", "a3", "a4", "a5"] {
                    enqueue(&mut s, 0, t);
                }
                // Only ada can play, so her next turn plays on the same stage.
                play(&mut s, row(&[(0, slots), (1, slots)]));
                let mut w = SongWatch::new();
                // a1 is 12 minutes long, and the board shows it for half a second after the host
                // moves on: a round trip to ada's queue task.
                for now in (0..=LIMIT + 500).step_by(250) {
                    host_tick(&mut s, &mut w, None, twelve_minutes_from(0), now, late);
                }
                assert_eq!(
                    titles(&s),
                    ["a2", "a3", "a4", "a5"],
                    "×{slots}: only a1 played"
                );
                assert_eq!(title_on_stage(&s).as_deref(), Some("a2"));
            }
        }

        #[test]
        fn a_live_share_past_the_limit_gets_a_fresh_limit_on_each_turn() {
            for (slots, late) in [(2, 0), (1, 1)] {
                let mut s = room(2);
                publish(&mut s, 0, 0);
                play(&mut s, row(&[(0, slots), (1, slots)]));
                let mix = Playing {
                    title: "an hour of slow drums".into(),
                    artist: "the quiet floor".into(),
                    art: None,
                    paused: false,
                };
                let mut w = SongWatch::new();
                let mut ends = Vec::new();
                for now in (0..=3 * LIMIT - 1_000).step_by(250) {
                    let round = turns(&s).round;
                    let at = turns(&s).at;
                    host_tick(&mut s, &mut w, Some(&mix), None, now, late);
                    if (turns(&s).round, turns(&s).at) != (round, at) {
                        ends.push(now / 1_000);
                    }
                }
                assert!(ends.len() <= 2, "×{slots}: {} turns ended", ends.len());
                assert_eq!(ends, [600, 1200], "×{slots}: one turn ends at each limit");
            }
        }

        #[test]
        fn a_queued_song_cut_at_the_deadline_of_a_one_song_turn_counts_as_played() {
            let mut s = room(2);
            for t in ["a1", "a2"] {
                enqueue(&mut s, 0, t);
            }
            publish(&mut s, 1, 0);
            // The default rule: In turn ×1, song slots. The turn's deadline falls with the watch's
            // limit, and the host's tick reads the clock first.
            play(&mut s, row(&[(0, 1), (1, 1)]));
            let mut w = SongWatch::new();
            for now in (0..=LIMIT).step_by(250) {
                host_tick(&mut s, &mut w, None, twelve_minutes_from(0), now, 0);
            }
            assert_eq!(s.first_seat(), Some(key(1, 0)), "bo's turn");
            assert_eq!(marks(&s)[0], [Mark::Limit]);
            assert_eq!(titles(&s), ["a2"], "a1 counted as played");
            end_song_of_share(&mut s, LIMIT + 180_000);
            assert_eq!(title_on_stage(&s).as_deref(), Some("a2"), "ada's next turn");
        }

        #[test]
        fn a_queued_song_cut_by_the_sixty_minute_cap_starts_over() {
            let mut s = room(2);
            for i in 0..8 {
                enqueue(&mut s, 0, &format!("a{i}"));
            }
            publish(&mut s, 1, 0);
            // Nine slots of ten minutes would pass the 60-minute cap on a turn.
            play(&mut s, row(&[(0, 9), (1, 1)]));
            for i in 1..=6 {
                let e = s.playing_tracks().next().cloned().expect("a song on stage");
                let now = i * (LIMIT - 6_000);
                apply(&mut s, e.owner, ended(e.id, e.played), now).unwrap();
            }
            assert_eq!(title_on_stage(&s).as_deref(), Some("a6"));
            tick(&mut s, MAX_TURN_MS);
            assert_eq!(s.first_seat(), Some(key(1, 0)), "bo's turn");
            assert_eq!(titles(&s), ["a6", "a7"], "a6 played 36 s, and starts over");
        }

        #[test]
        fn each_silent_queued_song_of_a_song_slot_turn_gets_its_own_limit() {
            let mut s = room(2);
            for t in ["a1", "a2", "a3"] {
                enqueue(&mut s, 0, t);
            }
            publish(&mut s, 1, 0);
            // Ada's player names no song and shows no progress, so only the turn's count of
            // played slots tells the watch that a2 is a new song.
            play(&mut s, row(&[(0, 2), (1, 1)]));
            let mut w = SongWatch::new();
            let a1_ends = LIMIT - 60_000;
            for now in (0..a1_ends).step_by(250) {
                host_tick(&mut s, &mut w, None, None, now, 0);
            }
            let e = s.playing_tracks().next().cloned().expect("a1 on stage");
            apply(&mut s, e.owner, ended(e.id, e.played), a1_ends).unwrap();
            for now in (a1_ends..a1_ends + LIMIT).step_by(250) {
                host_tick(&mut s, &mut w, None, None, now, 0);
            }
            assert_eq!(
                title_on_stage(&s).as_deref(),
                Some("a2"),
                "a2 gets a limit of its own"
            );
            host_tick(&mut s, &mut w, None, None, a1_ends + LIMIT, 0);
            assert_eq!(s.first_seat(), Some(key(1, 0)), "bo's turn");
            assert_eq!(marks(&s)[0], [Mark::Ended, Mark::Limit]);
            assert_eq!(titles(&s), ["a3"], "a2 counted as played");
        }

        fn end_song_of_share(s: &mut RoomState, now: u64) {
            let stage = s.first_seat().expect("a share on stage");
            assert!(song_over(s, stage, Over::Ended, now));
        }
    }

    /// Seats ada's queue in `first` before she starts it, then switches the room to `then`.
    fn switch_with_a_waiting_queue(first: ModeKind, then: ModeKind) -> RoomState {
        let mut s = room(3);
        go(&mut s, 0, Intent::SetMode(first)).unwrap();
        enqueue(&mut s, 0, "t");
        if first == ModeKind::Multi {
            go(&mut s, 0, Intent::TakeStage(queue_of(0))).unwrap();
        }
        assert_eq!(
            s.first_seat(),
            Some(queue_of(0)),
            "{first:?} seats the queue"
        );
        go(&mut s, 0, Intent::SetMode(then)).unwrap();
        s
    }

    #[test]
    fn a_queue_seated_before_it_starts_stays_seated_in_multi_and_every_link_reads_it() {
        // CI's shortest case: round robin seats ada's queue, and Multi keeps the seat.
        let rr = ModeKind::RoundRobin { turn_ms: 10_000 };
        let s = switch_with_a_waiting_queue(rr, ModeKind::Multi);
        // Multi alone makes the same seat: a member may seat its own queue before starting it.
        let mut multi = room(3);
        go(&mut multi, 0, Intent::SetMode(ModeKind::Multi)).unwrap();
        enqueue(&mut multi, 0, "t");
        go(&mut multi, 0, Intent::TakeStage(queue_of(0))).unwrap();
        for s in [&s, &multi] {
            assert_eq!(s.mode, Mode::Multi);
            assert_eq!(s.first_seat(), Some(queue_of(0)));
            assert!(!s.is_published(queue_of(0)), "the queue has not started");
            assert_eq!(crate::wire::validate_state(s), Ok(()));
            assert_eq!(links_decode(s), Ok(()));
        }
    }

    #[test]
    fn a_queue_seated_before_it_starts_reads_right_on_every_link_after_a_switch() {
        let rr = ModeKind::RoundRobin { turn_ms: 10_000 };
        for (first, then) in [
            (rr, ModeKind::Open),
            (rr, ModeKind::Elected),
            (ModeKind::Multi, rr),
        ] {
            let s = switch_with_a_waiting_queue(first, then);
            assert_eq!(s.first_seat(), Some(queue_of(0)), "{first:?} to {then:?}");
            assert!(!s.is_published(queue_of(0)));
            assert_eq!(
                crate::wire::validate_state(&s),
                Ok(()),
                "{first:?} to {then:?}"
            );
            assert_eq!(links_decode(&s), Ok(()), "{first:?} to {then:?}");
        }
    }

    #[test]
    fn multi_plays_no_turns_and_round_robin_starts_its_sequence_again() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        play(&mut s, row(&[(0, 1), (1, 1), (2, 1)]));
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "ada has nothing, so bo's turn"
        );
        go(&mut s, 0, Intent::SetMode(ModeKind::Multi)).unwrap();
        assert_eq!(s.turns, None, "Multi plays no turns");
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "the turn's stream keeps its seat"
        );
        assert_eq!(go(&mut s, 1, Intent::PassTurn), Err(Reject::WrongMode));
        go(&mut s, 2, Intent::TakeStage(key(2, 0))).unwrap();
        assert_eq!(s.stage.len(), 2);
        play(&mut s, row(&[(2, 1), (1, 1)]));
        assert_eq!(s.stage.len(), 1, "round robin keeps one seat");
        assert_eq!(
            s.first_seat(),
            Some(key(2, 0)),
            "the new sequence starts with cy"
        );
        assert!(
            s.stage
                .iter()
                .all(|t| t.level == MAX_SEAT_LEVEL && t.set_by.is_none())
        );
    }
}
