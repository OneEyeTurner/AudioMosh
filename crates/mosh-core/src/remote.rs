//! Room control: a member presses Next, Previous or Play/Pause on the live share on stage, and the
//! sharer's own player does it, so everyone hears the next song.
//!
//! A press goes from the member to the host, which checks it with a [`Desk`] and forwards it to
//! the sharer only, stamped with the sender's real index. The sharer runs it on the players of
//! that share alone, through its hand-off task (see `handoff`), and answers. The host passes the
//! answer to the member who pressed, and to nobody else.
//!
//! Who may press: the sharer and the host always, a guest only when the sharer lets the room
//! control its player ([`Remote::guests`], off by default). A press carries a fixed action, never
//! a name or a path. Each member has a rate limit, and each share takes one press a second, so two
//! friends who press Next together skip one song. No I/O: time enters as `now_ms`.

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::ids::{MemberIdx, PeerId, SourceId, StreamKey};
use crate::room::RoomState;

/// A member's presses: a burst of this many...
pub const PRESS_BURST: u64 = 5;
/// ...then one every this long.
pub const PRESS_EVERY_MS: u64 = 2_000;
/// A share takes at most one press this often, from anyone.
pub const SHARE_GAP_MS: u64 = 1_000;
/// A press the sharer has not answered by then gets [`MediaResult::NoAnswer`].
pub const PRESS_TIMEOUT_MS: u64 = 8_000;
/// Presses the host waits on at once. One more drops the oldest, answered
/// [`MediaResult::NoAnswer`] by the next [`Desk::expire`].
pub const MAX_PENDING: usize = 32;
/// Rate limits the host keeps before it forgets those that refilled.
const MAX_LIMITS: usize = 64;

/// A media key the room may press on a live share's player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaAction {
    Next,
    Previous,
    PlayPause,
}

impl MediaAction {
    pub const ALL: [MediaAction; 3] = [
        MediaAction::Next,
        MediaAction::Previous,
        MediaAction::PlayPause,
    ];
}

/// What the share's player can do right now, as the sharer reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Can {
    pub next: bool,
    pub previous: bool,
    pub play_pause: bool,
}

impl Can {
    pub fn allows(self, action: MediaAction) -> bool {
        match action {
            MediaAction::Next => self.next,
            MediaAction::Previous => self.previous,
            MediaAction::PlayPause => self.play_pause,
        }
    }
}

/// A share's room control, part of its `SourceInfo`: what its player can do, and whether guests
/// may use it. The sharer keeps both up to date. The default offers nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Remote {
    pub can: Can,
    /// The sharer lets guests control its player: "Let the room control my player". The host and
    /// the sharer may whatever this says.
    pub guests: bool,
}

/// How a press went. The host answers the first five itself; the sharer answers the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaResult {
    /// The player did it.
    Done,
    /// The stream is not the live share on stage, or stopped being it before the press ran.
    NotOnStage,
    /// The sharer lets only the host control its player.
    NotAllowed,
    /// The player cannot do that now.
    Unsupported,
    /// Too many presses: from this member, or on this share within the last second, or one runs.
    TooFast,
    /// The sharer or its player did not answer in time, or the sharer is reconnecting.
    NoAnswer,
    /// The share has no player to control now.
    NoPlayer,
    /// The player said no.
    Refused,
}

/// Whether the host would forward `from`'s press of `action` on `key`, rate limits aside. The
/// stage bar offers a key exactly when this holds (`controls::stage_controls`).
pub fn may_press(
    state: &RoomState,
    from: MemberIdx,
    key: StreamKey,
    action: MediaAction,
) -> Result<(), MediaResult> {
    if !state.members.contains_key(&from) {
        return Err(MediaResult::NotAllowed);
    }
    // By source, not by the kind a member claims: the queue source is a file, not a player.
    if !state.on_stage(key) || key.source == SourceId::QUEUE {
        return Err(MediaResult::NotOnStage);
    }
    let sharer = state.members.get(&key.member);
    let Some((sharer, info)) = sharer.and_then(|m| Some((m, m.sources.get(&key.source)?))) else {
        return Err(MediaResult::NotOnStage);
    };
    if from != key.member && from != state.host && !info.remote.guests {
        return Err(MediaResult::NotAllowed);
    }
    if !info.remote.can.allows(action) {
        return Err(MediaResult::Unsupported);
    }
    if sharer.is_away() {
        return Err(MediaResult::NoAnswer);
    }
    Ok(())
}

