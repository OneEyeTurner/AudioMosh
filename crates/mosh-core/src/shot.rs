//! Action lasers: when a member's click changes the room, every app draws that member's alien
//! shooting a laser at the thing that changed.
//!
//! Only the host makes shots, and only from changes it applied: an intent `room::apply` took that
//! changed the state ([`of_intent`]), a media key its sharer answered `Done`, a seek it read in a
//! progress ([`is_seek`]), a kick or an admitted knock. A peer never says "I shot". The host passes
//! each shot through a [`Volley`], which settles drags and keeps a busy room calm: a shot over a
//! limit is dropped, never queued, because a late laser would point at something that changed
//! again. On the wire a shot's [`Target`] is an [`Aim`], two numbers a receiver parses at the
//! boundary, so a newer host can add targets an older app skips. Pure: time enters as `now_ms`.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::progress::{DRIFT_MS, Progress};
use crate::remote::MediaAction;
use crate::room::{Intent, Mode, RoomState};

/// A member's tap on a target it tapped less than this long ago fires nothing.
pub const REPEAT_MS: u64 = 1_000;
/// A drag fires this long after its last step...
pub const SETTLE_MS: u64 = 250;
/// ...or this long after its first, whichever comes first, at its last value.
pub const HOLD_MAX_MS: u64 = 1_000;
/// Each member's shots: a burst of this many...
pub const MEMBER_BURST: u64 = 3;
/// ...then one every this long.
pub const MEMBER_EVERY_MS: u64 = 700;
/// The room's shots: a burst of this many...
pub const ROOM_BURST: u64 = 6;
/// ...then this many a second.
pub const ROOM_PER_S: u64 = 4;
const ROOM_EVERY_MS: u64 = 1_000 / ROOM_PER_S;
/// The end of the song line, in thousandths of the song.
pub const MAX_PERMILLE: u16 = 1_000;

/// What a shot hits. Each names a thing, never a place on one screen, so every app aims at its
/// own copy of it. Its [`fmt::Display`] is the app's `data-aim` name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The mode switch.
    Mode,
    /// The stage.
    Stage,
    /// The Skip button.
    Skip,
    /// A point on the song line of the track on stage.
    Seek {
        /// 0 to [`MAX_PERMILLE`].
        permille: u16,
    },
    /// A queue entry's repeat control, by entry id.
    Repeat(u32),
    /// A queue entry's effects, by entry id.
    Effects(u32),
    /// A queue entry's row, by entry id.
    Row(u32),
    /// A member's share.
    Source(StreamKey),
    /// A member's card.
    Member(MemberIdx),
    /// A media key on the stage bar.
    Key(MediaAction),
    /// A seat on a Multi stage, by the stream on it.
    Seat(StreamKey),
    /// Round robin's turns, in Ready to play: a saved sequence, or a pass.
    Turns { pass: bool },
}

/// A [`Target`] on the wire: a kind and one number. Kinds are bytes that never change meaning;
/// a new kind goes after the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aim {
    pub kind: u8,
    pub arg: u32,
}

/// The wire's kind bytes, one per [`Target`] variant.
mod kind {
    pub const MODE: u8 = 0;
    pub const STAGE: u8 = 1;
    pub const SKIP: u8 = 2;
    pub const SEEK: u8 = 3;
    pub const REPEAT: u8 = 4;
    pub const EFFECTS: u8 = 5;
    pub const ROW: u8 = 6;
    pub const SOURCE: u8 = 7;
    pub const MEMBER: u8 = 8;
    pub const KEY: u8 = 9;
    pub const SEAT: u8 = 10;
    pub const TURNS: u8 = 11;
}

/// A stream's argument: its member's byte, then its source's.
fn key_arg(k: StreamKey) -> u32 {
    u32::from(k.member.0) << 8 | u32::from(k.source.0)
}

fn arg_key(arg: u32) -> Option<StreamKey> {
    let [member, source] = u16::try_from(arg).ok()?.to_be_bytes();
    Some(StreamKey {
        member: MemberIdx(member),
        source: SourceId(source),
    })
}

/// A media key's argument: its byte in `MediaAction`'s own wire order.
const KEYS: [MediaAction; 3] = MediaAction::ALL;

