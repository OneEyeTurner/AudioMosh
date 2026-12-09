//! The proof behind `docs/design/proposals/transfer-host`: a host that stays in the room hands it
//! to a member it picks. The transfer snapshot is the hand-off snapshot of a graceful leave with the
//! old host still listed, at its index, with its shares, queue entries and vote.
//!
//! `transfer` below is the only new rule, written by hand until the build. Everything else this
//! file calls (`promote`, `join`, `migrate::accepts`, the wire's state check) is the code v0.4.0
//! runs, so a 0.4.0 member can be picked, take the room, and let the old host back in, and a 0.4.0
//! guest can follow, with no wire change.

use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::migrate::accepts;
use mosh_core::room::{
    Intent, ModeKind, Reject, RoomState, SourceInfo, SourceKind, apply, away, join, leave,
    move_host, move_target, promote,
};
use mosh_core::wire::{FrameDecoder, HostMsg, encode_frame};
use proptest::prelude::*;

const ADA: MemberIdx = MemberIdx(0);
const BO: MemberIdx = MemberIdx(1);
const CY: MemberIdx = MemberIdx(2);
/// How long a new host keeps a member that has not reconnected yet (`AWAY_GRACE`).
const GRACE: u64 = 20_000;

fn peer(n: u8) -> PeerId {
    PeerId([n; 32])
}

/// The host keeps the room's members, hands the room to `to` as a graceful leave does (the term
/// rises, an heir who takes over is cleared), and stays a member with everything it had.
fn transfer(s: &mut RoomState, to: MemberIdx) {
    assert!(to != s.host && s.members.get(&to).is_some_and(|m| !m.is_away()));
    s.host = to;
    s.term += 1;
    if s.heir == Some(to) {
        s.heir = None;
    }
    s.epoch += 1;
}

fn share(label: &str) -> Intent {
    Intent::Publish(
        SourceId(0),
        SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        },
    )
}

fn enqueue(title: &str) -> Intent {
    Intent::Enqueue {
        title: title.into(),
        duration_ms: None,
    }
}

/// Ada hosts and shares Cider, which holds the stage, with two songs queued. Bo shares Spotify,
/// and Cy votes for Ada's share. Cy is the heir.
fn room() -> RoomState {
    let mut s = RoomState::default();
    for (i, name) in ["Ada", "Bo", "Cy"].into_iter().enumerate() {
        let idx = join(&mut s, peer(i as u8), name.into(), PeerAddr::default()).unwrap();
        assert_eq!(idx, MemberIdx(i as u8));
    }
    apply(&mut s, ADA, share("Cider"), 0).unwrap();
    apply(&mut s, BO, share("Spotify"), 0).unwrap();
    apply(&mut s, ADA, enqueue("Glass Harbor"), 0).unwrap();
    apply(&mut s, ADA, enqueue("Lumen Drift"), 0).unwrap();
    apply(&mut s, ADA, Intent::SetHeir(Some(CY)), 0).unwrap();
    let cider = StreamKey {
        member: ADA,
        source: SourceId(0),
    };
    apply(&mut s, CY, Intent::Vote(Some(cider)), 0).unwrap();
    assert_eq!(s.stage, Some(cider));
    s
}

/// What a guest on any build since 0.4.0 does with a snapshot: decode it and check every limit.
fn over_the_wire(s: &RoomState) -> RoomState {
    let mut dec = FrameDecoder::<HostMsg>::new();
    dec.push(&encode_frame(&HostMsg::State(s.clone())));
    match dec.next_msg() {
        Ok(Some(HostMsg::State(got))) => got,
        other => panic!("a 0.4.0 guest refuses the snapshot: {other:?}"),
    }
}

#[test]
fn the_room_moves_and_the_old_host_keeps_everything() {
    let before = room();
    let mut s = before.clone();
    transfer(&mut s, BO);

    assert_eq!((s.host, s.term), (BO, before.term + 1));
    assert_eq!(s.members, before.members, "nobody leaves, Ada included");
    assert_eq!(s.queue, before.queue, "Ada's songs stay queued");
    assert_eq!(s.stage, before.stage, "Ada's share keeps the stage");
    assert_eq!(s.heir, Some(CY), "the heir stays until the new host picks");
    assert_eq!(
        over_the_wire(&s),
        s,
        "the snapshot passes a 0.4.0 guest's checks"
    );
}

