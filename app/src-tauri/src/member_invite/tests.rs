//! The kept member invite against real loopback rooms.

use std::time::Duration;

use iroh::EndpointAddr;
use mosh_core::invite::{InviteInfo, InvitePolicy, InviteStatus};
use mosh_core::wire::ProfileJoinCode;
use mosh_engine::{Endpoint, Relays, RoomTicket, SecretKey, bind, parse_invite};
use tokio::sync::oneshot;

use super::*;

const WAIT: Duration = Duration::from_secs(10);
/// Rotates only after 10 minutes, so no test sees a timed rotation by accident.
const SLOW: Offering = Offering {
    rotate_ms: 600_000,
    retry_ms: 50,
};

async fn endpoint() -> Endpoint {
    bind(SecretKey::generate(), Relays::Disabled).await.unwrap()
}

/// A host, where a relay-less test reaches it, and a member of its room.
async fn room() -> (Room, EndpointAddr, Room) {
    let end = endpoint().await;
    let at = end.addr();
    let host = Room::host(end, "host".into()).await.unwrap();
    let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let member = Room::join(endpoint().await, &open, "bix".into())
        .await
        .unwrap();
    (host, at, member)
}

/// The code the member holds once `pred` takes it.
async fn held(member: &Room, pred: impl Fn(Option<&str>) -> bool) -> Option<String> {
    let mut codes = member.member_invite();
    let found = codes.wait_for(|c| pred(c.as_ref().map(ProfileJoinCode::as_str)));
    tokio::time::timeout(WAIT, found)
        .await
        .expect("the code never came to that")
        .unwrap()
        .as_ref()
        .map(|c| c.as_str().to_owned())
}

async fn first_code(member: &Room) -> String {
    held(member, |c| c.is_some()).await.unwrap()
}

async fn next_code(member: &Room, old: &str) -> String {
    held(member, |c| c.is_some_and(|c| c != old)).await.unwrap()
}

/// What a member's friend dials with the code.
fn dialed(code: &str, at: &EndpointAddr) -> RoomTicket {
    let mut ticket = parse_invite(code).unwrap();
    assert_eq!(ticket.addr.id, at.id, "the host's own code");
    ticket.addr = at.clone();
    ticket
}

/// The member invites once `pred` takes them.
async fn invites(host: &Room, pred: impl Fn(&[InviteInfo]) -> bool) -> Vec<InviteInfo> {
    let mut gate = host.gate_watch();
    let member = |g: &mosh_engine::GateView| {
        let kept = g.invites.iter().filter(|i| is_member_invite(i));
        kept.cloned().collect::<Vec<_>>()
    };
    let found = gate.wait_for(|g| pred(&member(g)));
    let found = tokio::time::timeout(WAIT, found)
        .await
        .expect("the invites never came to that")
        .unwrap();
    member(&found)
}

fn on() -> watch::Sender<Setting> {
    watch::Sender::new(Setting {
        on: true,
        generation: 0,
    })
}