impl Target {
    /// The shot's wire form.
    pub fn aim(self) -> Aim {
        let (kind, arg) = match self {
            Target::Mode => (kind::MODE, 0),
            Target::Stage => (kind::STAGE, 0),
            Target::Skip => (kind::SKIP, 0),
            Target::Seek { permille } => (kind::SEEK, u32::from(permille)),
            Target::Repeat(id) => (kind::REPEAT, id),
            Target::Effects(id) => (kind::EFFECTS, id),
            Target::Row(id) => (kind::ROW, id),
            Target::Source(k) => (kind::SOURCE, key_arg(k)),
            Target::Seat(k) => (kind::SEAT, key_arg(k)),
            Target::Member(m) => (kind::MEMBER, u32::from(m.0)),
            Target::Key(a) => {
                let at = KEYS
                    .iter()
                    .position(|k| *k == a)
                    .expect("every key is listed");
                (kind::KEY, at as u32)
            }
            Target::Turns { pass } => (kind::TURNS, u32::from(pass)),
        };
        Aim { kind, arg }
    }

    /// The target an [`Aim`] names, or `None` for a kind this build does not know or an
    /// argument out of its range. A receiver ignores such a shot.
    pub fn parse(aim: Aim) -> Option<Target> {
        let Aim { kind, arg } = aim;
        Some(match kind {
            kind::MODE if arg == 0 => Target::Mode,
            kind::STAGE if arg == 0 => Target::Stage,
            kind::SKIP if arg == 0 => Target::Skip,
            kind::SEEK => Target::Seek {
                permille: u16::try_from(arg).ok().filter(|p| *p <= MAX_PERMILLE)?,
            },
            kind::REPEAT => Target::Repeat(arg),
            kind::EFFECTS => Target::Effects(arg),
            kind::ROW => Target::Row(arg),
            kind::SOURCE => Target::Source(arg_key(arg)?),
            kind::SEAT => Target::Seat(arg_key(arg)?),
            kind::MEMBER => Target::Member(MemberIdx(u8::try_from(arg).ok()?)),
            kind::KEY => Target::Key(*KEYS.get(usize::try_from(arg).ok()?)?),
            kind::TURNS if arg <= 1 => Target::Turns { pass: arg == 1 },
            _ => return None,
        })
    }

    /// The point on the song line where `p` stands.
    pub fn seek_to(p: &Progress) -> Target {
        let permille = u64::from(p.at_ms) * u64::from(MAX_PERMILLE) / u64::from(p.length_ms.max(1));
        Target::Seek {
            permille: permille.min(u64::from(MAX_PERMILLE)) as u16,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Mode => f.write_str("mode"),
            Target::Stage => f.write_str("stage"),
            Target::Skip => f.write_str("skip"),
            Target::Seek { permille } => write!(f, "seek:{permille}"),
            Target::Repeat(id) => write!(f, "repeat:{id}"),
            Target::Effects(id) => write!(f, "effects:{id}"),
            Target::Row(id) => write!(f, "queue-row:{id}"),
            Target::Source(k) => write!(f, "source:{}/{}", k.member.0, k.source.0),
            Target::Seat(k) => write!(f, "seat:{}/{}", k.member.0, k.source.0),
            Target::Member(m) => write!(f, "member:{}", m.0),
            Target::Key(MediaAction::Previous) => f.write_str("key:previous"),
            Target::Key(MediaAction::PlayPause) => f.write_str("key:play-pause"),
            Target::Key(MediaAction::Next) => f.write_str("key:next"),
            Target::Turns { pass: false } => f.write_str("turns:sequence"),
            Target::Turns { pass: true } => f.write_str("turns:pass"),
        }
    }
}

/// How a click lands: a tap fires once, a drag fires once it settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feel {
    Tap,
    Drag,
}

/// One laser: member `from` hit `target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shot {
    pub from: MemberIdx,
    pub target: Target,
}