#[test]
fn a_picked_member_on_0_4_0_takes_the_room_and_lets_the_old_host_back_in() {
    let mut trusted = room();
    transfer(&mut trusted, BO);
    let trusted = over_the_wire(&trusted);

    // Bo reads the snapshot that names it and promotes, as a 0.4.0 guest does with a hand-off.
    let mut hosted = trusted.clone();
    promote(&mut hosted, BO, 0, GRACE).unwrap();
    assert_eq!(
        (hosted.host, hosted.term),
        (BO, trusted.term),
        "no second rise"
    );
    let ada = &hosted.members[&ADA];
    assert_eq!(
        ada.away_until,
        Some(GRACE),
        "Ada is away until she dials in"
    );
    assert_eq!(ada.sources, trusted.members[&ADA].sources);
    assert!(
        hosted.former.is_empty(),
        "Ada is a member, so nobody needs a former key"
    );

    // Ada and Cy dial Bo on their keys. Bo's `join` finds each key and gives the index back.
    for (who, name) in [(ADA, "Ada"), (CY, "Cy")] {
        let got = join(&mut hosted, peer(who.0), name.into(), PeerAddr::default());
        assert_eq!(got, Ok(who), "{name} keeps her index");
        assert!(
            accepts(&trusted, peer(BO.0), peer(who.0), who, &hosted),
            "{name} follows Bo's Welcome"
        );
    }
    assert!(hosted.members.values().all(|m| !m.is_away()));
    assert_eq!(hosted.queue, trusted.queue, "Ada's songs carried over");
    assert_eq!(
        hosted.stage, trusted.stage,
        "Ada's share still holds the stage"
    );
    assert_eq!(over_the_wire(&hosted), hosted);

    // Ada is a guest now: she still votes, and the mode is Bo's.
    assert_eq!(
        apply(&mut hosted, ADA, Intent::SetMode(ModeKind::Queue), 0),
        Err(Reject::NotHost)
    );
    assert_eq!(apply(&mut hosted, ADA, Intent::Vote(None), 0), Ok(()));
    assert_eq!(
        apply(&mut hosted, BO, Intent::SetMode(ModeKind::Queue), 0),
        Ok(())
    );
}

#[test]
fn a_transfer_can_go_to_a_member_who_is_not_first_in_line() {
    let mut s = room();
    assert_eq!(move_target(&s), Some(CY), "Cy is the heir");
    transfer(&mut s, BO);
    assert_eq!(s.host, BO);
    assert_eq!(over_the_wire(&s), s);
}

#[derive(Debug, Clone)]
enum Op {
    Join(u8),
    Leave(u8),
    Away(u8),
    Share(u8, u8),
    Enqueue(u8),
    Vote(u8, u8, u8),
    Heir(u8),
    Mode(u8),
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0u8..8).prop_map(Op::Join),
        1 => (0u8..8).prop_map(Op::Leave),
        1 => (0u8..8).prop_map(Op::Away),
        3 => (0u8..8, 0u8..3).prop_map(|(m, s)| Op::Share(m, s)),
        2 => (0u8..8).prop_map(Op::Enqueue),
        2 => (0u8..8, 0u8..8, 0u8..3).prop_map(|(m, w, s)| Op::Vote(m, w, s)),
        1 => (0u8..8).prop_map(Op::Heir),
        1 => (0u8..4).prop_map(Op::Mode),
    ]
}

/// A room reached through the public reducer, so every rule that keeps it consistent ran.
fn build(ops: &[Op]) -> RoomState {
    let mut s = RoomState::default();
    join(&mut s, peer(100), "Host".into(), PeerAddr::default()).unwrap();
    let host = s.host;
    for op in ops {
        // A step the reducer refuses changes nothing, so the result is not needed.
        let _ = match *op {
            Op::Join(p) => {
                join(&mut s, peer(p), format!("m{p}").into(), PeerAddr::default()).map(drop)
            }
            Op::Leave(m) => {
                leave(&mut s, MemberIdx(m));
                Ok(())
            }
            Op::Away(m) => {
                away(&mut s, MemberIdx(m), 10_000);
                Ok(())
            }
            Op::Share(m, src) => apply(&mut s, MemberIdx(m), share(&format!("s{src}")), 0),
            Op::Enqueue(m) => apply(&mut s, MemberIdx(m), enqueue("song"), 0),
            Op::Vote(m, w, src) => {
                let key = StreamKey {
                    member: MemberIdx(w),
                    source: SourceId(src),
                };
                apply(&mut s, MemberIdx(m), Intent::Vote(Some(key)), 0)
            }
            Op::Heir(m) => apply(&mut s, host, Intent::SetHeir(Some(MemberIdx(m))), 0),
            Op::Mode(k) => {
                let kind = match k {
                    0 => ModeKind::Open,
                    1 => ModeKind::Elected,
                    2 => ModeKind::RoundRobin { turn_ms: 60_000 },
                    _ => ModeKind::Queue,
                };
                apply(&mut s, host, Intent::SetMode(kind), 0)
            }
        };
    }
    s
}

proptest! {
    /// After a transfer the room is the room a graceful leave makes, plus the old host as a guest
    /// with everything it had: take the old host out again and the two match, apart from the
    /// epoch and the former keys a leave records.
    #[test]
    fn a_transfer_is_a_graceful_leave_plus_the_old_host(
        ops in proptest::collection::vec(arb_op(), 1..60),
        pick in any::<prop::sample::Index>(),
    ) {
        let s = build(&ops);
        let old = s.host;
        let targets: Vec<MemberIdx> = s.members.iter()
            .filter(|(i, m)| **i != old && !m.is_away())
            .map(|(i, _)| *i)
            .collect();
        prop_assume!(!targets.is_empty());
        let to = targets[pick.index(targets.len())];

        let mut moved = s.clone();
        move_host(&mut moved, to).unwrap();
        let mut transferred = s.clone();
        transfer(&mut transferred, to);

        prop_assert_eq!(&transferred.members[&old], &s.members[&old], "the old host keeps everything");
        prop_assert_eq!(over_the_wire(&transferred), transferred.clone());

        let mut without_old = transferred.clone();
        leave(&mut without_old, old);
        without_old.epoch = moved.epoch;
        without_old.former = moved.former.clone();
        prop_assert_eq!(without_old, moved);
    }
}
