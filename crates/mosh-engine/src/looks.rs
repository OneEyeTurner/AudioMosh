//! The host's table of the members' looks: what each member last said its alien and bubbles look
//! like (`mosh_core::looks`). A member's change is paced like its avatar (`avatar::Pace`: a burst
//! of 4, then one every 2 s, the newest waiting), so no member makes the room send the whole
//! table more than that. An entry goes when its member leaves.

use std::collections::{BTreeMap, HashMap};

use mosh_core::avatar::Pace;
use mosh_core::ids::{MemberIdx, PeerId};
use mosh_core::looks::Looks;
use mosh_core::room::RoomState;

/// The looks each member of the room shows, as the host's table holds them.
pub type LooksTable = BTreeMap<MemberIdx, Looks>;

/// Who holds an index, so a peer that takes a leaver's index inherits neither its looks nor its
/// pace.
type Held<T> = (PeerId, T);

#[derive(Default)]
pub(crate) struct Table {
    shown: BTreeMap<MemberIdx, Held<Looks>>,
    /// Each member's pace, by index and the peer that holds it. It outlives its member, as an
    /// intent bucket does, so leaving and rejoining refills nothing.
    paces: HashMap<MemberIdx, Held<Pace<Looks>>>,
}

impl Table {
    /// Takes `looks` from member `who`, whose key is `peer`: shown now when the pace allows,
    /// else waiting for [`Table::release`].
    pub fn offer(&mut self, who: MemberIdx, peer: PeerId, looks: Looks, now_ms: u64) {
        let fresh = || (peer, Pace::new(now_ms));
        let held = self.paces.entry(who).or_insert_with(fresh);
        if held.0 != peer {
            *held = fresh();
        }
        if let Some(looks) = held.1.offer(looks, now_ms) {
            self.shown.insert(who, (peer, looks));
        }
    }

    /// Shows each waiting change whose pace allows it now. One whose member left, or whose index
    /// another peer holds now, goes.
    pub fn release(&mut self, state: &RoomState, now_ms: u64) {
        for (who, (peer, pace)) in self.paces.iter_mut() {
            if state.members.get(who).is_none_or(|m| m.peer != *peer) {
                pace.cancel();
            } else if let Some(looks) = pace.release(now_ms) {
                self.shown.insert(*who, (*peer, looks));
            }
        }
    }

    /// Drops the entry of every member the state no longer lists at that index, or lists as
    /// another peer.
    pub fn retain(&mut self, state: &RoomState) {
        self.shown
            .retain(|who, (peer, _)| state.members.get(who).is_some_and(|m| m.peer == *peer));
    }

    pub fn view(&self) -> LooksTable {
        self.shown
            .iter()
            .map(|(who, (_, looks))| (*who, looks.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::PeerAddr;
    use mosh_core::looks::Laser;
    use mosh_core::mark::StageMark;
    use mosh_core::room::{join, leave};
    use mosh_core::temper::{Step, Temperament, Tint};

    fn looks(chatty: u8) -> Looks {
        let t = Temperament {
            chatty: Step::new(chatty).unwrap(),
            ..Temperament::default()
        };
        Looks::new(StageMark::Ring, None, t, Tint::default(), Laser::default())
    }

    fn room(n: u8) -> RoomState {
        let mut state = RoomState::default();
        for i in 0..n {
            join(
                &mut state,
                PeerId([i + 1; 32]),
                format!("m{i}").into(),
                PeerAddr::default(),
            )
            .unwrap();
        }
        state
    }

    #[test]
    fn a_member_changes_in_a_burst_then_the_newest_waits_for_its_pace() {
        let state = room(2);
        let (who, peer) = (MemberIdx(1), PeerId([2; 32]));
        let mut t = Table::default();
        for n in 0..4 {
            t.offer(who, peer, looks(n), 0);
            assert_eq!(t.view()[&who], looks(n), "burst {n}");
        }
        t.offer(who, peer, looks(0), 0);
        t.offer(who, peer, looks(4), 0);
        assert_eq!(t.view()[&who], looks(3), "the burst is spent");
        t.release(&state, 1_999);
        assert_eq!(t.view()[&who], looks(3));
        t.release(&state, 2_000);
        assert_eq!(t.view()[&who], looks(4), "the newest, once the pace allows");
    }

    #[test]
    fn an_entry_goes_with_its_member_and_never_passes_to_the_next_holder_of_its_index() {
        let mut state = room(3);
        let mut t = Table::default();
        t.offer(MemberIdx(1), PeerId([2; 32]), looks(1), 0);
        t.offer(MemberIdx(2), PeerId([3; 32]), looks(3), 0);
        t.retain(&state);
        assert_eq!(t.view().len(), 2);
        leave(&mut state, MemberIdx(1));
        t.retain(&state);
        assert_eq!(t.view().keys().copied().collect::<Vec<_>>(), [MemberIdx(2)]);
        // Another peer comes to the index the leaver held: it has no looks yet.
        join(
            &mut state,
            PeerId([9; 32]),
            "new".into(),
            PeerAddr::default(),
        )
        .unwrap();
        t.retain(&state);
        assert_eq!(t.view().len(), 1);
    }

    #[test]
    fn a_change_waiting_for_a_member_that_left_is_dropped() {
        let mut state = room(2);
        let (who, peer) = (MemberIdx(1), PeerId([2; 32]));
        let mut t = Table::default();
        for n in 0..4 {
            t.offer(who, peer, looks(n), 0);
        }
        t.offer(who, peer, looks(4), 0);
        leave(&mut state, who);
        t.retain(&state);
        t.release(&state, 10_000);
        assert!(t.view().is_empty());
    }

    #[test]
    fn a_pace_belongs_to_the_peer_that_holds_the_index() {
        let (who, a, b) = (MemberIdx(1), PeerId([2; 32]), PeerId([9; 32]));
        let mut t = Table::default();
        for n in 0..4 {
            t.offer(who, a, looks(n), 0);
        }
        // The same index held by another peer starts with a full burst.
        t.offer(who, b, looks(4), 0);
        assert_eq!(t.view()[&who], looks(4));
    }
}
