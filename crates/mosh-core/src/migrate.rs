//! Rules for moving a room to a new host. Pure: no I/O, no clocks.
//!
//! A member checks every new host against its trusted state, the last snapshot it got from a host
//! it was connected to. See `docs/design/host-migration.md`.

use std::collections::BTreeSet;

use crate::ids::{MemberIdx, PeerId, RoomId};
use crate::room::{RoomState, succession};

/// The most a term may rise between the state a member trusts and one it accepts. Terms rise by
/// one per host change, so an honest room stays well within this, and nobody can push the term to
/// `u64::MAX`.
pub const MAX_TERM_STEP: u64 = 16;

/// Whether a member that trusts `trusted` takes `offered`, the state in a Welcome from the endpoint
/// `dialed`, as its room. `me` is the member's own key and `you` the index the Welcome gave it.
///
/// - `dialed`, whose key the transport verified, must be a member of `trusted`, so a stranger can
///   never become the host.
/// - `offered` must name `dialed` as its host.
/// - `offered.term` must be at least `trusted.term`, so an old host cannot take the room back, and
///   at most [`MAX_TERM_STEP`] above it. A member dials only after it lost or left its host, so
///   another host at the same term is the room to join whatever its key.
/// - `offered` must list `me` at `you`.
/// - `offered` must be the same room, so a member that went on to host a room of its own cannot
///   pull the others into it.
pub fn accepts(
    trusted: &RoomState,
    dialed: PeerId,
    me: PeerId,
    you: MemberIdx,
    offered: &RoomState,
) -> bool {
    let known = trusted.members.values().any(|m| m.peer == dialed);
    let hosts = offered
        .members
        .get(&offered.host)
        .is_some_and(|m| m.peer == dialed);
    let term = (trusted.term..=trusted.term.saturating_add(MAX_TERM_STEP)).contains(&offered.term);
    let lists_me = offered.members.get(&you).is_some_and(|m| m.peer == me);
    let same = offered.id == trusted.id;
    known && hosts && term && lists_me && same
}

/// One candidate's turn in a search, and the turn for the members behind.
pub const DIAL_MS: u64 = 4_000;
/// No promotion before a search has run this long, so a short blip at the host does not move the
/// room. Longer than the turn on the host that was lost.
pub const SETTLE_MS: u64 = 5_000;
/// How long a member looks for the room before the room ends for it.
pub const SEARCH_MS: u64 = 60_000;

/// What a dial in a search came to, short of a Welcome the searcher took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The member refused the connection: it is a guest still connected to a host, so a live host
    /// exists.
    Refused,
    /// The member is searching too and will not host for this dial.
    NotHosting,
    /// No answer, a failed handshake, or a Welcome the searcher refused.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Dialing `candidates[i]`, alone, until the turn ends or it refuses.
    Candidate(usize),
    /// Dialing every member behind, all at once, for one turn.
    Behind,
}

/// A member's search for its room after it lost its host, as a pure state machine: the engine dials
/// [`Search::targets`] and reports each [`Answer`], takes the first Welcome that passes
/// [`accepts`], and asks [`Search::may_promote`] when a member dials it.
///
/// Each round dials the lost host, then each member ahead in the line, a turn each. A refusal ends
/// a turn at once. After each round the member also dials every member behind it for one turn,
/// which finds a host that a stale heir hid. Those members answer only if they host.
#[derive(Debug, Clone)]
pub struct Search {
    me: MemberIdx,
    my_key: PeerId,
    line: Vec<MemberIdx>,
    keys: Vec<(MemberIdx, PeerId)>,
    candidates: Vec<MemberIdx>,
    behind: Vec<MemberIdx>,
    /// The members that only listen. None is in the line, and each counts as behind it.
    listeners: BTreeSet<MemberIdx>,
    started_ms: u64,
    phase: Phase,
    turn_end: u64,
    /// A candidate refused in the round under way.
    refused: bool,
    /// The last completed round had every candidate fail and none refuse, and no member behind has
    /// refused since.
    clean: bool,
    /// Members behind that answered `NotHosting` in this turn behind. They are not dialed again
    /// until the next turn behind, so no dial of this member can promote them, and a dial from them
    /// does not cross one.
    declined: BTreeSet<MemberIdx>,
    /// The first turn goes to a host that was just handed the room, which refuses connections
    /// until it has read the hand-off. Its refusals do not end that turn.
    patient: bool,
}