/// The shot an intent fires, for an intent `room::apply` took from `from` and that changed the
/// state from `before` to `after`. `None` for an intent that shows on the member's own alien
/// (`SetAvatar`), that changes no aim a shot can name (`SetModeLock`: a shot at the mode says the
/// mode changed), or that the member's app sends on its own: the end of a track, the queue
/// source its engine publishes when its queue takes the stage, and a share it publishes again
/// with new settings. The engine's other intents look like clicks and shoot: `RemoveQueued` for
/// a track it gives up on and `Unpublish` when a capture stops.
pub fn of_intent(
    before: &RoomState,
    after: &RoomState,
    from: MemberIdx,
    intent: &Intent,
) -> Option<(Target, Feel)> {
    let own = |source: SourceId| {
        let key = StreamKey {
            member: from,
            source,
        };
        (source != SourceId::QUEUE).then_some(Target::Source(key))
    };
    let tap = |t: Target| (t, Feel::Tap);
    let drag = |t: Target| (t, Feel::Drag);
    match intent {
        Intent::Publish(s, _) => {
            let new = !before.is_published(StreamKey {
                member: from,
                source: *s,
            });
            own(*s).filter(|_| new).map(tap)
        }
        Intent::Unpublish(s) => own(*s).map(tap),
        Intent::SetMode(_) => match (before.mode, after.mode) {
            (Mode::RoundRobin { .. }, Mode::RoundRobin { .. }) => Some(drag(Target::Mode)),
            _ => Some(tap(Target::Mode)),
        },
        Intent::SetTurns { .. } => match before.mode {
            Mode::RoundRobin { .. } => Some(tap(Target::Turns { pass: false })),
            _ => Some(tap(Target::Mode)),
        },
        Intent::PassTurn => Some(tap(Target::Turns { pass: true })),
        Intent::TakeStage(k) | Intent::LeaveStage(k) => Some(tap(match after.mode {
            Mode::Multi => Target::Seat(*k),
            _ => Target::Stage,
        })),
        Intent::SetSeatLevel { key, .. } => Some(drag(Target::Seat(*key))),
        Intent::Vote(Some(k)) => Some(tap(Target::Source(*k))),
        Intent::Vote(None) => before
            .members
            .get(&from)
            .and_then(|m| m.vote)
            .map(|k| tap(Target::Source(k))),
        Intent::Enqueue { .. } => after
            .queue
            .iter()
            .find(|e| e.id == before.next_queue_id && e.owner == from)
            .map(|e| drag(Target::Row(e.id))),
        Intent::RemoveQueued(id) => Some(tap(Target::Row(*id))),
        Intent::MoveQueued { id, .. } => Some(tap(Target::Row(*id))),
        Intent::Skip(_) => Some(tap(Target::Skip)),
        Intent::SetRepeat { id, .. } => Some(drag(Target::Repeat(*id))),
        Intent::SetEffects { id, .. } => Some(drag(Target::Effects(*id))),
        Intent::SetHeir(Some(m)) => Some(tap(Target::Member(*m))),
        Intent::SetHeir(None) => before.heir.map(|m| tap(Target::Member(m))),
        Intent::TrackEnded { .. } | Intent::SetAvatar(_) | Intent::SetModeLock(_) => None,
    }
}

/// Whether a progress for the track that plays, `after`, is a seek: `before` is where the last
/// progress for the same track says the play stands now. The same length means the same track
/// at the same speed, and a play more than [`DRIFT_MS`] from where it should be jumped. The
/// caller checks that both are for the same play of the same queue entry.
pub fn is_seek(before: &Progress, after: &Progress) -> bool {
    before.length_ms == after.length_ms && u64::from(before.at_ms.abs_diff(after.at_ms)) > DRIFT_MS
}

/// The drags of one member that merge into one shot: every seek, every queue add, each entry's
/// repeat and each entry's effects, each seat's level, and the mode.
fn merge_key(t: Target) -> Target {
    match t {
        Target::Seek { .. } => Target::Seek { permille: 0 },
        Target::Row(_) => Target::Row(0),
        other => other,
    }
}

/// A shot fired and not released yet.
#[derive(Debug, Clone, Copy)]
struct Fired {
    from: MemberIdx,
    peer: PeerId,
    target: Target,
    /// When it is released.
    at_ms: u64,
}

/// A drag waiting for quiet.
#[derive(Debug, Clone, Copy)]
struct Held {
    from: MemberIdx,
    peer: PeerId,
    key: Target,
    /// Its last value.
    target: Target,
    first_ms: u64,
    last_ms: u64,
}

impl Held {
    fn due_ms(&self) -> u64 {
        self.last_ms
            .saturating_add(SETTLE_MS)
            .min(self.first_ms.saturating_add(HOLD_MAX_MS))
    }
}

/// The host's shots on their way out: drags settle, and a burst passes two limits. Each host
/// starts its own, so shots do not outlive it.
#[derive(Debug, Default)]
pub struct Volley {
    /// Taps fired since the last [`Volley::due`], oldest first.
    taps: VecDeque<Fired>,
    /// At most one per member and merge key.
    held: Vec<Held>,
    /// When each member last tapped each target.
    tapped: HashMap<(MemberIdx, Target), u64>,
    /// Each device's limit, as the time its burst is full again. Keyed by device, like the
    /// chatter floor, so leaving and rejoining refills nothing. One full by now is dropped.
    members: HashMap<PeerId, u64>,
    /// The room's limit, the same way.
    room: u64,
}

