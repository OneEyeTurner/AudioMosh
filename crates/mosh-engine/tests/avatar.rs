//! Avatars on real loopback endpoints: every member's alien reaches everyone, a change follows, the
//! host paces a burst of changes, a malformed avatar never gets in, and a hand-off keeps them all.

mod common;

use std::time::{Duration, Instant};

use common::*;
use mosh_core::avatar::{AVATAR_BURST, AVATAR_EVERY_MS, Avatar};
use mosh_core::ids::{MemberIdx, PeerAddr};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Profile, RoomState};
use mosh_core::wire::{ALPN, GuestMsg, Message};
use mosh_engine::{Room, RoomTicket};

/// Distinct aliens for `n` below 60, the least common multiple of the option counts.
fn alien(n: u8) -> Avatar {
    Avatar::random([n; 8])
}

fn avatar_of(s: &RoomState, who: MemberIdx) -> Option<Avatar> {
    s.members.get(&who).map(|m| m.avatar)
}

async fn host_as(me: Profile) -> (Room, RoomTicket) {
    let room = Room::host(endpoint().await, me).await.unwrap();
    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    (room, ticket)
}

async fn join_as(ticket: &RoomTicket, me: Profile) -> Room {
    Room::join(endpoint().await, ticket, me).await.unwrap()
}

/// The frame for `msg`, with the avatar `from` in its body replaced by the raw bytes `to`.
fn frame_with_avatar<T: Message>(msg: &T, from: Avatar, to: [u8; 8]) -> Vec<u8> {
    let mut body = postcard::to_stdvec(msg).unwrap();
    let from = from.to_bytes();
    let at = body
        .windows(8)
        .position(|w| w == from)
        .expect("the avatar is in the body");
    body[at..at + 8].copy_from_slice(&to);
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(&body);
    frame
}

/// An avatar with bytes no other field of a small message matches, and the same bytes with the
/// skin, the seventh field, one past its last option.
fn marked() -> (Avatar, [u8; 8]) {
    let bytes = [5, 3, 4, 5, 5, 4, 11, 9];
    let mut bad = bytes;
    bad[6] = 12;
    (Avatar::from_bytes(bytes).unwrap(), bad)
}

#[tokio::test]
async fn every_member_s_avatar_reaches_everyone_and_a_change_follows() {
    let (h, ticket) = host_as(Profile::new("host", alien(1))).await;
    let a = join_as(&ticket, Profile::new("ann", alien(2))).await;
    let b = join_as(&ticket, Profile::new("bo", alien(3))).await;
    let want = [(h.me(), alien(1)), (a.me(), alien(2)), (b.me(), alien(3))];
    for r in [&h, &a, &b] {
        wait_state(r, |s| {
            want.iter().all(|(i, av)| avatar_of(s, *i) == Some(*av))
        })
        .await;
    }

    a.set_avatar(alien(4));
    h.set_avatar(alien(5));
    for r in [&h, &a, &b] {
        let s = wait_state(r, |s| {
            avatar_of(s, a.me()) == Some(alien(4)) && avatar_of(s, h.me()) == Some(alien(5))
        })
        .await;
        assert_eq!(avatar_of(&s, b.me()), Some(alien(3)), "bo's own stays");
    }
    assert_eq!(
        (a.avatar(), h.avatar(), b.avatar()),
        (alien(4), alien(5), alien(3))
    );
}

#[tokio::test]
async fn a_name_alone_brings_the_default_alien() {
    let (h, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    let s = wait_state(&h, |s| s.members.len() == 2).await;
    assert_eq!(avatar_of(&s, g.me()), Some(Avatar::default()));
    assert_eq!(avatar_of(&s, h.me()), Some(Avatar::default()));
}

#[tokio::test]
async fn the_host_paces_a_burst_and_lands_the_newest() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let before = wait_state(&a, |s| s.members.len() == 2).await.epoch;
    let changes = 10u8;
    let started = Instant::now();
    for n in 0..changes {
        a.set_avatar(alien(10 + n));
    }
    let newest = alien(10 + changes - 1);
    let landed = tokio::time::timeout(WAIT, async {
        let mut rx = h.state();
        rx.wait_for(|s| avatar_of(s, a.me()) == Some(newest))
            .await
            .unwrap()
            .clone()
    })
    .await
    .expect("the newest avatar never landed");
    let took = started.elapsed();
    // The burst lands at once, then the newest waits one step: one snapshot each, no more.
    let snapshots = landed.epoch - before;
    eprintln!(
        "a burst of {changes} avatar changes: {snapshots} snapshots, the newest after {} ms",
        took.as_millis()
    );
    assert_eq!(snapshots, u64::from(AVATAR_BURST) + 1);
    // The count proves the pacing. `WAIT` bounds the wait, so a slow runner cannot fail this.
    let step = Duration::from_millis(AVATAR_EVERY_MS);
    assert!(took >= step - Duration::from_millis(100), "{took:?}");
    // Nothing else lands later.
    tokio::time::sleep(step).await;
    assert_eq!(h.state().borrow().epoch, landed.epoch);
}