/// A press the host sends on, to the sharer only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forward {
    /// The sharer echoes it in its answer.
    pub id: u32,
    /// The sharer: the stage stream's member.
    pub to: MemberIdx,
    pub source: SourceId,
    /// Who pressed, stamped by the host from the connection.
    pub from: MemberIdx,
    pub action: MediaAction,
}

/// An answer the host passes to the member who pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answered {
    pub to: MemberIdx,
    pub key: StreamKey,
    pub action: MediaAction,
    pub result: MediaResult,
}

#[derive(Debug, Clone)]
struct Pending {
    id: u32,
    from: MemberIdx,
    from_peer: PeerId,
    key: StreamKey,
    sharer_peer: PeerId,
    action: MediaAction,
    at_ms: u64,
}

/// The host's side of room control: permission, rate limits, and the presses that wait for their
/// answer. One per host. A new host starts with an empty one, so a press in flight when the host
/// changes gets no answer at all: whatever shows it as waiting gives up after
/// [`PRESS_TIMEOUT_MS`] on its own.
#[derive(Debug, Default)]
pub struct Desk {
    next_id: u32,
    pending: VecDeque<Pending>,
    /// Pushed out by a full table, to answer `NoAnswer` at the next [`Desk::expire`].
    dropped: Vec<Pending>,
    /// Each member's limit, by key, so a member that leaves and joins again keeps it: the time
    /// its burst is back to full plus [`PRESS_EVERY_MS`] (a GCRA).
    limits: BTreeMap<PeerId, u64>,
    /// When each share last took a press.
    shares: BTreeMap<StreamKey, u64>,
}

impl Desk {
    /// A desk whose press ids start at `first_id`. Each host draws it at random, so an answer
    /// the sharer meant for the last host's press cannot match one of this host's.
    pub fn new(first_id: u32) -> Desk {
        Desk {
            next_id: first_id,
            ..Desk::default()
        }
    }

    /// Checks `from`'s press and, when it passes, notes it and says where it goes. Every press
    /// counts against its sender's limit, refused or not.
    pub fn press(
        &mut self,
        state: &RoomState,
        from: MemberIdx,
        key: StreamKey,
        action: MediaAction,
        now_ms: u64,
    ) -> Result<Forward, MediaResult> {
        let from_peer = state
            .members
            .get(&from)
            .ok_or(MediaResult::NotAllowed)?
            .peer;
        self.take(from_peer, now_ms)?;
        may_press(state, from, key, action)?;
        if self
            .shares
            .get(&key)
            .is_some_and(|at| now_ms < at.saturating_add(SHARE_GAP_MS))
        {
            return Err(MediaResult::TooFast);
        }
        self.shares.insert(key, now_ms);
        self.shares
            .retain(|_, at| now_ms < at.saturating_add(SHARE_GAP_MS));
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        if self.pending.len() >= MAX_PENDING {
            self.dropped.extend(self.pending.pop_front());
        }
        self.pending.push_back(Pending {
            id,
            from,
            from_peer,
            key,
            sharer_peer: state.members[&key.member].peer,
            action,
            at_ms: now_ms,
        });
        Ok(Forward {
            id,
            to: key.member,
            source: key.source,
            from,
            action,
        })
    }

    /// The sharer `from` answered press `id`. `None` unless that press went to `from`, from the
    /// same device, and its member is still in the room: an answer that matches nothing, from
    /// anyone, reaches no one.
    pub fn answer(
        &mut self,
        state: &RoomState,
        from: MemberIdx,
        id: u32,
        result: MediaResult,
    ) -> Option<Answered> {
        let peer_of = |m: MemberIdx| state.members.get(&m).map(|m| m.peer);
        let at = self
            .pending
            .iter()
            .position(|p| p.id == id && p.key.member == from)?;
        if peer_of(from) != Some(self.pending[at].sharer_peer) {
            return None;
        }
        let p = self.pending.remove(at)?;
        (peer_of(p.from) == Some(p.from_peer)).then_some(Answered {
            to: p.from,
            key: p.key,
            action: p.action,
            result,
        })
    }

    /// The presses whose sharer did not answer in time, and those a full table pushed out,
    /// answered `NoAnswer`, for members still in the room.
    pub fn expire(&mut self, state: &RoomState, now_ms: u64) -> Vec<Answered> {
        let mut out = Vec::new();
        let mut gone = std::mem::take(&mut self.dropped);
        while self
            .pending
            .front()
            .is_some_and(|p| now_ms >= p.at_ms.saturating_add(PRESS_TIMEOUT_MS))
        {
            gone.extend(self.pending.pop_front());
        }
        for p in gone {
            if state.members.get(&p.from).map(|m| m.peer) == Some(p.from_peer) {
                out.push(Answered {
                    to: p.from,
                    key: p.key,
                    action: p.action,
                    result: MediaResult::NoAnswer,
                });
            }
        }
        out
    }