impl Search {
    /// `me` must be a guest of `trusted`.
    pub fn new(trusted: &RoomState, me: MemberIdx, now_ms: u64) -> Search {
        let line = succession(trusted);
        let at = line.iter().position(|&m| m == me).unwrap_or(line.len());
        let candidates = std::iter::once(trusted.host)
            .chain(line[..at].iter().copied())
            .filter(|&m| m != me)
            .collect();
        let behind = line.get(at + 1..).unwrap_or_default().to_vec();
        let keys = trusted.members.iter().map(|(&i, m)| (i, m.peer)).collect();
        let listeners = trusted
            .members
            .iter()
            .filter(|(_, m)| m.listen_only)
            .map(|(&i, _)| i)
            .collect();
        Search {
            me,
            my_key: trusted.members.get(&me).map_or(PeerId([0; 32]), |m| m.peer),
            line,
            keys,
            candidates,
            behind,
            listeners,
            started_ms: now_ms,
            phase: Phase::Candidate(0),
            turn_end: now_ms.saturating_add(DIAL_MS),
            refused: false,
            clean: false,
            declined: BTreeSet::new(),
            patient: false,
        }
    }

    /// A search after a graceful hand-off: `trusted` names the new host, which gets the first
    /// turn. It refuses connections until it has read the hand-off, so its refusals do not end
    /// that turn.
    pub fn handed_off(trusted: &RoomState, me: MemberIdx, now_ms: u64) -> Search {
        Search {
            patient: true,
            ..Search::new(trusted, me, now_ms)
        }
    }

    /// The lost host, then the members ahead in the line.
    pub fn candidates(&self) -> &[MemberIdx] {
        &self.candidates
    }

    /// The members behind in the line.
    pub fn behind(&self) -> &[MemberIdx] {
        &self.behind
    }

    /// The members to keep dialing now.
    pub fn targets(&self) -> Vec<MemberIdx> {
        match self.phase {
            Phase::Candidate(i) => vec![self.candidates[i]],
            Phase::Behind => self
                .behind
                .iter()
                .copied()
                .filter(|m| !self.declined.contains(m))
                .collect(),
        }
    }

    /// When the current turn ends.
    pub fn turn_end(&self) -> u64 {
        self.turn_end
    }

