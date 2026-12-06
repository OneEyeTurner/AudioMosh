//! Room state and its reducer: join, leave, apply, tick.
//!
//! The host owns a [`RoomState`] and changes it only through [`join`], [`leave`], [`apply`] and
//! [`tick`]. Each call is atomic (an `Err` leaves the state untouched), bumps `epoch` by exactly
//! one when the state changed and not at all otherwise, and ends with [`repair`] so `stage` and
//! every vote point at a published stream or at nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::wire::{
    MAX_MEMBERS, MAX_QUEUE, MAX_SOURCES_PER_MEMBER, MAX_TITLE_CHARS, MAX_TURN_MS, MIN_TURN_MS,
    name_key, text_ok, valid_label, valid_name,
};

/// The host joins an empty room first, so it always holds index 0 and keeps it: the room ends
/// when the host leaves. A guest has no other way to learn it, because the wire carries no host field.
pub const HOST_IDX: MemberIdx = MemberIdx(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    Apps,
    System,
    Device,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub label: String,
    pub kind: SourceKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub peer: PeerId,
    pub name: String,
    pub sources: BTreeMap<SourceId, SourceInfo>,
    pub vote: Option<StreamKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Open,
    Elected,
    RoundRobin {
        turn_ms: u64,
        next_at_ms: u64,
    },
    Queue,
}

/// The mode a member asks for. `SetMode` turns it into a [`Mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModeKind {
    Open,
    Elected,
    RoundRobin { turn_ms: u64 },
    Queue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: u32,
    pub owner: MemberIdx,
    pub title: String,
    pub duration_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RoomState {
    /// Increments by one on every change.
    pub epoch: u64,
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode,
    /// The stream everyone hears by default.
    pub stage: Option<StreamKey>,
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,
}