#[tokio::test]
async fn a_rejoin_brings_its_alien_and_drops_the_change_that_waited() {
    let (h, ticket) = host().await;
    let ep = endpoint().await;
    let mut raw =
        RawGuest::join_as(ep.clone(), &ticket, "ann", PeerAddr::default(), alien(1)).await;
    let me = raw.me;
    // The burst lands; the change after it waits for the host's next step.
    for n in 2..=u8::try_from(AVATAR_BURST).unwrap() + 2 {
        raw.send_msg(&GuestMsg::Intent(Intent::SetAvatar(alien(n))))
            .await;
    }
    let last_landed = alien(u8::try_from(AVATAR_BURST).unwrap() + 1);
    wait_state(&h, |s| avatar_of(s, me) == Some(last_landed)).await;
    // The connection drops and the same device comes back, before the waiting change is due,
    // with the alien it has now.
    raw.conn.close(0u32.into(), b"gone");
    let back = RawGuest::join_as(ep, &ticket, "ann", PeerAddr::default(), alien(40)).await;
    assert_eq!(back.me, me);
    wait_state(&h, |s| {
        avatar_of(s, me) == Some(alien(40)) && s.members.get(&me).is_some_and(|m| !m.is_away())
    })
    .await;
    // The change from before the drop never lands over it.
    tokio::time::sleep(Duration::from_millis(AVATAR_EVERY_MS + 1000)).await;
    assert_eq!(avatar_of(&h.state().borrow(), me), Some(alien(40)));
}

#[tokio::test]
async fn a_hello_with_a_malformed_avatar_never_gets_in() {
    let (h, ticket) = host().await;
    let (avatar, bad) = marked();
    let hello = GuestMsg::Hello {
        invite: ticket.invite,
        name: "trudy".into(),
        addr: PeerAddr::default(),
        avatar,
        listen_only: false,
        pass: None,
    };
    let ep = endpoint().await;
    let conn = ep.connect(ticket.addr.clone(), ALPN).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send.write_all(&frame_with_avatar(&hello, avatar, bad))
        .await
        .unwrap();
    // No Welcome: the host hangs up.
    let read = tokio::time::timeout(WAIT, recv.read_to_end(1 << 20)).await;
    let got = read.expect("the host never hung up");
    assert!(got.is_err() || got.unwrap().is_empty(), "the host answered");
    assert_eq!(h.state().borrow().members.len(), 1);

    // The same Hello with the avatar intact joins.
    let ok = RawGuest::join(&ticket, "ann").await;
    let s = wait_state(&h, |s| s.members.len() == 2).await;
    assert_eq!(avatar_of(&s, ok.me), Some(Avatar::default()));
}

#[tokio::test]
async fn an_intent_with_a_malformed_avatar_ends_its_session() {
    let (h, ticket) = host().await;
    let watcher = guest(&ticket, "bo").await;
    let mut raw = RawGuest::join(&ticket, "trudy").await;
    wait_state(&watcher, |s| s.members.len() == 3).await;
    let (avatar, bad) = marked();
    let set = GuestMsg::Intent(Intent::SetAvatar(avatar));
    let _ = raw.try_send(&frame_with_avatar(&set, avatar, bad)).await;
    // A broken frame is a protocol error: the host drops the sender, and no one ever sees an
    // avatar change.
    let s = wait_state(&h, |s| s.members.len() == 2).await;
    assert!(s.members.values().all(|m| m.avatar == Avatar::default()));
    assert!(!s.members.contains_key(&raw.me));
    let seen = wait_state(&watcher, |s| s.members.len() == 2).await;
    assert!(seen.members.values().all(|m| m.avatar == Avatar::default()));
}

#[tokio::test]
async fn avatars_carry_over_when_the_host_hands_off() {
    let (h, ticket) = host_as(Profile::new("host", alien(1))).await;
    let a = join_as(&ticket, Profile::new("ann", alien(2))).await;
    let b = join_as(&ticket, Profile::new("bo", alien(3))).await;
    b.set_avatar(alien(6));
    wait_state(&a, |s| {
        s.members.len() == 3 && avatar_of(s, b.me()) == Some(alien(6))
    })
    .await;
    h.leave().await;
    let settled = |s: &RoomState| {
        s.host == a.me() && s.members.len() == 2 && s.members.values().all(|m| !m.is_away())
    };
    for r in [&a, &b] {
        let s = wait_state(r, settled).await;
        assert_eq!(avatar_of(&s, a.me()), Some(alien(2)));
        assert_eq!(avatar_of(&s, b.me()), Some(alien(6)));
    }
    // A change after the hand-off reaches the new host and through it everyone.
    b.set_avatar(alien(7));
    wait_state(&a, |s| avatar_of(s, b.me()) == Some(alien(7))).await;
}