impl Volley {
    /// Member `from`, on the device `peer`, hit `target`. `from` and `peer` come from the
    /// connection, never from a message. A tap is released at once, unless the member tapped the
    /// same target less than [`REPEAT_MS`] ago. A drag is held until it settles.
    pub fn fire(&mut self, from: MemberIdx, peer: PeerId, target: Target, feel: Feel, now_ms: u64) {
        match feel {
            Feel::Tap => {
                self.tapped
                    .retain(|_, at| now_ms < at.saturating_add(REPEAT_MS));
                if self.tapped.contains_key(&(from, target)) {
                    return;
                }
                self.tapped.insert((from, target), now_ms);
                self.taps.push_back(Fired {
                    from,
                    peer,
                    target,
                    at_ms: now_ms,
                });
            }
            Feel::Drag => {
                let key = merge_key(target);
                match self
                    .held
                    .iter_mut()
                    .find(|h| h.from == from && h.key == key)
                {
                    Some(h) => {
                        h.peer = peer;
                        h.target = target;
                        h.last_ms = now_ms;
                    }
                    None => self.held.push(Held {
                        from,
                        peer,
                        key,
                        target,
                        first_ms: now_ms,
                        last_ms: now_ms,
                    }),
                }
            }
        }
    }

    /// The shots to send now, oldest first. Each passes its member's limit and the room's when it
    /// is released, or is dropped.
    pub fn due(&mut self, now_ms: u64) -> Vec<Shot> {
        let mut out: Vec<Fired> = self.taps.drain(..).collect();
        let (ready, waiting): (Vec<Held>, Vec<Held>) =
            self.held.drain(..).partition(|h| h.due_ms() <= now_ms);
        self.held = waiting;
        out.extend(ready.into_iter().map(|h| Fired {
            from: h.from,
            peer: h.peer,
            target: h.target,
            at_ms: h.due_ms(),
        }));
        out.sort_by_key(|f| f.at_ms);
        let shots = out
            .into_iter()
            .filter(|f| self.admit(f.peer, f.at_ms))
            .map(|f| Shot {
                from: f.from,
                target: f.target,
            })
            .collect();
        self.members.retain(|_, full| *full > now_ms);
        shots
    }

    /// When to call [`Volley::due`] next, or `None` while nothing waits.
    pub fn next_due(&self) -> Option<u64> {
        let taps = self.taps.front().map(|f| f.at_ms);
        let drags = self.held.iter().map(Held::due_ms).min();
        taps.into_iter().chain(drags).min()
    }

    /// Member `from` left or dropped: its drags that wait go with it.
    pub fn leave(&mut self, from: MemberIdx) {
        self.held.retain(|h| h.from != from);
    }

    /// Takes a token from the device's limit and the room's at `at_ms`, or neither when either
    /// is spent. Each limit is a burst, then one token every interval.
    fn admit(&mut self, peer: PeerId, at_ms: u64) -> bool {
        let member = self.members.get(&peer).copied().unwrap_or(0).max(at_ms);
        let room = self.room.max(at_ms);
        if member - at_ms > (MEMBER_BURST - 1) * MEMBER_EVERY_MS
            || room - at_ms > (ROOM_BURST - 1) * ROOM_EVERY_MS
        {
            return false;
        }
        self.members.insert(peer, member + MEMBER_EVERY_MS);
        self.room = room + ROOM_EVERY_MS;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PeerAddr;
    use crate::room::{Effects, ModeKind, Repeat, SourceInfo, SourceKind, apply, join};
    use crate::turns::{Slot, TurnRule};

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    fn peer(i: u8) -> PeerId {
        PeerId([i; 32])
    }

    fn key(member: u8, source: u8) -> StreamKey {
        StreamKey {
            member: m(member),
            source: SourceId(source),
        }
    }

    fn info() -> SourceInfo {
        SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        }
    }

    /// Members 0 (the host), 1 and 2. Member 1 shares source 0.
    fn room() -> RoomState {
        let mut s = RoomState::default();
        for (i, name) in ["ada", "bo", "cy"].into_iter().enumerate() {
            join(&mut s, peer(i as u8), name.into(), PeerAddr::default()).unwrap();
        }
        apply(&mut s, m(1), Intent::Publish(SourceId(0), info()), 0).unwrap();
        s
    }

