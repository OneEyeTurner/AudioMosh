//! Rules for moving a room to a new host. Pure: no I/O, no clocks.
//!
//! A member checks every new host against its trusted state, the last snapshot it got from a host
//! it was connected to. See `docs/design/host-migration.md`.

use crate::ids::{MemberIdx, PeerId};
use crate::room::RoomState;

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
    known && hosts && term && lists_me
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::PeerAddr;
    use crate::room::{join, leave, move_host, promote, succession};
    use proptest::prelude::*;

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }

    /// Members 0 (host) to n - 1, with keys 10, 11, 12 and so on.
    fn room(n: u8) -> RoomState {
        let mut s = RoomState::default();
        for i in 0..n {
            join(&mut s, peer(10 + i), format!("m{i}"), PeerAddr::default()).unwrap();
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
    fn a_state_without_a_host_is_never_accepted() {
        let t = trusted();
        let mut bad = t.clone();
        bad.host = MemberIdx(9);
        assert!(!accepts(&t, peer(10), peer(12), MemberIdx(2), &bad));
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
                    0 => { let _ = join(&mut s, peer(p), format!("p{p}"), PeerAddr::default()); }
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