    /// Whether the search ran out of time, and the room ends for this member.
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.started_ms) >= SEARCH_MS
    }

    /// Ends the turns that ran out by `now_ms`.
    pub fn tick(&mut self, now_ms: u64) {
        while now_ms >= self.turn_end {
            self.advance(now_ms);
        }
    }

    pub fn answer(&mut self, who: MemberIdx, answer: Answer, now_ms: u64) {
        match (self.phase, answer) {
            (Phase::Candidate(0), Answer::Refused) if self.patient => {}
            (Phase::Candidate(i), Answer::Refused) if self.candidates[i] == who => {
                self.refused = true;
                self.advance(now_ms);
            }
            // A dial can come back after its turn. A refusal still means a host is alive.
            (Phase::Candidate(_), Answer::Refused) if self.knows(who) => self.refused = true,
            (Phase::Behind, Answer::Refused) if self.knows(who) => {
                // A member that refuses still has a host, so one is alive somewhere.
                self.clean = false;
            }
            (Phase::Behind, Answer::NotHosting) if self.behind.contains(&who) => {
                self.declined.insert(who);
            }
            _ => {}
        }
    }

    /// Whether to become the host for a dial from `dialer`, a member of the trusted state whose key
    /// the transport verified:
    ///
    /// - `dialer` is behind this member in its line, or only listens while this member is in it,
    /// - in the last round every candidate failed and none refused, and none has refused in the
    ///   round under way,
    /// - the search has run for [`SETTLE_MS`], and
    /// - if this member is dialing `dialer` too, the two dials cross, and only the lower key
    ///   promotes. Two members whose snapshots disagree about the heir can each see the other as
    ///   behind, and this keeps them from promoting on each other's dials.
    pub fn may_promote(&self, dialer: MemberIdx, now_ms: u64) -> bool {
        let pos = |m: MemberIdx| self.line.iter().position(|&x| x == m);
        let behind = pos(self.me).is_some_and(|mine| {
            self.listeners.contains(&dialer) || pos(dialer).is_some_and(|theirs| theirs > mine)
        });
        let settled = now_ms.saturating_sub(self.started_ms) >= SETTLE_MS;
        let crossing = self.targets().contains(&dialer);
        let key = self
            .keys
            .iter()
            .find(|(i, _)| *i == dialer)
            .map(|(_, k)| *k);
        let wins = !crossing || key.is_some_and(|k| self.my_key < k);
        behind && self.clean && !self.refused && settled && wins
    }

    /// Whether `who` is a candidate or a member behind.
    fn knows(&self, who: MemberIdx) -> bool {
        self.candidates.contains(&who) || self.behind.contains(&who)
    }

    fn advance(&mut self, now_ms: u64) {
        self.patient = false;
        self.turn_end = now_ms.saturating_add(DIAL_MS);
        self.phase = match self.phase {
            Phase::Candidate(i) if i + 1 < self.candidates.len() => Phase::Candidate(i + 1),
            Phase::Candidate(_) => {
                self.clean = !self.refused;
                self.refused = false;
                self.declined.clear();
                if self.behind.is_empty() {
                    Phase::Candidate(0)
                } else {
                    Phase::Behind
                }
            }
            Phase::Behind => Phase::Candidate(0),
        };
    }
}