    /// The member's rate limit: a burst of [`PRESS_BURST`], then one every [`PRESS_EVERY_MS`].
    fn take(&mut self, peer: PeerId, now_ms: u64) -> Result<(), MediaResult> {
        let tolerance = (PRESS_BURST - 1) * PRESS_EVERY_MS;
        let tat = self.limits.get(&peer).copied().unwrap_or(0).max(now_ms);
        if tat - now_ms > tolerance {
            return Err(MediaResult::TooFast);
        }
        if self.limits.len() >= MAX_LIMITS && !self.limits.contains_key(&peer) {
            // A limit back to full says nothing a fresh one would not.
            self.limits.retain(|_, t| *t > now_ms);
        }
        self.limits.insert(peer, tat + PRESS_EVERY_MS);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PeerAddr;
    use crate::room::{Intent, SourceInfo, SourceKind, apply, join, leave};

    const ALL_CAN: Can = Can {
        next: true,
        previous: true,
        play_pause: true,
    };

    fn key(m: u8, s: u8) -> StreamKey {
        StreamKey {
            member: MemberIdx(m),
            source: SourceId(s),
        }
    }

    fn share(s: &mut RoomState, who: u8, src: u8, remote: Remote) {
        let info = SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote,
        };
        apply(s, MemberIdx(who), Intent::Publish(SourceId(src), info), 0).unwrap();
    }