    /// Applies `intent` from `from`, which must change the state, and returns its shot.
    fn shot(s: &mut RoomState, from: u8, intent: Intent) -> Option<(Target, Feel)> {
        let before = s.clone();
        apply(s, m(from), intent.clone(), 0).unwrap();
        assert_ne!(before.epoch, s.epoch, "{intent:?} changed nothing");
        of_intent(&before, s, m(from), &intent)
    }

    #[test]
    fn each_intent_shoots_at_what_it_changed() {
        use Feel::{Drag, Tap};
        let mut s = room();
        let share = Intent::Publish(SourceId(2), info());
        assert_eq!(
            shot(&mut s, 2, share),
            Some((Target::Source(key(2, 2)), Tap))
        );
        assert_eq!(
            shot(&mut s, 0, Intent::SetMode(ModeKind::Elected)),
            Some((Target::Mode, Tap))
        );
        assert_eq!(
            shot(&mut s, 2, Intent::Vote(Some(key(1, 0)))),
            Some((Target::Source(key(1, 0)), Tap))
        );
        assert_eq!(
            shot(&mut s, 2, Intent::Vote(None)),
            Some((Target::Source(key(1, 0)), Tap)),
            "taking a vote back hits the share it was for"
        );
        let rr = |turn_ms| Intent::SetMode(ModeKind::RoundRobin { turn_ms });
        assert_eq!(shot(&mut s, 0, rr(20_000)), Some((Target::Mode, Tap)));
        assert_eq!(
            shot(&mut s, 0, rr(30_000)),
            Some((Target::Mode, Drag)),
            "only the turn length changed"
        );
        shot(&mut s, 0, Intent::SetMode(ModeKind::Open));
        assert_eq!(
            shot(&mut s, 2, Intent::TakeStage(key(2, 2))),
            Some((Target::Stage, Tap))
        );
        let enqueue = || Intent::Enqueue {
            title: "song".into(),
            duration_ms: None,
        };
        assert_eq!(shot(&mut s, 1, enqueue()), Some((Target::Row(0), Drag)));
        assert_eq!(
            shot(&mut s, 2, enqueue()),
            Some((Target::Row(1), Drag)),
            "the row the sender just added"
        );
        assert_eq!(
            shot(
                &mut s,
                1,
                Intent::SetRepeat {
                    id: 0,
                    repeat: Repeat::Loop
                }
            ),
            Some((Target::Repeat(0), Drag))
        );
        let effects = Effects {
            speed: 150,
            ..Effects::NONE
        };
        assert_eq!(
            shot(&mut s, 0, Intent::SetEffects { id: 0, effects }),
            Some((Target::Effects(0), Drag))
        );
        assert_eq!(
            shot(&mut s, 1, Intent::TakeStage(key(1, SourceId::QUEUE.0))),
            Some((Target::Stage, Tap))
        );
        assert_eq!(shot(&mut s, 2, Intent::Skip(0)), Some((Target::Skip, Tap)));
        assert_eq!(
            shot(&mut s, 2, Intent::RemoveQueued(1)),
            Some((Target::Row(1), Tap))
        );
        assert_eq!(
            shot(&mut s, 0, Intent::SetHeir(Some(m(2)))),
            Some((Target::Member(m(2)), Tap))
        );
        assert_eq!(
            shot(&mut s, 0, Intent::SetHeir(None)),
            Some((Target::Member(m(2)), Tap)),
            "clearing the heir hits the member it was"
        );
        assert_eq!(
            shot(&mut s, 2, Intent::Unpublish(SourceId(2))),
            Some((Target::Source(key(2, 2)), Tap)),
            "stopping a share hits where it was"
        );
        let alien = crate::avatar::Avatar::random([3; 8]);
        assert_eq!(shot(&mut s, 2, Intent::SetAvatar(alien)), None);
    }

