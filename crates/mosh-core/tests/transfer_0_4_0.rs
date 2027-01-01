use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::migrate::accepts;
use mosh_core::room::{
    Intent, ModeKind, Reject, RoomState, SourceInfo, SourceKind, apply, join, promote, transfer,
};
use mosh_core::wire::{FrameDecoder, HostMsg, encode_frame};

const ADA: MemberIdx = MemberIdx(0);
const BO: MemberIdx = MemberIdx(1);
const CY: MemberIdx = MemberIdx(2);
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
    assert_eq!(s.first_seat(), Some(cider));
    s
}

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

    let mut hosted = trusted.clone();
    promote(&mut hosted, BO, false, 0, GRACE).unwrap();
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

    assert_eq!(
        apply(&mut hosted, ADA, Intent::SetModeLock(true), 0),
        Err(Reject::NotHost),
        "Ada has no host powers left"
    );
    assert_eq!(apply(&mut hosted, BO, Intent::SetModeLock(true), 0), Ok(()));
    assert_eq!(
        apply(&mut hosted, ADA, Intent::SetMode(ModeKind::Queue), 0),
        Err(Reject::ModeLocked)
    );
    assert_eq!(apply(&mut hosted, ADA, Intent::Vote(None), 0), Ok(()));
    assert_eq!(
        apply(&mut hosted, BO, Intent::SetMode(ModeKind::Queue), 0),
        Ok(())
    );
}
