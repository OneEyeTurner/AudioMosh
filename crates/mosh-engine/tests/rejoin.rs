//! Coming back to a room on the device key, as the app does after it restarts for an update.

mod common;

use std::time::Duration;

use common::{WAIT, endpoint, host, wait_state};
use mosh_core::ids::{PeerId, RoomId};
use mosh_engine::{Contact, RejoinError, Relays, Room, SecretKey, bind};

async fn endpoint_of(key: &SecretKey) -> mosh_engine::Endpoint {
    bind(key.clone(), Relays::Disabled).await.unwrap()
}

async fn device(key: &SecretKey, ticket: &mosh_engine::RoomTicket, name: &str) -> Room {
    Room::join(endpoint_of(key).await, ticket, name.into())
        .await
        .unwrap()
}

fn peer(key: &SecretKey) -> PeerId {
    PeerId(*key.public().as_bytes())
}

#[tokio::test]
async fn a_member_that_left_comes_back_on_its_key() {
    let (h, ticket) = host().await;
    let key = SecretKey::generate();
    let ann = device(&key, &ticket, "ann").await;
    let state = ann.state().borrow().clone();
    let contacts = Contact::of_room(&state);
    ann.leave().await;
    wait_state(&h, |s| s.members.len() == 1).await;

    let back = Room::rejoin(endpoint_of(&key).await, state.id, &contacts, "ann".into())
        .await
        .unwrap();
    let seen = wait_state(&h, |s| s.members.len() == 2).await;
    assert_eq!(seen.members[&back.me()].peer, peer(&key));
    assert!(!back.is_host());
}

#[tokio::test]
async fn a_device_the_host_never_let_in_is_not_admitted() {
    let (h, _ticket) = host().await;
    let state = h.state().borrow().clone();
    let contacts = Contact::of_room(&state);
    let tried = Room::rejoin(endpoint().await, state.id, &contacts, "eve".into()).await;
    assert_eq!(tried.err(), Some(RejoinError::NotAdmitted));
    assert_eq!(h.state().borrow().members.len(), 1);

    let none = Room::rejoin(endpoint().await, state.id, &[], "eve".into()).await;
    assert_eq!(none.err(), Some(RejoinError::Unreachable));
}

#[tokio::test]
async fn a_rejoin_skips_its_own_key_and_members_that_do_not_host() {
    let (h, ticket) = host().await;
    let bob = common::guest(&ticket, "bob").await;
    let key = SecretKey::generate();
    let ann = device(&key, &ticket, "ann").await;
    let state = wait_state(&ann, |s| s.members.len() == 3).await;
    let host_contact = Contact::of_room(&state).remove(0);
    let bob_contact = Contact::of_room(&state)
        .into_iter()
        .find(|c| c.peer == bob.peer())
        .unwrap();
    let own = Contact {
        peer: peer(&key),
        addr: Default::default(),
    };
    ann.leave().await;
    wait_state(&h, |s| s.members.len() == 2).await;

    // Bob is a guest, so he refuses the connection, and the host is next.
    let contacts = [own, bob_contact.clone(), host_contact];
    let back = Room::rejoin(endpoint_of(&key).await, state.id, &contacts, "ann".into())
        .await
        .unwrap();
    wait_state(&h, |s| s.members.len() == 3).await;
    back.leave().await;
    wait_state(&h, |s| s.members.len() == 2).await;

    // With only guests to try, no one hosts the room for this device.
    let tried = Room::rejoin(
        endpoint_of(&key).await,
        state.id,
        &[bob_contact],
        "ann".into(),
    )
    .await;
    assert_eq!(tried.err(), Some(RejoinError::Ended));
}

#[tokio::test]
async fn a_host_of_another_room_is_left_at_once() {
    let (h, ticket) = host().await;
    let key = SecretKey::generate();
    let ann = device(&key, &ticket, "ann").await;
    let state = ann.state().borrow().clone();
    let contacts = Contact::of_room(&state);
    ann.leave().await;
    wait_state(&h, |s| s.members.len() == 1).await;

    // The host lets the device in, but it hosts another room than the one the device asks for.
    let other = RoomId([0xAB; 16]);
    assert_ne!(other, state.id);
    let tried = Room::rejoin(endpoint_of(&key).await, other, &contacts, "ann".into()).await;
    assert_eq!(tried.err(), Some(RejoinError::Ended));
    // It left as it does on purpose, so it is gone well before the away grace.
    tokio::time::timeout(WAIT, wait_state(&h, |s| s.members.len() == 1))
        .await
        .expect("the device that turned the room down stayed as a ghost");
    let ghost = h
        .state()
        .borrow()
        .members
        .values()
        .any(|m| m.peer == peer(&key));
    assert!(!ghost);
}