    #[test]
    fn round_robin_shoots_at_the_mode_then_at_the_turns() {
        use Feel::Tap;
        let mut s = room();
        let rule = |ms| Intent::SetTurns {
            rule: TurnRule::in_turn(Slot::Time { ms, cut: false }, &[m(0), m(1), m(2)]),
            seed: 0,
        };
        assert_eq!(shot(&mut s, 0, rule(60_000)), Some((Target::Mode, Tap)));
        assert_eq!(
            shot(&mut s, 0, rule(90_000)),
            Some((Target::Turns { pass: false }, Tap)),
            "a new sequence for the next round"
        );
        let on = s.turns.as_ref().and_then(|t| t.on_stage());
        assert_eq!(on, Some(m(1)), "bo's share takes the turn");
        assert_eq!(
            shot(&mut s, 1, Intent::PassTurn),
            Some((Target::Turns { pass: true }, Tap))
        );
    }

    #[test]
    fn a_seat_taken_swapped_set_or_left_hits_that_seat() {
        use Feel::{Drag, Tap};
        let mut s = room();
        assert_eq!(
            shot(&mut s, 0, Intent::SetMode(ModeKind::Multi)),
            Some((Target::Mode, Tap))
        );
        assert_eq!(
            s.stage[0].key,
            key(1, 0),
            "bo's share kept the stage as the first seat"
        );
        assert_eq!(
            shot(&mut s, 1, Intent::LeaveStage(key(1, 0))),
            Some((Target::Seat(key(1, 0)), Tap)),
            "bo leaves: the shot hits where the seat was"
        );
        assert_eq!(
            shot(&mut s, 1, Intent::TakeStage(key(1, 0))),
            Some((Target::Seat(key(1, 0)), Tap)),
            "bo joins again"
        );
        let level = Intent::SetSeatLevel {
            key: key(1, 0),
            level: 40,
        };
        assert_eq!(
            shot(&mut s, 0, level),
            Some((Target::Seat(key(1, 0)), Drag))
        );
        apply(&mut s, m(1), Intent::Publish(SourceId(1), info()), 0).unwrap();
        assert_eq!(
            shot(&mut s, 1, Intent::TakeStage(key(1, 1))),
            Some((Target::Seat(key(1, 1)), Tap)),
            "a swap hits the seat with what is on it now"
        );
        assert_eq!(
            shot(&mut s, 0, Intent::LeaveStage(key(1, 1))),
            Some((Target::Seat(key(1, 1)), Tap)),
            "the host takes bo off"
        );
    }

    #[test]
    fn what_a_members_app_does_on_its_own_fires_nothing() {
        let mut s = room();
        // The engine publishes the queue source when the member's queue takes the stage.
        let queue = Intent::Publish(SourceId::QUEUE, info());
        assert_eq!(shot(&mut s, 1, queue), None);
        assert_eq!(shot(&mut s, 1, Intent::Unpublish(SourceId::QUEUE)), None);
        // A share published again with new settings, such as letting the room press its keys.
        let mut control = info();
        control.remote.guests = true;
        assert_eq!(shot(&mut s, 1, Intent::Publish(SourceId(0), control)), None);
        // The owner's engine ends its track.
        shot(&mut s, 0, Intent::SetMode(ModeKind::Queue));
        apply(&mut s, m(1), Intent::Publish(SourceId::QUEUE, info()), 0).unwrap();
        let enqueue = Intent::Enqueue {
            title: "song".into(),
            duration_ms: None,
        };
        apply(&mut s, m(1), enqueue, 0).unwrap();
        assert_eq!(shot(&mut s, 1, Intent::TrackEnded { id: 0, play: 0 }), None);
    }

    #[test]
    fn a_target_survives_the_wire_and_names_its_element() {
        let cases = [
            (Target::Mode, "mode"),
            (Target::Stage, "stage"),
            (Target::Skip, "skip"),
            (Target::Seek { permille: 0 }, "seek:0"),
            (Target::Seek { permille: 1_000 }, "seek:1000"),
            (Target::Repeat(7), "repeat:7"),
            (Target::Effects(u32::MAX), "effects:4294967295"),
            (Target::Row(42), "queue-row:42"),
            (Target::Source(key(3, SourceId::QUEUE.0)), "source:3/255"),
            (Target::Source(key(15, 0)), "source:15/0"),
            (Target::Member(m(9)), "member:9"),
            (Target::Key(MediaAction::Previous), "key:previous"),
            (Target::Key(MediaAction::PlayPause), "key:play-pause"),
            (Target::Key(MediaAction::Next), "key:next"),
            (Target::Seat(key(2, SourceId::QUEUE.0)), "seat:2/255"),
            (Target::Turns { pass: false }, "turns:sequence"),
            (Target::Turns { pass: true }, "turns:pass"),
        ];
        for (t, name) in cases {
            assert_eq!(Target::parse(t.aim()), Some(t), "{t:?}");
            assert_eq!(t.to_string(), name);
        }
        assert_eq!(
            Target::Source(key(3, 255)).aim(),
            Aim {
                kind: 7,
                arg: 0x03ff
            }
        );
        assert_eq!(
            Target::Seat(key(3, 255)).aim(),
            Aim {
                kind: 10,
                arg: 0x03ff
            }
        );
    }

