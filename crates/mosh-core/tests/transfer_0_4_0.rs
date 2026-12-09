//! A host that transfers the room needs no wire change. Everything this file calls except
//! `transfer` (`promote`, `join`, `migrate::accepts`, the wire's state check) is the code v0.4.0
//! runs, so a 0.4.0 member can be picked, take the room, and let the old host back in, and a
//! 0.4.0 guest can follow.

use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::migrate::accepts;
use mosh_core::room::{
    Intent, ModeKind, Reject, RoomState, SourceInfo, SourceKind, apply, join, promote, transfer,
};
use mosh_core::wire::{FrameDecoder, HostMsg, encode_frame};

const ADA: MemberIdx = MemberIdx(0);
const BO: MemberIdx = MemberIdx(1);
const CY: MemberIdx = MemberIdx(2);
/// How long a new host keeps a member that has not reconnected yet (`AWAY_GRACE`).
const GRACE: u64 = 20_000;

fn peer(n: u8) -> PeerId {
    PeerId([n; 32])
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
fn a_picked_member_on_0_4_0_takes_the_room_and_lets_the_old_host_back_in() {
    let mut trusted = room();
    transfer(&mut trusted, BO).unwrap();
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