#[tokio::test]
async fn every_friend_of_a_member_knocks_a_device_the_host_knows_too() {
    let (host, at, member) = room().await;
    let setting = on();
    let follow = follow_room(&host, setting.subscribe(), SLOW);
    let script = async {
        let code = first_code(&member).await;
        let kept = invites(&host, |i| !i.is_empty()).await;
        let [one] = &kept[..] else {
            panic!("one invite: {kept:?}");
        };
        assert!(one.approval);
        assert_eq!(one.status, InviteStatus::Live);
        assert_eq!(one.expires_ms, Some(one.created_ms + 15 * 60_000));

        // A device the host admitted by hand skips the knock on a link that only asks new ones.
        let friend = endpoint().await;
        let device = mosh_core::ids::PeerId(*friend.id().as_bytes());
        host.set_known(vec![device]).await.unwrap();
        let (knocking, knocked) = oneshot::channel();
        let ticket = dialed(&code, &at);
        let join = tokio::spawn(async move {
            Room::join_knocking(friend, &ticket, "nova".into(), Some(knocking)).await
        });
        tokio::time::timeout(WAIT, knocked).await.unwrap().unwrap();
        assert_eq!(host.state().borrow().members.len(), 2, "not in yet");
        let mut gate = host.gate_watch();
        let waiting = gate.wait_for(|g| !g.knocks.is_empty());
        let knock = tokio::time::timeout(WAIT, waiting)
            .await
            .unwrap()
            .unwrap()
            .knocks[0]
            .id;
        host.admit(knock).unwrap();
        join.await.unwrap().expect("admitted");
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn a_kick_replaces_the_code_and_the_old_one_admits_nobody() {
    let (host, at, member) = room().await;
    let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let cy = Room::join(endpoint().await, &open, "cy".into())
        .await
        .unwrap();
    let setting = on();
    let follow = follow_room(&host, setting.subscribe(), SLOW);
    let script = async {
        let old = first_code(&member).await;
        host.kick(cy.me()).unwrap();
        let fresh = next_code(&member, &old).await;
        // The old invite is retired once the gate lists the fresh one.
        let live = |i: &InviteInfo| i.status == InviteStatus::Live;
        invites(&host, |kept| kept.iter().filter(|i| live(i)).count() == 1).await;
        let refused = Room::join(endpoint().await, &dialed(&old, &at), "eve".into()).await;
        assert!(refused.is_err());
        assert!(host.gate_watch().borrow().knocks.is_empty());
        assert_ne!(fresh, old);
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn the_code_is_replaced_in_time() {
    let (host, _, member) = room().await;
    let setting = on();
    let quick = Offering {
        rotate_ms: 100,
        retry_ms: 50,
    };
    let follow = follow_room(&host, setting.subscribe(), quick);
    let script = async {
        let first = first_code(&member).await;
        let second = next_code(&member, &first).await;
        next_code(&member, &second).await;
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn turning_the_setting_off_takes_the_code_back_and_ends_its_invite() {
    let (host, at, member) = room().await;
    let setting = on();
    let follow = follow_room(&host, setting.subscribe(), SLOW);
    let script = async {
        let old = first_code(&member).await;
        let members = MemberInvites(setting.clone());
        members.set(false);
        held(&member, |c| c.is_none()).await;
        invites(&host, |kept| {
            kept.iter().all(|i| i.status == InviteStatus::Revoked)
        })
        .await;
        let refused = Room::join(endpoint().await, &dialed(&old, &at), "eve".into()).await;
        assert!(refused.is_err());
        members.set(true);
        assert_ne!(first_code(&member).await, old);
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn turning_off_all_links_stops_the_code_until_the_setting_is_ticked_again() {
    let (host, _, member) = room().await;
    let setting = on();
    let follow = follow_room(&host, setting.subscribe(), SLOW);
    let script = async {
        first_code(&member).await;
        host.revoke_all_invites().unwrap();
        held(&member, |c| c.is_none()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(member.member_invite().borrow().is_none(), "none made anew");
        let members = MemberInvites(setting.clone());
        members.set(false);
        members.set(true);
        first_code(&member).await;
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn a_quick_off_and_on_ends_the_old_code() {
    let (host, at, member) = room().await;
    let setting = on();
    let follow = follow_room(&host, setting.subscribe(), SLOW);
    let script = async {
        let old = first_code(&member).await;
        let members = MemberInvites(setting.clone());
        for _ in 0..3 {
            members.set(false);
            members.set(true);
        }
        next_code(&member, &old).await;
        invites(&host, |kept| {
            kept.iter()
                .filter(|i| i.status == InviteStatus::Live)
                .count()
                == 1
        })
        .await;
        let refused = Room::join(endpoint().await, &dialed(&old, &at), "eve".into()).await;
        assert!(refused.is_err());
    };
    tokio::select! {
        () = follow => panic!("the follow runs while the room does"),
        () = script => {}
    }
}

#[tokio::test]
async fn a_new_host_goes_by_its_own_setting_and_the_old_code_ends() {
    let (host, _, member) = room().await;
    let (theirs, mine) = (on(), on());
    MemberInvites(mine.clone()).set(false);
    let (_, open) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let cy = Room::join(endpoint().await, &open, "cy".into())
        .await
        .unwrap();
    let script = async {
        let old = first_code(&cy).await;
        host.transfer(member.me()).await.unwrap();
        held(&cy, |c| c.is_none()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(cy.member_invite().borrow().is_none(), "off on the new host");
        MemberInvites(mine.clone()).set(true);
        let fresh = first_code(&cy).await;
        assert_ne!(
            parse_invite(&fresh).unwrap().addr.id,
            parse_invite(&old).unwrap().addr.id
        );
        let kept = invites(&member, |i| !i.is_empty()).await;
        assert!(kept.iter().all(|i| i.approval));
    };
    tokio::select! {
        () = follow_room(&host, theirs.subscribe(), SLOW) => panic!("the room goes on"),
        () = follow_room(&member, mine.subscribe(), SLOW) => panic!("the room goes on"),
        () = script => {}
    }
}