    #[test]
    fn an_unknown_kind_or_an_argument_out_of_range_aims_at_nothing() {
        let aim = |kind, arg| Target::parse(Aim { kind, arg });
        for kind in 12..=u8::MAX {
            assert_eq!(aim(kind, 0), None, "kind {kind}");
        }
        for kind in [0, 1, 2] {
            assert_eq!(aim(kind, 1), None, "kind {kind} takes no argument");
        }
        assert_eq!(aim(3, 1_001), None, "past the end of the song");
        assert_eq!(aim(3, u32::MAX), None);
        assert_eq!(aim(7, 0x1_0000), None, "more than a member and a source");
        assert_eq!(aim(8, 256), None, "more than a member");
        assert_eq!(aim(9, 3), None, "no fourth key");
        assert_eq!(aim(10, 0x1_0000), None, "more than a member and a source");
        assert_eq!(aim(11, 2), None, "a sequence or a pass");
    }

    #[test]
    fn a_seek_aims_at_its_point_on_the_song_line() {
        let p = |at_ms, length_ms| Progress {
            at_ms,
            length_ms,
            paused: false,
        };
        assert_eq!(
            Target::seek_to(&p(0, 200_000)),
            Target::Seek { permille: 0 }
        );
        assert_eq!(
            Target::seek_to(&p(150_000, 200_000)),
            Target::Seek { permille: 750 }
        );
        assert_eq!(
            Target::seek_to(&p(200_000, 200_000)),
            Target::Seek { permille: 1_000 }
        );
        // A play that jumped more than the drift, on the same track at the same speed.
        assert!(is_seek(&p(10_000, 200_000), &p(150_000, 200_000)));
        assert!(
            is_seek(&p(150_000, 200_000), &p(10_000, 200_000)),
            "back too"
        );
        assert!(!is_seek(&p(10_000, 200_000), &p(11_400, 200_000)), "drift");
        assert!(!is_seek(&p(10_000, 200_000), &p(150_000, 100_000)), "speed");
    }

    #[test]
    fn ten_quick_seeks_fire_one_shot_at_the_last_point() {
        let mut v = Volley::default();
        for i in 0..10u16 {
            let at = u64::from(i) * 85;
            let seek = Target::Seek { permille: i * 100 };
            v.fire(m(1), peer(1), seek, Feel::Drag, at);
            assert_eq!(v.due(at), [], "{at}");
        }
        // Still seeking at 765 ms: the shot goes 1 s after the first.
        assert_eq!(v.next_due(), Some(HOLD_MAX_MS));
        assert_eq!(v.due(HOLD_MAX_MS - 1), []);
        let want = Shot {
            from: m(1),
            target: Target::Seek { permille: 900 },
        };
        assert_eq!(v.due(HOLD_MAX_MS), [want]);
        assert_eq!((v.due(5_000), v.next_due()), (vec![], None));
    }

    #[test]
    fn a_drag_fires_once_it_settles() {
        let mut v = Volley::default();
        v.fire(m(1), peer(1), Target::Repeat(4), Feel::Drag, 0);
        v.fire(m(1), peer(1), Target::Repeat(4), Feel::Drag, 100);
        assert_eq!(v.next_due(), Some(100 + SETTLE_MS));
        assert_eq!(v.due(100 + SETTLE_MS - 1), []);
        assert_eq!(v.due(100 + SETTLE_MS).len(), 1);
    }

    #[test]
    fn drags_merge_by_kind_and_entry() {
        let mut v = Volley::default();
        // Six songs from the Library: one shot at the last row.
        for id in 10..16 {
            v.fire(m(1), peer(1), Target::Row(id), Feel::Drag, 0);
        }
        // Effects on two entries, and another member's seek: three more shots.
        v.fire(m(1), peer(1), Target::Effects(1), Feel::Drag, 0);
        v.fire(m(1), peer(1), Target::Effects(2), Feel::Drag, 0);
        let seek = Target::Seek { permille: 5 };
        v.fire(m(2), peer(2), seek, Feel::Drag, 0);
        let mut got: Vec<String> = v
            .due(SETTLE_MS)
            .iter()
            .map(|s| format!("{} {}", s.from.0, s.target))
            .collect();
        got.sort();
        assert_eq!(
            got,
            ["1 effects:1", "1 effects:2", "1 queue-row:15", "2 seek:5"]
        );
    }