/// Whether a host at term `a.0` with key `a.1` outranks one at `b`: the higher term wins, and at
/// equal terms the lower key.
pub fn outranks(a: (u64, PeerId), b: (u64, PeerId)) -> bool {
    a.0 > b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// Whether a host with no connected guest steps down for `Claim { term }` from `claimant`, a
/// member it dialed: the claim outranks it and is at most [`MAX_TERM_STEP`] above its term.
pub fn yields(own: &RoomState, own_key: PeerId, term: u64, claimant: PeerId) -> bool {
    term <= own.term.saturating_add(MAX_TERM_STEP)
        && outranks((term, claimant), (own.term, own_key))
}

/// Whether a host of the room `room` that stepped down for `Claim { term }` from `claimant` takes
/// `offered`, the state in the claimant's Welcome: it is the same room, the claimant hosts it, at
/// least at the claimed term, and it lists `me` at `you`.
pub fn accepts_claim(
    room: RoomId,
    term: u64,
    claimant: PeerId,
    me: PeerId,
    you: MemberIdx,
    offered: &RoomState,
) -> bool {
    let hosts = offered
        .members
        .get(&offered.host)
        .is_some_and(|m| m.peer == claimant);
    let at_least = (term..=term.saturating_add(MAX_TERM_STEP)).contains(&offered.term);
    let lists_me = offered.members.get(&you).is_some_and(|m| m.peer == me);
    hosts && at_least && lists_me && offered.id == room
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::Avatar;
    use crate::ids::PeerAddr;
    use crate::room::{Profile, join, leave, move_host, promote};
    use proptest::prelude::*;

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }

    /// Members 0 (host) to n - 1, with keys 10, 11, 12 and so on.
    fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(
                &mut s,
                peer(10 + i),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        s
    }

    fn trusted() -> RoomState {
        room(3)
    }

    #[test]
    fn a_successor_with_a_higher_term_is_accepted() {
        let t = trusted();
        let mut next = t.clone();
        move_host(&mut next, MemberIdx(1)).unwrap();
        assert!(accepts(&t, peer(11), peer(12), MemberIdx(2), &next));
        // After the hand-off the guest trusts the hand-off state, and the new host's Welcome
        // repeats its term.
        assert!(accepts(&next, peer(11), peer(12), MemberIdx(2), &next));
    }

    #[test]
    fn a_reconnect_to_the_same_host_at_the_same_term_is_accepted() {
        let t = trusted();
        assert!(accepts(&t, peer(10), peer(12), MemberIdx(2), &t));
    }

    #[test]
    fn a_stranger_is_never_accepted() {
        let t = trusted();
        // The stranger hosts a room that lists it and us, at a higher term.
        let mut forged = t.clone();
        join(&mut forged, peer(99), "eve".into(), PeerAddr::default()).unwrap();
        forged.host = MemberIdx(3);
        forged.term = 7;
        assert!(!accepts(&t, peer(99), peer(12), MemberIdx(2), &forged));
    }

    #[test]
    fn a_host_that_names_someone_else_is_not_accepted() {
        let t = trusted();
        let mut next = t.clone();
        move_host(&mut next, MemberIdx(1)).unwrap();
        // Member 2 answers, but the state it sends names member 1 as host.
        assert!(!accepts(&t, peer(12), peer(10), MemberIdx(0), &next));
    }

    #[test]
    fn an_old_host_is_refused() {
        let t = trusted();
        let mut next = t.clone();
        move_host(&mut next, MemberIdx(1)).unwrap();
        // Having moved on to term 1, the guest refuses the old host's term 0.
        assert!(!accepts(&next, peer(10), peer(12), MemberIdx(2), &t));
    }

    #[test]
    fn a_rival_at_the_trusted_term_is_accepted_whatever_its_key() {
        // Members 1 (key 11) and 2 (key 12) both promoted from the same state. Member 3 trusted
        // one of them, lost it, and now reaches the other.
        let t = room(4);
        let mut low = t.clone();
        promote(&mut low, MemberIdx(1), 0, 1).unwrap();
        let mut high = t.clone();
        promote(&mut high, MemberIdx(2), 0, 1).unwrap();
        assert_eq!(low.term, high.term);
        assert!(accepts(&high, peer(11), peer(13), MemberIdx(3), &low));
        assert!(accepts(&low, peer(12), peer(13), MemberIdx(3), &high));
    }

    #[test]
    fn a_term_that_jumps_too_far_is_refused() {
        let t = trusted();
        let mut next = t.clone();
        move_host(&mut next, MemberIdx(1)).unwrap();
        next.term = t.term + MAX_TERM_STEP;
        assert!(accepts(&t, peer(11), peer(12), MemberIdx(2), &next));
        next.term += 1;
        assert!(!accepts(&t, peer(11), peer(12), MemberIdx(2), &next));
        next.term = u64::MAX;
        assert!(!accepts(&t, peer(11), peer(12), MemberIdx(2), &next));
    }

    #[test]
    fn the_welcome_must_list_us_with_our_own_key() {
        let t = trusted();
        assert!(!accepts(&t, peer(10), peer(12), MemberIdx(1), &t));
        assert!(!accepts(&t, peer(10), peer(12), MemberIdx(9), &t));
    }

    #[test]
    fn a_member_that_hosts_another_room_is_not_accepted() {
        let t = trusted();
        // Member 1 left and opened a room of its own that lists us at the same index.
        let mut other = t.clone();
        other.id = RoomId([7; 16]);
        move_host(&mut other, MemberIdx(1)).unwrap();
        assert!(!accepts(&t, peer(11), peer(12), MemberIdx(2), &other));
    }

    #[test]
    fn a_state_without_a_host_is_never_accepted() {
        let t = trusted();
        let mut bad = t.clone();
        bad.host = MemberIdx(9);
        assert!(!accepts(&t, peer(10), peer(12), MemberIdx(2), &bad));
    }

    /// Members 0 (host) to n - 1, whose keys fall with the index: 30, 29, 28 and so on.
    fn falling(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(
                &mut s,
                peer(30 - i),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        s
    }

    fn m(i: u8) -> MemberIdx {
        MemberIdx(i)
    }

    #[test]
    fn a_searcher_dials_the_lost_host_then_those_ahead_then_those_behind() {
        let s = room(5);
        let mut search = Search::new(&s, m(2), 0);
        assert_eq!(search.candidates(), [m(0), m(1)]);
        assert_eq!(search.behind(), [m(3), m(4)]);
        assert_eq!(search.targets(), [m(0)]);
        search.tick(DIAL_MS);
        assert_eq!(search.targets(), [m(1)]);
        search.tick(2 * DIAL_MS);
        assert_eq!(
            search.targets(),
            [m(3), m(4)],
            "every member behind, at once"
        );
        search.tick(3 * DIAL_MS);
        assert_eq!(search.targets(), [m(0)], "the next round");
        assert!(!search.expired(SEARCH_MS - 1));
        assert!(search.expired(SEARCH_MS));
    }

    #[test]
    fn the_first_in_line_promotes_once_the_host_failed_and_the_search_settled() {
        let s = room(4);
        let mut search = Search::new(&s, m(1), 0);
        assert!(!search.may_promote(m(2), 0), "no round has ended");
        search.tick(DIAL_MS);
        assert!(!search.may_promote(m(2), SETTLE_MS - 1), "not settled");
        assert!(search.may_promote(m(2), SETTLE_MS));
        assert!(
            !search.may_promote(m(0), SETTLE_MS),
            "never for the lost host"
        );
        assert!(!search.may_promote(m(7), SETTLE_MS), "never for a stranger");
    }

    #[test]
    fn a_member_promotes_only_for_a_dialer_behind_it() {
        let s = room(4);
        let mut search = Search::new(&s, m(2), 0);
        search.tick(DIAL_MS);
        search.tick(2 * DIAL_MS);
        assert!(
            !search.may_promote(m(1), 3 * DIAL_MS - 1),
            "member 1 is ahead"
        );
        assert!(search.may_promote(m(3), 3 * DIAL_MS - 1));
        let last = Search::new(&s, m(3), 0);
        assert!(last.behind().is_empty());
    }

    #[test]
    fn a_refusal_blocks_promotion_until_a_round_ends_clean() {
        let s = room(4);
        let mut search = Search::new(&s, m(2), 0);
        search.tick(DIAL_MS);
        // Member 1 is still a guest of some host: its turn ends at once.
        search.answer(m(1), Answer::Refused, DIAL_MS + 10);
        assert_eq!(search.targets(), [m(3)]);
        assert!(
            !search.may_promote(m(3), DIAL_MS + 20),
            "a live host exists"
        );
        // The next round has every candidate fail.
        search.tick(2 * DIAL_MS + 10);
        search.answer(m(0), Answer::Failed, 2 * DIAL_MS + 20);
        search.tick(3 * DIAL_MS + 10);
        search.answer(m(1), Answer::NotHosting, 3 * DIAL_MS + 20);
        search.tick(4 * DIAL_MS + 10);
        assert!(search.may_promote(m(3), 4 * DIAL_MS + 20));
        // A member behind that refuses blocks it again.
        search.answer(m(3), Answer::Refused, 4 * DIAL_MS + 30);
        assert!(!search.may_promote(m(3), 4 * DIAL_MS + 40));
    }

    #[test]
    fn a_refusal_in_the_round_under_way_blocks_promotion_at_once() {
        let s = room(5);
        let mut search = Search::new(&s, m(3), 0);
        // Round one: the lost host, then members 1 and 2, all fail.
        search.tick(DIAL_MS);
        search.tick(2 * DIAL_MS);
        search.tick(3 * DIAL_MS);
        assert!(search.may_promote(m(4), 3 * DIAL_MS + 10), "a clean round");
        // Round two: member 1 refuses, so a live host exists. The round has not ended yet.
        search.tick(4 * DIAL_MS);
        search.tick(5 * DIAL_MS);
        assert_eq!(search.targets(), [m(1)]);
        search.answer(m(1), Answer::Refused, 5 * DIAL_MS + 10);
        assert_eq!(search.targets(), [m(2)]);
        assert!(!search.may_promote(m(4), 5 * DIAL_MS + 20));
    }

    #[test]
    fn a_refusal_that_comes_back_after_its_turn_still_blocks_promotion() {
        let s = room(5);
        let mut search = Search::new(&s, m(3), 0);
        search.tick(DIAL_MS);
        search.tick(2 * DIAL_MS);
        search.tick(3 * DIAL_MS);
        assert!(search.may_promote(m(4), 3 * DIAL_MS + 10), "a clean round");
        // Member 2's last dial of round one comes back refused during the turn behind.
        search.answer(m(2), Answer::Refused, 3 * DIAL_MS + 20);
        assert!(!search.may_promote(m(4), 3 * DIAL_MS + 30));
        // In round two, member 1's refusal comes back during member 2's turn.
        search.tick(4 * DIAL_MS);
        search.tick(5 * DIAL_MS);
        search.tick(6 * DIAL_MS);
        search.answer(m(1), Answer::Refused, 6 * DIAL_MS + 10);
        assert_eq!(search.targets(), [m(2)], "the turn goes on");
        search.tick(7 * DIAL_MS);
        assert!(!search.may_promote(m(4), 7 * DIAL_MS + 10));
    }

    #[test]
    fn crossing_dials_promote_the_lower_key_until_the_other_declines() {
        // Keys fall with the index, so member 2 has a lower key than member 1.
        let s = falling(3);
        let mut one = Search::new(&s, m(1), 0);
        one.tick(DIAL_MS);
        let t = SETTLE_MS;
        assert_eq!(one.targets(), [m(2)]);
        assert!(
            !one.may_promote(m(2), t),
            "both dial each other; 2 has the lower key"
        );
        // Member 2 answers member 1's dial: it will not host for it. Member 1 stops dialing it,
        // so the dials no longer cross.
        one.answer(m(2), Answer::NotHosting, t);
        assert!(one.targets().is_empty());
        assert!(one.may_promote(m(2), t));
        one.tick(3 * DIAL_MS);
        one.tick(4 * DIAL_MS);
        assert_eq!(one.targets(), [m(2)], "the next turn behind dials it again");
        // With the higher key behind, no decline is needed.
        let s = room(3);
        let mut one = Search::new(&s, m(1), 0);
        one.tick(DIAL_MS);
        assert!(one.may_promote(m(2), SETTLE_MS));
    }

    #[test]
    fn a_room_of_two_never_promotes() {
        let s = room(2);
        let mut search = Search::new(&s, m(1), 0);
        for round in 1..20 {
            search.tick(round * DIAL_MS);
            assert_eq!(search.targets(), [m(0)]);
        }
        assert!(!search.may_promote(m(0), 20 * DIAL_MS));
    }

    fn with_listeners(n: u8, listening: &[u8]) -> RoomState {
        let mut s = room(n);
        for &i in listening {
            let me = Profile::listener(format!("m{i}"), Avatar::default());
            join(&mut s, peer(10 + i), me, PeerAddr::default()).unwrap();
        }
        s
    }

    #[test]
    fn a_listener_s_dial_promotes_the_one_app_guest() {
        let s = with_listeners(4, &[1, 3]);
        let mut search = Search::new(&s, m(2), 0);
        assert_eq!(search.candidates(), [m(0)]);
        assert!(search.behind().is_empty());
        search.tick(DIAL_MS);
        assert!(!search.may_promote(m(1), SETTLE_MS - 1), "not settled");
        assert!(search.may_promote(m(1), SETTLE_MS));
        assert!(search.may_promote(m(3), SETTLE_MS));
        assert!(!search.may_promote(m(0), SETTLE_MS), "the lost host");
    }

    #[test]
    fn a_listener_that_searches_dials_the_whole_line_and_never_promotes() {
        let s = with_listeners(5, &[1, 3]);
        let mut search = Search::new(&s, m(1), 0);
        assert_eq!(search.candidates(), [m(0), m(2), m(4)]);
        assert!(search.behind().is_empty());
        let mut dialed = Vec::new();
        for turn in 1..=6 {
            dialed.extend(search.targets());
            search.tick(turn * DIAL_MS);
        }
        assert_eq!(dialed, [m(0), m(2), m(4), m(0), m(2), m(4)]);
        for dialer in [m(0), m(2), m(3), m(4)] {
            assert!(!search.may_promote(dialer, 6 * DIAL_MS), "{dialer:?}");
        }
    }

    #[test]
    fn a_hand_off_that_fails_searches_from_the_named_host() {
        let mut s = room(4);
        move_host(&mut s, m(2)).unwrap();
        let search = Search::new(&s, m(3), 0);
        assert_eq!(search.candidates(), [m(2), m(1)]);
    }

    #[test]
    fn a_hand_off_waits_out_the_new_host_s_refusals() {
        let mut s = room(4);
        move_host(&mut s, m(1)).unwrap();
        let mut search = Search::handed_off(&s, m(3), 0);
        // Member 1 is still a guest of the old host until it reads the hand-off.
        search.answer(m(1), Answer::Refused, 10);
        assert_eq!(search.targets(), [m(1)], "the turn goes on");
        search.tick(DIAL_MS);
        assert_eq!(search.targets(), [m(2)]);
        search.answer(m(2), Answer::Refused, DIAL_MS + 10);
        assert_eq!(
            search.targets(),
            [m(1)],
            "a refusal ends the turn, and the round"
        );
        // Later rounds take the new host's refusals as usual.
        search.answer(m(1), Answer::Refused, DIAL_MS + 20);
        assert_eq!(search.targets(), [m(2)]);
    }

    #[test]
    fn claims_follow_rank() {
        let mut own = trusted();
        own.term = 3;
        let me = peer(10);
        assert!(yields(&own, me, own.term + 1, peer(99)), "a higher term");
        assert!(
            yields(&own, me, own.term, peer(1)),
            "the same term, a lower key"
        );
        assert!(
            !yields(&own, me, own.term, peer(99)),
            "the same term, a higher key"
        );
        assert!(!yields(&own, me, own.term, me), "itself");
        assert!(
            !yields(&own, me, own.term.saturating_sub(1), peer(1)),
            "a lower term"
        );
        assert!(
            !yields(&own, me, own.term + MAX_TERM_STEP + 1, peer(1)),
            "a term too far"
        );
    }

    #[test]
    fn a_host_that_stepped_down_checks_the_claimant_s_welcome() {
        let mut offered = room(3);
        move_host(&mut offered, m(1)).unwrap();
        let me = join(&mut offered, peer(50), "old".into(), PeerAddr::default()).unwrap();
        let claimant = peer(11);
        let id = offered.id;
        assert!(accepts_claim(id, 1, claimant, peer(50), me, &offered));
        assert!(
            !accepts_claim(id, 2, claimant, peer(50), me, &offered),
            "below the claim"
        );
        assert!(
            !accepts_claim(id, 1, peer(12), peer(50), me, &offered),
            "another host"
        );
        assert!(
            !accepts_claim(id, 1, claimant, peer(51), me, &offered),
            "not us"
        );
        assert!(
            !accepts_claim(RoomId([9; 16]), 1, claimant, peer(50), me, &offered),
            "another room"
        );
    }

    proptest! {
        #[test]
        fn outranks_is_a_strict_total_order(
            a in (0u64..4, 0u8..4), b in (0u64..4, 0u8..4), c in (0u64..4, 0u8..4),
        ) {
            let r = |x: (u64, u8)| (x.0, peer(x.1));
            let (a, b, c) = (r(a), r(b), r(c));
            prop_assert!(!outranks(a, a));
            prop_assert!(!(outranks(a, b) && outranks(b, a)));
            if a != b {
                prop_assert!(outranks(a, b) || outranks(b, a));
            }
            if outranks(a, b) && outranks(b, c) {
                prop_assert!(outranks(a, c));
            }
        }

        /// Two searchers never promote on each other's dials, even when their snapshots disagree
        /// about the heir, they started apart, and they answered each other `NotHosting` before.
        #[test]
        fn two_searchers_never_promote_on_each_other(
            n in 3u8..8, x in 1u8..8, y in 1u8..8,
            heir_x in proptest::option::of(1u8..8), heir_y in proptest::option::of(1u8..8),
            falling_keys: bool, rounds in 1u64..4, offset in 0u64..3_000,
            declines in proptest::collection::vec(any::<bool>(), 64),
        ) {
            prop_assume!(x < n && y < n && x != y);
            let base = if falling_keys { falling(n) } else { room(n) };
            let snap = |heir: Option<u8>| {
                let mut s = base.clone();
                s.heir = heir.filter(|&h| h < n).map(MemberIdx);
                s
            };
            let (sx, sy) = (snap(heir_x), snap(heir_y));
            let mut a = Search::new(&sx, m(x), 0);
            let mut b = Search::new(&sy, m(y), offset);
            for (step, t) in (offset..=rounds * 3 * DIAL_MS).step_by(500).enumerate() {
                a.tick(t);
                b.tick(t);
                // A promotes on B's dial only while B dials A, and the other way round.
                let a_dials_b = a.targets().contains(&m(y));
                let b_dials_a = b.targets().contains(&m(x));
                let a_hosts = b_dials_a && a.may_promote(m(y), t);
                let b_hosts = a_dials_b && b.may_promote(m(x), t);
                prop_assert!(!(a_hosts && b_hosts), "at {}", t);
                // A searcher that does not host answers a dial with NotHosting, sometimes.
                if declines[step % declines.len()] {
                    if b_dials_a && !a_hosts {
                        b.answer(m(x), Answer::NotHosting, t);
                    }
                    if a_dials_b && !b_hosts {
                        a.answer(m(y), Answer::NotHosting, t);
                    }
                }
            }
        }
    }

    proptest! {
        /// `accepts` follows the term: between two members of one room, a member takes a Welcome
        /// exactly when its term is at least the trusted one and at most `MAX_TERM_STEP` above.
        #[test]
        fn accepts_follows_the_term(
            (tt, th) in (0u64..40, 0u8..3),
            (ot, oh) in (0u64..40, 0u8..3),
        ) {
            let mut t = trusted();
            t.term = tt;
            t.host = MemberIdx(th);
            let mut o = trusted();
            o.term = ot;
            o.host = MemberIdx(oh);
            // Member 2 (key 12) checks, unless it hosts the offer; then member 0 does.
            let (me, you) = if oh == 2 { (peer(10), MemberIdx(0)) } else { (peer(12), MemberIdx(2)) };
            let want = tt <= ot && ot <= tt + MAX_TERM_STEP;
            prop_assert_eq!(accepts(&t, peer(10 + oh), me, you, &o), want);
        }

        /// Lines from two snapshots of one room order any two members the same way, unless one of
        /// them is the heir in either snapshot. Away marks, joins and leaves never reorder it.
        #[test]
        fn lines_from_different_snapshots_agree(
            ops in proptest::collection::vec((0u8..4, 0u8..12), 1..40),
            cut in 0usize..40,
        ) {
            let mut s = RoomState::default();
            join(&mut s, peer(100), "host".into(), PeerAddr::default()).unwrap();
            let mut snaps = vec![s.clone()];
            for (op, p) in ops {
                let who = MemberIdx(p % 8);
                match op {
                    0 => { let _ = join(&mut s, peer(p), format!("p{p}").into(), PeerAddr::default()); }
                    1 => leave(&mut s, who),
                    2 => s.heir = Some(who).filter(|h| *h != s.host && s.members.contains_key(h)),
                    _ => {
                        let host = s.host;
                        if let Some(m) = s.members.get_mut(&who).filter(|_| who != host) {
                            m.away_until = m.away_until.xor(Some(1));
                        }
                    }
                }
                snaps.push(s.clone());
            }
            let a = &snaps[cut.min(snaps.len() - 1)];
            let b = &s;
            // The same member in both snapshots has the same index and join order.
            let id = |x: &RoomState, i: &MemberIdx| (*i, x.members[i].joined);
            let heirs: Vec<(MemberIdx, u64)> =
                [a, b].iter().filter_map(|x| x.heir.map(|h| id(x, &h))).collect();
            let order = |x: &RoomState| -> Vec<(MemberIdx, u64)> {
                succession(x).iter().map(|i| id(x, i)).filter(|m| !heirs.contains(m)).collect()
            };
            let (oa, ob) = (order(a), order(b));
            let in_a: Vec<_> = oa.iter().filter(|m| ob.contains(m)).collect();
            let in_b: Vec<_> = ob.iter().filter(|m| oa.contains(m)).collect();
            prop_assert_eq!(in_a, in_b);
        }
    }
}