impl RoomState {
    pub fn is_published(&self, key: StreamKey) -> bool {
        self.members
            .get(&key.member)
            .is_some_and(|m| m.sources.contains_key(&key.source))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intent {
    Publish(SourceId, SourceInfo),
    Unpublish(SourceId),
    SetMode(ModeKind),
    TakeStage(StreamKey),
    Vote(Option<StreamKey>),
    Enqueue {
        title: String,
        duration_ms: Option<u32>,
    },
    RemoveQueued(u32),
    /// Names the entry its sender saw at the head of the queue.
    Skip(u32),
    TrackEnded(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum Reject {
    #[error("room is full")]
    RoomFull,
    #[error(
        "name must be 1 to 32 characters, not all invisible, with no control or text direction characters"
    )]
    BadName,
    #[error("sender is not in the room")]
    NotInRoom,
    #[error("label must be 1 to 64 characters with no control or bidi override characters")]
    BadLabel,
    #[error("a member may publish at most 8 sources")]
    TooManySources,
    #[error("no such published stream {0:?}")]
    UnknownStream(StreamKey),
    #[error("not allowed in the current mode")]
    WrongMode,
    #[error("turn length must be 10 seconds to 60 minutes")]
    BadTurn,
    #[error("title must be 1 to 128 characters with no control or bidi override characters")]
    BadTitle,
    #[error("queue is full")]
    QueueFull,
    #[error("no queue entry {0}")]
    UnknownQueueEntry(u32),
    #[error("another member already uses that name")]
    NameTaken,
    #[error("only its owner or the host may remove a queue entry")]
    NotYours,
    #[error("your share of the queue is full until one of your tracks plays")]
    QueueShareFull,
    #[error("only the host can change the mode")]
    NotHost,
}

/// Runs `f` as one atomic step: roll back on `Err`, bump `epoch` iff the state changed.
// shortcut: clones the state per call, switch to a dirty flag if profiling shows it matters.
fn transact<R>(
    s: &mut RoomState,
    f: impl FnOnce(&mut RoomState) -> Result<R, Reject>,
) -> Result<R, Reject> {
    let before = s.clone();
    match f(s) {
        Ok(r) => {
            if *s != before {
                s.epoch += 1;
            }
            Ok(r)
        }
        Err(e) => {
            *s = before;
            Err(e)
        }
    }
}

pub fn join(state: &mut RoomState, peer: PeerId, name: String) -> Result<MemberIdx, Reject> {
    let name = name.trim();
    if !valid_name(name) {
        return Err(Reject::BadName);
    }
    transact(state, |s| {
        let key = name_key(name);
        if s.members
            .values()
            .any(|m| m.peer != peer && name_key(&m.name) == key)
        {
            return Err(Reject::NameTaken);
        }
        if let Some((idx, m)) = s.members.iter_mut().find(|(_, m)| m.peer == peer) {
            m.name = name.to_owned();
            return Ok(*idx);
        }
        if s.members.len() >= MAX_MEMBERS {
            return Err(Reject::RoomFull);
        }
        let idx = (0..=u8::MAX)
            .map(MemberIdx)
            .find(|i| !s.members.contains_key(i))
            .ok_or(Reject::RoomFull)?;
        s.members.insert(
            idx,
            Member {
                peer,
                name: name.to_owned(),
                sources: BTreeMap::new(),
                vote: None,
            },
        );
        repair(s);
        Ok(idx)
    })
}

/// Removes a member with its sources and queue entries. Unknown members are ignored.
pub fn leave(state: &mut RoomState, who: MemberIdx) {
    let _ = transact(state, |s| {
        s.members.remove(&who);
        s.queue.retain(|e| e.owner != who);
        repair(s);
        Ok(())
    });
}

pub fn apply(
    state: &mut RoomState,
    from: MemberIdx,
    intent: Intent,
    now_ms: u64,
) -> Result<(), Reject> {
    transact(state, |s| {
        let member = s.members.get_mut(&from).ok_or(Reject::NotInRoom)?;
        match intent {
            Intent::Publish(id, info) => {
                if !valid_label(&info.label) {
                    return Err(Reject::BadLabel);
                }
                if !member.sources.contains_key(&id)
                    && member.sources.len() >= MAX_SOURCES_PER_MEMBER
                {
                    return Err(Reject::TooManySources);
                }
                member.sources.insert(id, info);
            }
            Intent::Unpublish(id) => {
                member
                    .sources
                    .remove(&id)
                    .ok_or(Reject::UnknownStream(StreamKey {
                        member: from,
                        source: id,
                    }))?;
            }
            Intent::SetMode(kind) => {
                if from != HOST_IDX {
                    return Err(Reject::NotHost);
                }
                s.mode = match kind {
                    ModeKind::Open => Mode::Open,
                    ModeKind::Elected => Mode::Elected,
                    ModeKind::Queue => Mode::Queue,
                    ModeKind::RoundRobin { turn_ms } => {
                        if !(MIN_TURN_MS..=MAX_TURN_MS).contains(&turn_ms) {
                            return Err(Reject::BadTurn);
                        }
                        Mode::RoundRobin {
                            turn_ms,
                            next_at_ms: now_ms.saturating_add(turn_ms),
                        }
                    }
                };
            }
            Intent::TakeStage(key) => {
                if s.mode != Mode::Open {
                    return Err(Reject::WrongMode);
                }
                if !s.is_published(key) {
                    return Err(Reject::UnknownStream(key));
                }
                s.stage = Some(key);
            }
            Intent::Vote(target) => {
                if let Some(key) = target.filter(|k| !s.is_published(*k)) {
                    return Err(Reject::UnknownStream(key));
                }
                if let Some(m) = s.members.get_mut(&from) {
                    m.vote = target;
                }
            }
            Intent::Enqueue { title, duration_ms } => {
                if !text_ok(&title, MAX_TITLE_CHARS) {
                    return Err(Reject::BadTitle);
                }
                may_enqueue(s, from)?;
                let id = s.next_queue_id;
                s.next_queue_id = id.wrapping_add(1);
                let entry = QueueEntry {
                    id,
                    owner: from,
                    title,
                    duration_ms,
                };
                s.queue.insert(fair_slot(&s.queue, from), entry);
            }
            Intent::RemoveQueued(id) => {
                let at = s.queue.iter().position(|e| e.id == id);
                let at = at.ok_or(Reject::UnknownQueueEntry(id))?;
                if s.queue[at].owner != from && from != HOST_IDX {
                    return Err(Reject::NotYours);
                }
                s.queue.remove(at);
            }
            // Outside Queue mode nothing plays, so the head is only the next entry waiting. A
            // Skip that crossed a TrackEnded or another Skip names a gone head, so it is a no-op.
            Intent::Skip(id) => {
                if s.mode != Mode::Queue {
                    return Err(Reject::WrongMode);
                }
                if s.queue.first().is_some_and(|e| e.id == id) {
                    s.queue.remove(0);
                }
            }
            // Stale ends arrive after skips, so anything but the owner's own head is a no-op.
            Intent::TrackEnded(id) => {
                if s.queue
                    .first()
                    .is_some_and(|e| e.id == id && e.owner == from)
                {
                    s.queue.remove(0);
                }
            }
        }
        repair(s);
        Ok(())
    })
}

/// Whether `who` may queue one more entry: the queue has room, and `who` holds fewer entries than
/// an equal share of it. Exported so a sender can check before it enqueues.
pub fn may_enqueue(s: &RoomState, who: MemberIdx) -> Result<(), Reject> {
    if s.queue.len() >= MAX_QUEUE {
        return Err(Reject::QueueFull);
    }
    let share = (MAX_QUEUE / s.members.len().max(1)).max(1);
    if s.queue.iter().filter(|e| e.owner == who).count() >= share {
        return Err(Reject::QueueShareFull);
    }
    Ok(())
}

/// Where a new entry of `owner` goes so that owners take turns. The head never moves. After it the
/// queue runs in rounds: an entry's round is how many entries its owner has after the head, up to
/// and including it. The new entry goes after `owner`'s own entries, before the first entry of a
/// later round than its own.
fn fair_slot(queue: &[QueueEntry], owner: MemberIdx) -> usize {
    let head = queue.len().min(1);
    let mut mine_left = queue[head..].iter().filter(|e| e.owner == owner).count();
    let round = mine_left + 1;
    let mut seen = BTreeMap::<MemberIdx, usize>::new();
    for (i, e) in queue.iter().enumerate().skip(head) {
        let n = seen.entry(e.owner).or_default();
        *n += 1;
        if e.owner == owner {
            mine_left -= 1;
        } else if mine_left == 0 && *n > round {
            return i;
        }
    }
    queue.len()
}

/// Advances round robin. Returns whether the state changed.
pub fn tick(state: &mut RoomState, now_ms: u64) -> bool {
    let Mode::RoundRobin {
        turn_ms,
        next_at_ms,
    } = state.mode
    else {
        return false;
    };
    if now_ms < next_at_ms {
        return false;
    }
    let before = state.epoch;
    let _ = transact(state, |s| {
        s.stage = rr_next(s, s.stage.map(|k| k.member));
        s.mode = Mode::RoundRobin {
            turn_ms,
            next_at_ms: now_ms.saturating_add(turn_ms),
        };
        repair(s);
        Ok(())
    });
    state.epoch != before
}

/// The one place that restores the stage invariants. Every mutation ends here.
///
/// Votes for streams that no longer exist are cleared, then the stage is recomputed per mode:
/// Open keeps a still-published stage, else moves to the lowest published non-queue stream, so a
/// friend who starts sharing in an empty room is heard. Elected takes the plurality winner; a tie
/// keeps the stage only if it is one of the tied leaders (else the lowest leader wins), and no
/// votes keeps a still-published stage. RoundRobin keeps a published non-queue stage, else picks
/// the next publisher. Queue follows the head's queue source.
fn repair(s: &mut RoomState) {
    let stale: Vec<MemberIdx> = s
        .members
        .iter()
        .filter(|(_, m)| m.vote.is_some_and(|v| !s.is_published(v)))
        .map(|(i, _)| *i)
        .collect();
    for i in stale {
        if let Some(m) = s.members.get_mut(&i) {
            m.vote = None;
        }
    }

    let pivot = s.stage.map(|k| k.member);
    let current = s.stage.filter(|k| s.is_published(*k));
    s.stage = match s.mode {
        Mode::Open => current.or_else(|| rr_next(s, None)),
        Mode::Elected => elect(s, current),
        Mode::RoundRobin { .. } => current
            .filter(|k| k.source != SourceId::QUEUE)
            .or_else(|| rr_next(s, pivot)),
        Mode::Queue => s
            .queue
            .first()
            .map(|e| StreamKey {
                member: e.owner,
                source: SourceId::QUEUE,
            })
            .filter(|k| s.is_published(*k)),
    };
}

fn elect(s: &RoomState, current: Option<StreamKey>) -> Option<StreamKey> {
    let mut tally: BTreeMap<StreamKey, usize> = BTreeMap::new();
    for key in s.members.values().filter_map(|m| m.vote) {
        *tally.entry(key).or_default() += 1;
    }
    let Some(top) = tally.values().copied().max() else {
        return current;
    };
    let leads = |k: &StreamKey| tally.get(k) == Some(&top);
    current
        .filter(leads)
        .or_else(|| tally.keys().copied().find(leads))
}

/// Lowest non-queue stream of the first publisher after `after`, wrapping around.
fn rr_next(s: &RoomState, after: Option<MemberIdx>) -> Option<StreamKey> {
    let streams: Vec<StreamKey> = s
        .members
        .iter()
        .filter_map(|(&member, m)| {
            let source = m
                .sources
                .keys()
                .copied()
                .find(|id| *id != SourceId::QUEUE)?;
            Some(StreamKey { member, source })
        })
        .collect();
    streams
        .iter()
        .find(|k| after.is_none_or(|a| k.member > a))
        .or(streams.first())
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const T: u64 = 10_000;

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }
    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }
    fn info(label: &str) -> SourceInfo {
        SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
        }
    }
    /// A room with members 0..n named m0.., in `Open` mode.
    fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(&mut s, peer(i), format!("m{i}")).unwrap();
        }
        s
    }
    fn publish(s: &mut RoomState, who: u8, src: u8) {
        apply(
            s,
            MemberIdx(who),
            Intent::Publish(SourceId(src), info("x")),
            0,
        )
        .unwrap();
    }
    fn go(s: &mut RoomState, who: u8, i: Intent) -> Result<(), Reject> {
        apply(s, MemberIdx(who), i, 0)
    }
    fn mode(s: &mut RoomState, k: ModeKind) {
        go(s, 0, Intent::SetMode(k)).unwrap();
    }
    fn track(title: &str) -> Intent {
        Intent::Enqueue {
            title: title.into(),
            duration_ms: None,
        }
    }
    fn enqueue(s: &mut RoomState, who: u8, title: &str) -> u32 {
        let id = s.next_queue_id;
        go(s, who, track(title)).unwrap();
        id
    }
    fn ids(s: &RoomState) -> Vec<u32> {
        s.queue.iter().map(|e| e.id).collect()
    }
    fn rr() -> ModeKind {
        ModeKind::RoundRobin { turn_ms: T }
    }

    #[test]
    fn join_assigns_smallest_free_index_and_is_idempotent() {
        let mut s = room(3);
        leave(&mut s, MemberIdx(1));
        assert_eq!(join(&mut s, peer(9), "new".into()), Ok(MemberIdx(1)));
        let epoch = s.epoch;
        assert_eq!(join(&mut s, peer(9), "new".into()), Ok(MemberIdx(1)));
        assert_eq!(s.epoch, epoch);
        assert_eq!(join(&mut s, peer(9), "renamed".into()), Ok(MemberIdx(1)));
        assert_eq!(s.members[&MemberIdx(1)].name, "renamed");
        assert_eq!(s.epoch, epoch + 1);
    }

    #[test]
    fn join_name_rules() {
        let mut s = RoomState::default();
        assert_eq!(join(&mut s, peer(0), "  ann  ".into()), Ok(MemberIdx(0)));
        assert_eq!(s.members[&MemberIdx(0)].name, "ann");
        for bad in ["", "   ", &"x".repeat(33)] {
            assert_eq!(
                join(&mut s, peer(1), bad.into()),
                Err(Reject::BadName),
                "{bad:?}"
            );
        }
        // 32 chars of 4 bytes each is fine: chars are counted, not bytes.
        assert!(join(&mut s, peer(1), "😀".repeat(32)).is_ok());
        assert_eq!(join(&mut s, peer(2), "😀".repeat(33)), Err(Reject::BadName));
        assert_eq!(join(&mut s, peer(0), String::new()), Err(Reject::BadName));
    }

    #[test]
    fn join_rejects_a_name_another_member_holds() {
        let mut s = room(2);
        let epoch = s.epoch;
        assert_eq!(join(&mut s, peer(5), " M1 ".into()), Err(Reject::NameTaken));
        assert_eq!(
            join(&mut s, peer(0), "m1".into()),
            Err(Reject::NameTaken),
            "a rename onto a taken name"
        );
        assert_eq!(s.epoch, epoch);
        assert_eq!(join(&mut s, peer(1), "M1".into()), Ok(MemberIdx(1)));
        assert_eq!(s.members[&MemberIdx(1)].name, "M1", "own name, new case");
    }

    #[test]
    fn text_that_can_reorder_or_break_lines_is_rejected() {
        let mut s = room(1);
        for bad in [
            "a\u{7}b",
            "a\nb",
            "x\u{2028}y",
            "\u{202E}nna",
            "x\u{2066}y",
            "x\u{FFF9}y",
        ] {
            assert_eq!(
                join(&mut s, peer(1), bad.into()),
                Err(Reject::BadName),
                "{bad:?}"
            );
            assert_eq!(
                go(&mut s, 0, Intent::Publish(SourceId(0), info(bad))),
                Err(Reject::BadLabel),
                "{bad:?}"
            );
            let enqueue = Intent::Enqueue {
                title: bad.into(),
                duration_ms: None,
            };
            assert_eq!(go(&mut s, 0, enqueue), Err(Reject::BadTitle), "{bad:?}");
        }
        assert!(join(&mut s, peer(1), "Zoë 🎧 ann-2".into()).is_ok());
        assert!(join(&mut s, peer(2), "pride 🏳\u{FE0F}\u{200D}🌈".into()).is_ok());
        // Persian needs the zero-width non-joiner, and Hebrew text uses the right-to-left mark.
        assert!(join(&mut s, peer(3), "علی\u{200C}رضا".into()).is_ok());
        let hebrew = Intent::Enqueue {
            title: "שיר\u{200F} 2".into(),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, hebrew), Ok(()));
    }

    #[test]
    fn invisible_characters_do_not_make_a_new_name() {
        let mut s = room(1);
        for lookalike in [
            "m\u{200D}0",
            "M0\u{FE0F}",
            "m0\u{034F}",
            "m0\u{E0100}",
            "m0\u{E0041}",
            "m0\u{180B}",
            "\u{200B}m0",
            "m\u{AD}0",
        ] {
            assert_eq!(
                join(&mut s, peer(1), lookalike.into()),
                Err(Reject::NameTaken),
                "{lookalike:?}"
            );
        }
        for blank in ["\u{200D}", "\u{FE0F}", "\u{3164}", "\u{200B} \u{FEFF}"] {
            assert_eq!(
                join(&mut s, peer(1), blank.into()),
                Err(Reject::BadName),
                "{blank:?}"
            );
        }
    }

    #[test]
    fn direction_marks_and_spacing_cannot_forge_a_name() {
        let mut s = room(1);
        join(&mut s, peer(1), "🎧🎸".into()).unwrap();
        join(&mut s, peer(2), "ann bo".into()).unwrap();
        // A direction mark reorders the emoji around it, so the first draws as 🎧🎸.
        for forged in ["\u{200F}🎸🎧\u{200F}", "\u{61C}🎸🎧", "a\u{200E}b"] {
            assert_eq!(
                join(&mut s, peer(3), forged.into()),
                Err(Reject::BadName),
                "{forged:?}"
            );
        }
        for spaced in ["ann\u{A0}bo", "ann  bo", "ann\u{3000}bo"] {
            assert_eq!(
                join(&mut s, peer(3), spaced.into()),
                Err(Reject::NameTaken),
                "{spaced:?}"
            );
        }
    }

    #[test]
    fn join_full_room() {
        let mut s = room(16);
        let epoch = s.epoch;
        assert_eq!(join(&mut s, peer(99), "late".into()), Err(Reject::RoomFull));
        assert_eq!(s.epoch, epoch);
        // an existing peer can still rejoin a full room
        assert_eq!(join(&mut s, peer(5), "m5".into()), Ok(MemberIdx(5)));
    }

    #[test]
    fn leave_cleans_everything_the_member_owned() {
        let mut s = room(3);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        go(&mut s, 2, Intent::Vote(Some(key(1, 0)))).unwrap();
        enqueue(&mut s, 1, "a");
        enqueue(&mut s, 2, "b");
        leave(&mut s, MemberIdx(1));
        assert!(!s.members.contains_key(&MemberIdx(1)));
        assert_eq!(
            s.stage,
            Some(key(2, 0)),
            "Open moves to the remaining stream"
        );
        assert!(s.members.values().all(|m| m.vote.is_none()));
        assert_eq!(
            s.queue.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["b"]
        );
        let epoch = s.epoch;
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.epoch, epoch);
    }

    #[test]
    fn unknown_sender_is_rejected() {
        let mut s = room(1);
        assert_eq!(
            apply(&mut s, MemberIdx(7), Intent::Skip(0), 0),
            Err(Reject::NotInRoom)
        );
    }

    #[test]
    fn publish_and_unpublish() {
        let mut s = room(1);
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(0), info(""))),
            Err(Reject::BadLabel)
        );
        let long = info(&"l".repeat(65));
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(0), long)),
            Err(Reject::BadLabel)
        );
        publish(&mut s, 0, 0);
        go(&mut s, 0, Intent::Publish(SourceId(0), info("renamed"))).unwrap();
        assert_eq!(
            s.members[&MemberIdx(0)].sources[&SourceId(0)].label,
            "renamed"
        );
        for i in 1..8 {
            publish(&mut s, 0, i);
        }
        let epoch = s.epoch;
        assert_eq!(
            go(&mut s, 0, Intent::Publish(SourceId(9), info("x"))),
            Err(Reject::TooManySources)
        );
        assert_eq!(s.epoch, epoch);
        // updating an existing source is not "a ninth source"
        go(&mut s, 0, Intent::Publish(SourceId(3), info("again"))).unwrap();
        assert_eq!(
            go(&mut s, 0, Intent::Unpublish(SourceId(200))),
            Err(Reject::UnknownStream(key(0, 200)))
        );
    }

    #[test]
    fn unpublish_clears_stage_and_votes() {
        let mut s = room(2);
        publish(&mut s, 0, 0);
        go(&mut s, 0, Intent::TakeStage(key(0, 0))).unwrap();
        go(&mut s, 1, Intent::Vote(Some(key(0, 0)))).unwrap();
        go(&mut s, 0, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.stage, None);
        assert_eq!(s.members[&MemberIdx(1)].vote, None);
    }

    #[test]
    fn set_mode_in_every_mode() {
        let mut s = room(2);
        for kind in [
            ModeKind::Elected,
            ModeKind::Queue,
            ModeKind::Open,
            rr(),
            ModeKind::Open,
        ] {
            go(&mut s, 0, Intent::SetMode(kind)).unwrap();
        }
        let before = s.clone();
        go(&mut s, 0, Intent::SetMode(ModeKind::Open)).unwrap();
        assert_eq!(s, before, "same mode is no change");
        for turn_ms in [T - 1, 3_600_001, 0] {
            assert_eq!(
                go(&mut s, 0, Intent::SetMode(ModeKind::RoundRobin { turn_ms })),
                Err(Reject::BadTurn)
            );
        }
        for turn_ms in [T, 3_600_000] {
            apply(
                &mut s,
                MemberIdx(0),
                Intent::SetMode(ModeKind::RoundRobin { turn_ms }),
                500,
            )
            .unwrap();
            assert_eq!(
                s.mode,
                Mode::RoundRobin {
                    turn_ms,
                    next_at_ms: 500 + turn_ms
                }
            );
        }
    }

    #[test]
    fn take_stage_only_in_open_for_published_streams() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        assert_eq!(
            go(&mut s, 0, Intent::TakeStage(key(1, 5))),
            Err(Reject::UnknownStream(key(1, 5)))
        );
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)));
        for k in [ModeKind::Elected, rr(), ModeKind::Queue] {
            mode(&mut s, k);
            assert_eq!(
                go(&mut s, 0, Intent::TakeStage(key(1, 0))),
                Err(Reject::WrongMode)
            );
        }
    }

    #[test]
    fn vote_is_stored_in_any_mode_but_only_moves_stage_when_elected() {
        for k in [ModeKind::Open, ModeKind::Elected, rr(), ModeKind::Queue] {
            let mut s = room(2);
            publish(&mut s, 0, 0);
            publish(&mut s, 1, 0);
            mode(&mut s, k);
            let stage_before = s.stage;
            assert_eq!(
                go(&mut s, 0, Intent::Vote(Some(key(1, 4)))),
                Err(Reject::UnknownStream(key(1, 4)))
            );
            go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
            assert_eq!(s.members[&MemberIdx(0)].vote, Some(key(1, 0)), "{k:?}");
            if k == ModeKind::Elected {
                assert_eq!(s.stage, Some(key(1, 0)));
            } else {
                assert_eq!(s.stage, stage_before, "{k:?}");
            }
            go(&mut s, 0, Intent::Vote(None)).unwrap();
            assert_eq!(s.members[&MemberIdx(0)].vote, None);
        }
    }

    #[test]
    fn elected_plurality_ties_and_no_votes() {
        let mut s = room(4);
        mode(&mut s, ModeKind::Elected);
        publish(&mut s, 0, 0);
        publish(&mut s, 1, 0);
        publish(&mut s, 2, 0);
        assert_eq!(s.stage, None, "no votes and nothing current");
        go(&mut s, 0, Intent::Vote(Some(key(1, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)));
        go(&mut s, 1, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)), "tie keeps the current stage");
        go(&mut s, 3, Intent::Vote(Some(key(2, 0)))).unwrap();
        assert_eq!(s.stage, Some(key(2, 0)), "plurality wins");
        go(&mut s, 1, Intent::Vote(None)).unwrap();
        go(&mut s, 3, Intent::Vote(None)).unwrap();
        go(&mut s, 0, Intent::Vote(None)).unwrap();
        assert_eq!(s.stage, Some(key(1, 0)), "no votes keeps a valid stage");
        go(&mut s, 1, Intent::Unpublish(SourceId(0))).unwrap();
        assert_eq!(s.stage, None, "no votes and invalid stage");
    }

    #[test]
    fn open_stage_moves_to_lowest_published_stream_when_empty_or_stale() {
        let mut s = room(3);
        assert_eq!(s.stage, None);
        publish(&mut s, 2, 4);
        assert_eq!(
            s.stage,
            Some(key(2, 4)),
            "first publisher takes the empty stage"
        );
        publish(&mut s, 1, 7);
        publish(&mut s, 1, 5);
        assert_eq!(s.stage, Some(key(2, 4)), "a published stage is kept");
        go(&mut s, 2, Intent::Unpublish(SourceId(4))).unwrap();
        assert_eq!(s.stage, Some(key(1, 5)), "lowest remaining stream");
        leave(&mut s, MemberIdx(1));
        assert_eq!(s.stage, None);
        publish(&mut s, 0, SourceId::QUEUE.0);
        assert_eq!(s.stage, None, "queue sources never take the stage");
    }

    #[test]
    fn elected_tie_keeps_the_stage_only_when_it_is_a_tied_leader() {
        let mut s = room(5);
        for m in 0..3 {
            publish(&mut s, m, 0);
        }
        mode(&mut s, ModeKind::Elected);
        let (x, y, z) = (key(0, 0), key(1, 0), key(2, 0));
        for (voter, target) in [(0, x), (1, x), (2, x), (3, y), (4, z)] {
            go(&mut s, voter, Intent::Vote(Some(target))).unwrap();
        }
        assert_eq!(s.stage, Some(x));
        go(&mut s, 1, Intent::Vote(Some(y))).unwrap();
        assert_eq!(s.stage, Some(x), "x=2 y=2: x is a tied leader and stays");
        go(&mut s, 2, Intent::Vote(Some(z))).unwrap();
        assert_eq!(s.stage, Some(y), "x=1 y=2 z=2: x lost, lowest leader wins");
    }

    #[test]
    fn open_stage_survives_switch_to_elected_without_votes() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        go(&mut s, 0, Intent::TakeStage(key(1, 0))).unwrap();
        mode(&mut s, ModeKind::Elected);
        assert_eq!(s.stage, Some(key(1, 0)));
    }

    #[test]
    fn round_robin_rotates_in_member_order_skipping_queue_sources() {
        let mut s = room(4);
        publish(&mut s, 0, 7);
        publish(&mut s, 0, 3);
        publish(&mut s, 1, 255); // queue source only: never on the rotation
        publish(&mut s, 3, 1);
        apply(&mut s, MemberIdx(0), Intent::SetMode(rr()), 1_000).unwrap();
        assert_eq!(s.stage, Some(key(0, 7)), "the open stage is kept on switch");
        let epoch = s.epoch;
        assert!(!tick(&mut s, 10_999));
        assert_eq!(s.epoch, epoch);
        assert!(tick(&mut s, 11_000));
        assert_eq!(s.stage, Some(key(3, 1)));
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 21_000
            }
        );
        assert!(tick(&mut s, 25_000));
        assert_eq!(s.stage, Some(key(0, 3)), "wraps");
        assert_eq!(
            s.mode,
            Mode::RoundRobin {
                turn_ms: T,
                next_at_ms: 35_000
            }
        );
        assert_eq!(s.epoch, epoch + 2);
    }

    #[test]
    fn round_robin_repairs_when_the_performer_leaves_and_idles_when_nobody_publishes() {
        let mut s = room(3);
        publish(&mut s, 0, 0);
        publish(&mut s, 2, 0);
        mode(&mut s, rr());
        assert_eq!(s.stage, Some(key(0, 0)));
        leave(&mut s, MemberIdx(0));
        assert_eq!(s.stage, Some(key(2, 0)));
        leave(&mut s, MemberIdx(2));
        assert_eq!(s.stage, None);
        assert!(
            tick(&mut s, 100_000),
            "deadline moves even with no one to rotate to"
        );
        assert_eq!(s.stage, None);
        assert!(!tick(&mut room(1), 1_000_000), "other modes ignore tick");
    }

    #[test]
    fn queue_lifecycle() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        assert_eq!(
            go(&mut s, 0, Intent::RemoveQueued(9)),
            Err(Reject::UnknownQueueEntry(9))
        );
        let empty = Intent::Enqueue {
            title: String::new(),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, empty), Err(Reject::BadTitle));
        let long = Intent::Enqueue {
            title: "t".repeat(129),
            duration_ms: None,
        };
        assert_eq!(go(&mut s, 0, long), Err(Reject::BadTitle));

        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        let c = enqueue(&mut s, 1, "c");
        assert_eq!((a, b, c), (0, 1, 2));
        assert_eq!(s.queue[0].owner, MemberIdx(1));
        assert_eq!(
            s.stage, None,
            "head owner has not published the queue source"
        );
        publish(&mut s, 1, 255);
        assert_eq!(s.stage, Some(key(1, 255)));

        // stale or foreign TrackEnded: Ok, no change, no epoch bump
        let before = s.clone();
        go(&mut s, 2, Intent::TrackEnded(a)).unwrap();
        go(&mut s, 1, Intent::TrackEnded(b)).unwrap();
        go(&mut s, 1, Intent::TrackEnded(77)).unwrap();
        assert_eq!(s, before);

        go(&mut s, 1, Intent::TrackEnded(a)).unwrap();
        assert_eq!(s.queue.iter().map(|e| e.id).collect::<Vec<_>>(), [b, c]);
        assert_eq!(s.stage, None, "new head's owner has no queue source");
        go(&mut s, 0, Intent::RemoveQueued(b)).unwrap();
        assert_eq!(s.stage, Some(key(1, 255)));
        go(&mut s, 0, Intent::Skip(c)).unwrap();
        assert!(s.queue.is_empty());
        assert_eq!(s.stage, None);
        assert_eq!(enqueue(&mut s, 0, "d"), 3, "ids are never reused");
    }

    #[test]
    fn queue_limit_and_enqueue_in_any_mode() {
        let mut s = room(1);
        for _ in 0..200 {
            enqueue(&mut s, 0, "t"); // Open mode: entries wait for Queue mode
        }
        let epoch = s.epoch;
        let over = Intent::Enqueue {
            title: "t".into(),
            duration_ms: Some(5),
        };
        assert_eq!(go(&mut s, 0, over), Err(Reject::QueueFull));
        assert_eq!(s.epoch, epoch);
        join(&mut s, peer(1), "late".into()).unwrap();
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueFull));
    }

    #[test]
    fn a_member_may_hold_an_equal_share_of_the_queue() {
        let mut s = room(2);
        for _ in 0..100 {
            enqueue(&mut s, 1, "t");
        }
        let before = s.clone();
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueShareFull));
        assert_eq!(s, before);
        enqueue(&mut s, 0, "t");
        // A third member shrinks every share to 66, and the entries already queued stay.
        join(&mut s, peer(2), "m2".into()).unwrap();
        let held = s.queue.iter().filter(|e| e.owner == MemberIdx(1)).count();
        assert_eq!(held, 100);
        assert_eq!(go(&mut s, 1, track("t")), Err(Reject::QueueShareFull));
        enqueue(&mut s, 2, "t");
    }

    #[test]
    fn enqueue_lets_owners_take_turns_after_the_head() {
        let mut s = room(3);
        let a1 = enqueue(&mut s, 0, "a1");
        let a2 = enqueue(&mut s, 0, "a2");
        let a3 = enqueue(&mut s, 0, "a3");
        let b1 = enqueue(&mut s, 1, "b1");
        assert_eq!(ids(&s), [a1, a2, b1, a3], "the head is not a turn");
        let b2 = enqueue(&mut s, 1, "b2");
        let c1 = enqueue(&mut s, 2, "c1");
        assert_eq!(ids(&s), [a1, a2, b1, c1, a3, b2]);
        let a4 = enqueue(&mut s, 0, "a4");
        assert_eq!(ids(&s), [a1, a2, b1, c1, a3, b2, a4]);
    }

    #[test]
    fn a_new_entry_never_jumps_ahead_of_its_owners_earlier_ones() {
        let mut s = room(3);
        let h = enqueue(&mut s, 2, "h");
        let y: Vec<u32> = (0..5).map(|_| enqueue(&mut s, 0, "y")).collect();
        let x: Vec<u32> = (0..3).map(|_| enqueue(&mut s, 1, "x")).collect();
        assert_eq!(ids(&s), [h, y[0], x[0], y[1], x[1], y[2], x[2], y[3], y[4]]);
        go(&mut s, 1, Intent::RemoveQueued(x[0])).unwrap();
        go(&mut s, 1, Intent::RemoveQueued(x[1])).unwrap();
        // y[2] is in a later round yet ahead of x[2], and x's new entry still follows x[2].
        let x3 = enqueue(&mut s, 1, "x");
        assert_eq!(ids(&s), [h, y[0], y[1], y[2], x[2], x3, y[3], y[4]]);
    }

    #[test]
    fn only_the_owner_or_the_host_removes_a_queue_entry() {
        let mut s = room(3);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 1, "b");
        let before = s.clone();
        assert_eq!(
            go(&mut s, 2, Intent::RemoveQueued(a)),
            Err(Reject::NotYours)
        );
        assert_eq!(s, before);
        go(&mut s, 1, Intent::RemoveQueued(a)).unwrap();
        go(&mut s, 0, Intent::RemoveQueued(b)).unwrap();
        assert!(s.queue.is_empty());
    }

    #[test]
    fn skip_only_in_queue_mode() {
        for k in [ModeKind::Open, ModeKind::Elected, rr()] {
            let mut s = room(2);
            enqueue(&mut s, 1, "a");
            mode(&mut s, k);
            let before = s.clone();
            let skip = Intent::Skip(s.queue[0].id);
            assert_eq!(go(&mut s, 0, skip), Err(Reject::WrongMode), "{k:?}");
            assert_eq!(s, before);
        }
    }

    #[test]
    fn a_skip_of_an_entry_that_is_no_longer_the_head_changes_nothing() {
        let mut s = room(3);
        mode(&mut s, ModeKind::Queue);
        let a = enqueue(&mut s, 1, "a");
        let b = enqueue(&mut s, 2, "b");
        let c = enqueue(&mut s, 1, "c");
        go(&mut s, 2, Intent::Skip(a)).unwrap();
        // A second press on `a`, from anyone, and a Skip naming an entry behind the head.
        let before = s.clone();
        go(&mut s, 0, Intent::Skip(a)).unwrap();
        go(&mut s, 2, Intent::Skip(a)).unwrap();
        go(&mut s, 1, Intent::Skip(c)).unwrap();
        assert_eq!(s, before);
        assert_eq!(ids(&s), [b, c]);
        go(&mut s, 0, Intent::Skip(b)).unwrap();
        go(&mut s, 0, Intent::Skip(c)).unwrap();
        let before = s.clone();
        go(&mut s, 1, Intent::Skip(c)).unwrap();
        assert_eq!(s, before, "an empty queue has no head to skip");
    }

    #[test]
    fn only_the_host_changes_the_mode() {
        let mut s = room(2);
        let before = s.clone();
        for kind in [ModeKind::Queue, ModeKind::Elected, rr(), ModeKind::Open] {
            assert_eq!(
                go(&mut s, 1, Intent::SetMode(kind)),
                Err(Reject::NotHost),
                "{kind:?}"
            );
        }
        assert_eq!(s, before);
        go(&mut s, 0, Intent::SetMode(ModeKind::Queue)).unwrap();
        assert_eq!(s.mode, Mode::Queue);
    }

    #[test]
    fn leaving_queue_mode_drops_the_queue_stage() {
        let mut s = room(1);
        publish(&mut s, 0, 255);
        enqueue(&mut s, 0, "t");
        mode(&mut s, ModeKind::Queue);
        assert_eq!(s.stage, Some(key(0, 255)));
        mode(&mut s, rr());
        assert_eq!(s.stage, None, "queue sources are not on the rotation");
    }

    #[test]
    fn rejections_change_nothing() {
        let mut s = room(2);
        publish(&mut s, 1, 0);
        let before = s.clone();
        assert!(go(&mut s, 0, Intent::TakeStage(key(0, 0))).is_err());
        assert!(go(&mut s, 0, Intent::Vote(Some(key(0, 0)))).is_err());
        assert!(
            go(
                &mut s,
                0,
                Intent::SetMode(ModeKind::RoundRobin { turn_ms: 1 })
            )
            .is_err()
        );
        assert_eq!(s, before);
    }

    #[derive(Debug, Clone)]
    enum Op {
        Join(u8, String),
        Leave(u8),
        Apply(u8, Intent),
        Tick,
    }

    fn arb_key() -> impl Strategy<Value = StreamKey> {
        (0u8..4, prop_oneof![0u8..3, Just(255u8)]).prop_map(|(m, s)| key(m, s))
    }

    fn arb_intent() -> impl Strategy<Value = Intent> {
        let src = prop_oneof![0u8..3, Just(255u8)].prop_map(SourceId);
        let title = "[a-z]{0,3}";
        prop_oneof![
            (src.clone(), "[a-z]{0,3}").prop_map(|(i, l)| Intent::Publish(i, info(&l))),
            src.prop_map(Intent::Unpublish),
            prop_oneof![
                Just(ModeKind::Open),
                Just(ModeKind::Elected),
                Just(ModeKind::Queue),
                (9_000u64..20_000).prop_map(|turn_ms| ModeKind::RoundRobin { turn_ms }),
            ]
            .prop_map(Intent::SetMode),
            arb_key().prop_map(Intent::TakeStage),
            proptest::option::of(arb_key()).prop_map(Intent::Vote),
            title.prop_map(|title| Intent::Enqueue {
                title,
                duration_ms: None
            }),
            (0u32..6).prop_map(Intent::RemoveQueued),
            (0u32..6).prop_map(Intent::Skip),
            (0u32..6).prop_map(Intent::TrackEnded),
        ]
    }

    fn arb_op() -> impl Strategy<Value = (u64, Op)> {
        let op = prop_oneof![
            (0u8..20, "[a-z]{0,3}").prop_map(|(p, n)| Op::Join(p, n)),
            (0u8..5).prop_map(Op::Leave),
            (0u8..5, arb_intent()).prop_map(|(m, i)| Op::Apply(m, i)),
            Just(Op::Tick),
        ];
        (0u64..12_000, op)
    }

    proptest! {
        #[test]
        fn invariants_hold_after_every_step(ops in proptest::collection::vec(arb_op(), 1..120)) {
            let mut s = RoomState::default();
            let mut now = 0u64;
            for (dt, op) in ops {
                now += dt;
                let before = s.clone();
                let enqueuer = match &op {
                    Op::Apply(m, Intent::Enqueue { .. }) => Some(MemberIdx(*m)),
                    _ => None,
                };
                let ok = match op {
                    Op::Join(p, n) => join(&mut s, peer(p), n).is_ok(),
                    Op::Leave(m) => { leave(&mut s, MemberIdx(m)); true }
                    Op::Apply(m, i) => apply(&mut s, MemberIdx(m), i, now).is_ok(),
                    Op::Tick => { tick(&mut s, now); true }
                };
                let mut same = s.clone();
                same.epoch = before.epoch;
                let changed = same != before;
                prop_assert_eq!(s.epoch, before.epoch + u64::from(changed));
                if !ok {
                    prop_assert!(!changed, "a rejection must not change state");
                }
                prop_assert!(s.stage.is_none_or(|k| s.is_published(k)));
                for m in s.members.values() {
                    prop_assert!(m.vote.is_none_or(|k| s.is_published(k)));
                }
                if s.mode == Mode::Elected {
                    let votes = |k| s.members.values().filter(|m| m.vote == Some(k)).count();
                    if let Some(top) = s.members.values().filter_map(|m| m.vote).map(votes).max() {
                        prop_assert_eq!(s.stage.map(votes), Some(top), "stage is a plurality leader");
                    }
                }
                prop_assert!(s.members.len() <= MAX_MEMBERS);
                if let (true, Some(who)) = (ok, enqueuer) {
                    let at = s.queue.iter().position(|e| e.id == before.next_queue_id).unwrap();
                    let mut rest = s.queue.clone();
                    rest.remove(at);
                    prop_assert_eq!(&rest, &before.queue, "enqueue only inserts");
                    prop_assert!(at > 0 || before.queue.is_empty(), "the head never moves");
                    prop_assert!(s.queue[at + 1..].iter().all(|e| e.owner != who), "own order kept");
                }
            }
        }
    }
}
