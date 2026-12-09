//! A love for the play of an owner who is away: the host cannot tell the owner (an away member
//! has no connection), yet it spends the sender's one love for that play.

use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId};
use mosh_core::love::{Loves, stage_plays};
use mosh_core::playing::Shown;
use mosh_core::room::{Intent, ModeKind, RoomState, SourceInfo, SourceKind, apply, away, join};

#[test]
fn a_love_the_owner_never_heard_can_be_sent_again_once_it_is_back() {
    let mut s = RoomState::default();
    for i in 0..3u8 {
        join(
            &mut s,
            PeerId([i; 32]),
            format!("m{i}").into(),
            PeerAddr::default(),
        )
        .unwrap();
    }
    let go = |s: &mut RoomState, who: u8, intent: Intent| {
        apply(s, MemberIdx(who), intent, 0).unwrap();
    };
    go(&mut s, 0, Intent::SetMode(ModeKind::Queue));
    let title = "Night".into();
    go(
        &mut s,
        1,
        Intent::Enqueue {
            title,
            duration_ms: None,
        },
    );
    let info = SourceInfo {
        label: "x".into(),
        kind: SourceKind::File,
        remote: Default::default(),
    };
    go(&mut s, 1, Intent::Publish(SourceId::QUEUE, info));
    let now = stage_plays(&s, &Shown::new());
    assert_eq!(now.len(), 1, "member 1's track is on stage");

    // Member 1's link drops: it is away, and the host removed its connection (HostCmd::Lost), so
    // the HostMsg::Loved that host.rs `love` sends to it finds no sink and goes nowhere.
    away(&mut s, MemberIdx(1), 20_000);
    assert_eq!(
        s.first_seat().map(|k| k.member),
        Some(MemberIdx(1)),
        "still on stage while away"
    );
    let mut loves = Loves::default();
    let while_away = loves.take(&s, &now, MemberIdx(2), now[0]);

    // Member 1 is back (same peer) with the same track on stage. Member 2 loves it again.
    join(&mut s, PeerId([1; 32]), "m1".into(), PeerAddr::default()).unwrap();
    let back = loves.take(&s, &now, MemberIdx(2), now[0]);
    assert!(
        while_away.is_none() || back.is_some(),
        "the love sent while the owner was away was spent ({while_away:?}), and once the owner \
         is back the same love is refused ({back:?}): the owner never hears it"
    );
}