    #[test]
    fn a_tap_repeated_within_a_second_fires_once() {
        let mut v = Volley::default();
        v.fire(m(1), peer(1), Target::Skip, Feel::Tap, 0);
        assert_eq!(v.next_due(), Some(0));
        v.fire(m(1), peer(1), Target::Skip, Feel::Tap, 400);
        assert_eq!(v.due(400).len(), 1);
        v.fire(m(1), peer(1), Target::Skip, Feel::Tap, REPEAT_MS - 1);
        assert_eq!(v.due(REPEAT_MS - 1), []);
        // Another member, or another target, is another shot.
        v.fire(m(2), peer(2), Target::Skip, Feel::Tap, REPEAT_MS - 1);
        v.fire(m(1), peer(1), Target::Stage, Feel::Tap, REPEAT_MS - 1);
        assert_eq!(v.due(REPEAT_MS - 1).len(), 2);
        v.fire(m(1), peer(1), Target::Skip, Feel::Tap, REPEAT_MS);
        assert_eq!(v.due(REPEAT_MS).len(), 1);
    }

    #[test]
    fn a_members_fourth_tap_in_a_burst_is_dropped() {
        let mut v = Volley::default();
        let taps = [Target::Skip, Target::Stage, Target::Mode, Target::Row(1)];
        for t in taps {
            v.fire(m(1), peer(1), t, Feel::Tap, 0);
        }
        let got: Vec<Target> = v.due(0).iter().map(|s| s.target).collect();
        assert_eq!(got, &taps[..3]);
        // Dropped, not queued: nothing waits.
        assert_eq!(v.next_due(), None);
        // One token back every 0.7 s.
        v.fire(
            m(1),
            peer(1),
            Target::Row(2),
            Feel::Tap,
            MEMBER_EVERY_MS - 1,
        );
        assert_eq!(v.due(MEMBER_EVERY_MS - 1), []);
        v.fire(m(1), peer(1), Target::Row(3), Feel::Tap, MEMBER_EVERY_MS);
        assert_eq!(v.due(MEMBER_EVERY_MS).len(), 1);
    }

    #[test]
    fn a_member_that_leaves_and_comes_back_gets_no_new_burst() {
        let mut v = Volley::default();
        for t in [Target::Skip, Target::Stage, Target::Mode] {
            v.fire(m(1), peer(1), t, Feel::Tap, 0);
        }
        assert_eq!(v.due(0).len(), 3);
        // The same device back under another index.
        v.fire(m(4), peer(1), Target::Row(1), Feel::Tap, 10);
        assert_eq!(v.due(10), []);
        // Another device under the old index starts full.
        v.fire(m(1), peer(9), Target::Row(1), Feel::Tap, 10);
        assert_eq!(v.due(10).len(), 1);
    }

    #[test]
    fn sixteen_skips_at_once_fire_six_then_more_as_the_room_refills() {
        let mut v = Volley::default();
        let all_skip = |v: &mut Volley, at| {
            for i in 0..16 {
                v.fire(m(i), peer(i), Target::Skip, Feel::Tap, at);
            }
            v.due(at)
        };
        let first = all_skip(&mut v, 0);
        let from: Vec<u8> = first.iter().map(|s| s.from.0).collect();
        assert_eq!(from, [0, 1, 2, 3, 4, 5], "the first six, oldest first");
        // A second later the room has four more.
        assert_eq!(all_skip(&mut v, 1_000).len(), ROOM_PER_S as usize);
        assert_eq!(v.next_due(), None, "the rest were dropped");
    }

    #[test]
    fn leaving_drops_the_members_drags_that_wait() {
        let mut v = Volley::default();
        v.fire(m(1), peer(1), Target::Seek { permille: 3 }, Feel::Drag, 0);
        v.fire(m(2), peer(2), Target::Mode, Feel::Drag, 0);
        v.leave(m(1));
        let got = v.due(HOLD_MAX_MS);
        assert_eq!(
            got,
            [Shot {
                from: m(2),
                target: Target::Mode
            }]
        );
    }
}