#[tokio::test]
async fn an_old_host_comes_back_after_its_hand_off() {
    let key = SecretKey::generate();
    let h = Room::host(endpoint_of(&key).await, "host".into())
        .await
        .unwrap();
    let (_, ticket) = h
        .invite(mosh_core::invite::InvitePolicy::OPEN, None)
        .await
        .unwrap();
    let bob = common::guest(&ticket, "bob").await;
    let state = wait_state(&h, |s| s.members.len() == 2).await;
    let contacts = Contact::of_room(&state);
    assert_eq!(contacts[0].peer, peer(&key), "the host comes first");
    h.leave().await;
    wait_state(&bob, |s| s.members.len() == 1).await;
    assert!(bob.is_host());

    let back = tokio::time::timeout(
        Duration::from_secs(20),
        Room::rejoin(endpoint_of(&key).await, state.id, &contacts, "host".into()),
    )
    .await
    .expect("the rejoin hung")
    .unwrap();
    let seen = wait_state(&bob, |s| s.members.len() == 2).await;
    assert_eq!(seen.id, state.id, "a host change keeps the room id");
    assert_eq!(seen.members[&back.me()].peer, peer(&key));
}

#[tokio::test]
async fn an_old_host_that_a_later_host_locked_out_stays_out_after_the_next_host_change() {
    let key = SecretKey::generate();
    let h = Room::host(endpoint_of(&key).await, "host".into())
        .await
        .unwrap();
    let (_, ticket) = h
        .invite(mosh_core::invite::InvitePolicy::OPEN, None)
        .await
        .unwrap();
    let bob = common::guest(&ticket, "bob").await;
    let cy = common::guest(&ticket, "cy").await;
    wait_state(&cy, |s| s.members.len() == 3).await;
    h.leave().await;
    let s = wait_state(&cy, |s| s.members.len() == 2 && s.host == bob.me()).await;
    assert_eq!(s.former, [peer(&key)], "the old host is vouched for");

    // Bob turns off every link, which locks out the old host he vouched for, and hands off.
    bob.revoke_all_invites().unwrap();
    // The snapshot that carries it must reach Cy before the hand-off. Not a check: the rejoin is.
    let mut rx = cy.state();
    let _ = tokio::time::timeout(WAIT, rx.wait_for(|s| s.former.is_empty())).await;
    bob.leave().await;
    let s = wait_state(&cy, |s| s.members.len() == 1).await;
    assert!(cy.is_host());

    let cy_contact = Contact::of_room(&s).remove(0);
    let tried = tokio::time::timeout(
        Duration::from_secs(20),
        Room::rejoin(endpoint_of(&key).await, s.id, &[cy_contact], "host".into()),
    )
    .await
    .expect("the rejoin hung");
    assert_eq!(tried.err(), Some(RejoinError::NotAdmitted));
}

#[tokio::test]
async fn a_room_on_another_version_stays_worth_a_try() {
    const OLD: &[u8] = b"audiomosh/5";
    let old_host = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .alpns(vec![OLD.to_vec()])
        .bind()
        .await
        .unwrap();
    let contact = Contact {
        peer: PeerId(*old_host.id().as_bytes()),
        addr: mosh_core::ids::PeerAddr {
            relay: None,
            direct: old_host.addr().ip_addrs().copied().collect(),
        },
    };
    tokio::spawn(async move {
        while let Some(incoming) = old_host.accept().await {
            if let Ok(connecting) = incoming.accept() {
                let _ = connecting.await;
            }
        }
    });
    let tried = Room::rejoin(endpoint().await, RoomId([1; 16]), &[contact], "ann".into()).await;
    let e = tried.err().expect("rejoined a host on another version");
    assert_eq!(e, RejoinError::OtherVersion);
    assert!(e.may_pass());
}

#[tokio::test]
async fn a_member_that_does_not_answer_keeps_the_room_worth_a_try() {
    let (h, ticket) = host().await;
    let bob = common::guest(&ticket, "bob").await;
    let state = wait_state(&h, |s| s.members.len() == 2).await;
    let bob_contact = Contact::of_room(&state)
        .into_iter()
        .find(|c| c.peer == bob.peer())
        .unwrap();
    // The last host this device knew has no address to dial now, and Bob is a guest, so he
    // refuses. A host may still be out there: the room has not ended for this device.
    let gone = Contact {
        peer: peer(&SecretKey::generate()),
        addr: Default::default(),
    };
    let key = SecretKey::generate();
    let tried = Room::rejoin(
        endpoint_of(&key).await,
        state.id,
        &[gone, bob_contact],
        "ann".into(),
    )
    .await;
    let e = tried.err().expect("rejoined through a guest");
    assert_eq!(e, RejoinError::Unreachable);
    assert!(e.may_pass());
}