    /// Members 0 (the host), 1 (the sharer, on stage) and 2.
    fn room(guests: bool) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..3 {
            join(
                &mut s,
                PeerId([i; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        share(
            &mut s,
            1,
            0,
            Remote {
                can: ALL_CAN,
                guests,
            },
        );
        assert_eq!(
            s.first_seat(),
            Some(key(1, 0)),
            "Open mode stages the first share"
        );
        s
    }

    #[test]
    fn the_host_and_the_sharer_may_always_and_guests_only_when_the_sharer_lets_them() {
        let closed = room(false);
        for a in MediaAction::ALL {
            assert_eq!(may_press(&closed, MemberIdx(0), key(1, 0), a), Ok(()));
            assert_eq!(may_press(&closed, MemberIdx(1), key(1, 0), a), Ok(()));
            assert_eq!(
                may_press(&closed, MemberIdx(2), key(1, 0), a),
                Err(MediaResult::NotAllowed)
            );
        }
        let open = room(true);
        for a in MediaAction::ALL {
            assert_eq!(may_press(&open, MemberIdx(2), key(1, 0), a), Ok(()));
        }
    }

    #[test]
    fn only_the_live_share_on_stage_takes_a_press() {
        let mut s = room(true);
        share(
            &mut s,
            2,
            1,
            Remote {
                can: ALL_CAN,
                guests: true,
            },
        );
        assert_eq!(s.first_seat(), Some(key(1, 0)));
        assert_eq!(
            may_press(&s, MemberIdx(0), key(2, 1), MediaAction::Next),
            Err(MediaResult::NotOnStage),
            "a share off stage"
        );
        assert_eq!(
            may_press(&s, MemberIdx(0), key(1, 7), MediaAction::Next),
            Err(MediaResult::NotOnStage),
            "a share that does not exist"
        );
        // A queue source on stage is a file on its owner's machine, whatever it claims.
        share(
            &mut s,
            1,
            SourceId::QUEUE.0,
            Remote {
                can: ALL_CAN,
                guests: true,
            },
        );
        // Only its owner puts a queue on stage, and only while it has a track.
        let title = "song".into();
        let enqueue = Intent::Enqueue {
            title,
            duration_ms: None,
        };
        apply(&mut s, MemberIdx(1), enqueue, 0).unwrap();
        apply(
            &mut s,
            MemberIdx(1),
            Intent::TakeStage(key(1, SourceId::QUEUE.0)),
            0,
        )
        .unwrap();
        assert_eq!(s.first_seat(), Some(key(1, SourceId::QUEUE.0)));
        assert_eq!(
            may_press(
                &s,
                MemberIdx(0),
                key(1, SourceId::QUEUE.0),
                MediaAction::Next
            ),
            Err(MediaResult::NotOnStage)
        );
    }

    #[test]
    fn a_key_the_player_cannot_do_is_refused() {
        let mut s = room(true);
        let can = Can {
            next: true,
            ..Can::default()
        };
        share(&mut s, 1, 0, Remote { can, guests: true });
        assert_eq!(
            may_press(&s, MemberIdx(2), key(1, 0), MediaAction::Next),
            Ok(())
        );
        for a in [MediaAction::Previous, MediaAction::PlayPause] {
            assert_eq!(
                may_press(&s, MemberIdx(0), key(1, 0), a),
                Err(MediaResult::Unsupported)
            );
        }
    }

    #[test]
    fn a_sharer_that_is_away_cannot_answer() {
        let mut s = room(true);
        crate::room::away(&mut s, MemberIdx(1), 20_000);
        assert_eq!(
            may_press(&s, MemberIdx(0), key(1, 0), MediaAction::Next),
            Err(MediaResult::NoAnswer)
        );
    }

    #[test]
    fn a_press_goes_to_the_sharer_only_stamped_with_the_real_sender() {
        let s = room(true);
        let mut desk = Desk::default();
        let f = desk
            .press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, 0)
            .unwrap();
        assert_eq!(
            (f.to, f.source, f.from, f.action),
            (MemberIdx(1), SourceId(0), MemberIdx(2), MediaAction::Next)
        );
    }

    #[test]
    fn a_share_takes_one_press_a_second_so_two_friends_skip_one_song() {
        let s = room(true);
        let mut desk = Desk::default();
        assert!(
            desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, 0)
                .is_ok()
        );
        assert_eq!(
            desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, 400),
            Err(MediaResult::TooFast)
        );
        assert!(
            desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, SHARE_GAP_MS)
                .is_ok()
        );
    }

    #[test]
    fn a_member_that_keeps_pressing_runs_out_and_refills_slowly() {
        let s = room(true);
        let mut desk = Desk::default();
        let mut forwarded = 0;
        let mut now = 0;
        // One press a second: the share gap passes every one, the member's limit does not.
        let refused_at = loop {
            match desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, now) {
                Ok(_) => forwarded += 1,
                Err(MediaResult::TooFast) => break now,
                Err(e) => panic!("{e:?}"),
            }
            now += SHARE_GAP_MS;
            assert!(now < 60_000, "never limited");
        };
        assert!(forwarded > PRESS_BURST as usize, "the burst comes first");
        // Another member is not limited by this one.
        assert!(
            desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, refused_at)
                .is_ok()
        );
        // Pressing on once a second, the limited member gets one press per refill.
        let passed = (1..=10)
            .map(|i| refused_at + i * SHARE_GAP_MS)
            .filter(|&now| {
                desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, now)
                    .is_ok()
            })
            .count() as u64;
        assert_eq!(passed, 10 * SHARE_GAP_MS / PRESS_EVERY_MS);
    }

    #[test]
    fn refused_presses_count_too_and_a_rejoin_keeps_the_limit() {
        let mut s = room(false);
        let mut desk = Desk::default();
        for i in 0..PRESS_BURST {
            assert_eq!(
                desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, i),
                Err(MediaResult::NotAllowed)
            );
        }
        assert_eq!(
            desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, PRESS_BURST),
            Err(MediaResult::TooFast)
        );
        // The same device leaves and comes back, at another index: its limit stays.
        leave(&mut s, MemberIdx(2));
        let back = join(&mut s, PeerId([2; 32]), "m2".into(), PeerAddr::default()).unwrap();
        assert_eq!(
            desk.press(&s, back, key(1, 0), MediaAction::Next, PRESS_BURST + 1),
            Err(MediaResult::TooFast)
        );
    }

    #[test]
    fn an_answer_reaches_only_the_member_who_pressed_and_only_from_the_sharer() {
        let s = room(true);
        let mut desk = Desk::default();
        let f = desk
            .press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, 0)
            .unwrap();
        assert_eq!(
            desk.answer(&s, MemberIdx(0), f.id, MediaResult::Done),
            None,
            "the host is not the sharer"
        );
        assert_eq!(
            desk.answer(&s, MemberIdx(1), f.id.wrapping_add(1), MediaResult::Done),
            None,
            "no such press"
        );
        assert_eq!(
            desk.answer(&s, MemberIdx(1), f.id, MediaResult::Refused),
            Some(Answered {
                to: MemberIdx(2),
                key: key(1, 0),
                action: MediaAction::Next,
                result: MediaResult::Refused,
            })
        );
        assert_eq!(
            desk.answer(&s, MemberIdx(1), f.id, MediaResult::Done),
            None,
            "answered once"
        );
    }

    #[test]
    fn an_answer_for_a_member_who_left_or_from_a_new_holder_of_the_index_goes_nowhere() {
        let mut s = room(true);
        let mut desk = Desk::default();
        let f = desk
            .press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, 0)
            .unwrap();
        leave(&mut s, MemberIdx(2));
        assert_eq!(desk.answer(&s, MemberIdx(1), f.id, MediaResult::Done), None);

        let mut s = room(true);
        let f = desk
            .press(&s, MemberIdx(2), key(1, 0), MediaAction::Next, 5_000)
            .unwrap();
        leave(&mut s, MemberIdx(1));
        let other = join(&mut s, PeerId([9; 32]), "m9".into(), PeerAddr::default()).unwrap();
        assert_eq!(other, MemberIdx(1), "a new device takes the sharer's index");
        assert_eq!(desk.answer(&s, other, f.id, MediaResult::Done), None);
    }

    #[test]
    fn a_press_with_no_answer_times_out_for_its_member() {
        let s = room(true);
        let mut desk = Desk::default();
        desk.press(&s, MemberIdx(2), key(1, 0), MediaAction::PlayPause, 100)
            .unwrap();
        assert!(desk.expire(&s, 100 + PRESS_TIMEOUT_MS - 1).is_empty());
        assert_eq!(
            desk.expire(&s, 100 + PRESS_TIMEOUT_MS),
            vec![Answered {
                to: MemberIdx(2),
                key: key(1, 0),
                action: MediaAction::PlayPause,
                result: MediaResult::NoAnswer,
            }]
        );
        assert!(desk.expire(&s, 100 + 2 * PRESS_TIMEOUT_MS).is_empty());
    }

    #[test]
    fn waiting_presses_are_capped() {
        let s = room(true);
        let mut desk = Desk::default();
        for i in 0..(MAX_PENDING as u64 + 3) {
            // The host may press as often as the share takes it; its limit refills meanwhile.
            let now = i * PRESS_EVERY_MS;
            desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, now)
                .unwrap();
            assert!(desk.pending.len() <= MAX_PENDING);
        }
        assert_eq!(desk.pending.front().map(|p| p.id), Some(3));
        // The three pushed out hear NoAnswer at once, not after the timeout.
        let gone = desk.expire(&s, 0);
        assert_eq!(gone.len(), 3);
        assert!(
            gone.iter()
                .all(|a| a.to == MemberIdx(0) && a.result == MediaResult::NoAnswer)
        );
        assert!(desk.expire(&s, 0).is_empty());
    }

    #[test]
    fn each_host_counts_its_presses_from_its_own_start() {
        let s = room(true);
        let mut desk = Desk::new(u32::MAX);
        let first = desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, 0);
        let second = desk.press(&s, MemberIdx(0), key(1, 0), MediaAction::Next, SHARE_GAP_MS);
        assert_eq!(first.unwrap().id, u32::MAX);
        assert_eq!(second.unwrap().id, 0, "wraps");
        // An answer to an id this desk never gave reaches no one.
        assert_eq!(desk.answer(&s, MemberIdx(1), 7, MediaResult::Done), None);
    }
    #[test]
    fn in_multi_a_press_goes_to_any_seat_and_not_to_a_share_without_one() {
        use crate::room::ModeKind;
        let mut s = room(false);
        share(
            &mut s,
            2,
            0,
            Remote {
                can: ALL_CAN,
                guests: false,
            },
        );
        apply(&mut s, MemberIdx(0), Intent::SetMode(ModeKind::Multi), 0).unwrap();
        assert_eq!(
            may_press(&s, MemberIdx(0), key(2, 0), MediaAction::Next),
            Err(MediaResult::NotOnStage),
            "member 2's share was live already and has no seat"
        );
        apply(&mut s, MemberIdx(2), Intent::TakeStage(key(2, 0)), 0).unwrap();
        for who in [0, 1, 2] {
            let want = if who == 2 || who == 0 {
                Ok(())
            } else {
                Err(MediaResult::NotAllowed)
            };
            assert_eq!(
                may_press(&s, MemberIdx(who), key(2, 0), MediaAction::Next),
                want,
                "{who}"
            );
        }
        assert_eq!(
            may_press(&s, MemberIdx(0), key(1, 0), MediaAction::Next),
            Ok(()),
            "the first seat too"
        );
        apply(&mut s, MemberIdx(2), Intent::LeaveStage(key(2, 0)), 0).unwrap();
        assert_eq!(
            may_press(&s, MemberIdx(2), key(2, 0), MediaAction::Next),
            Err(MediaResult::NotOnStage)
        );
    }
}
