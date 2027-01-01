//! Who may change a room's mode, over real connections.

mod common;

use common::*;
use mosh_core::room::{Intent, Mode, ModeKind, Reject};
use mosh_core::turns::{Slot, TurnRule};
use mosh_core::wire::{ALPN_35, GuestMsg, HostMsg};
use mosh_engine::{Room, RoomEvent};

async fn refusal(room: &Room) -> Reject {
    tokio::time::timeout(WAIT, async {
        loop {
            match room.next_event().await {
                Some(RoomEvent::Rejected(r)) => return r,
                Some(_) => {}
                None => panic!("the room ended"),
            }
        }
    })
    .await
    .expect("no refusal came")
}

#[tokio::test]
async fn a_guest_changes_the_mode_at_a_pace_until_the_host_locks_it() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;

    a.intent(Intent::SetMode(ModeKind::Queue));
    let seen = wait_state(&b, |s| s.mode == Mode::Queue).await;
    assert_eq!(seen.mode_by, Some(a.me()));
    b.intent(Intent::SetMode(ModeKind::Open));
    assert_eq!(refusal(&b).await, Reject::ModeTooSoon);

    // The host does not wait, and neither does its lock.
    h.intent(Intent::SetMode(ModeKind::Elected));
    let seen = wait_state(&b, |s| s.mode == Mode::Elected).await;
    assert_eq!(seen.mode_by, Some(h.me()));
    h.intent(Intent::SetModeLock(true));
    wait_state(&b, |s| s.mode_locked).await;
    b.intent(Intent::SetMode(ModeKind::Open));
    assert_eq!(refusal(&b).await, Reject::ModeLocked);
    b.intent(Intent::SetModeLock(false));
    assert_eq!(refusal(&b).await, Reject::NotHost);
    let now = h.state().borrow().clone();
    assert_eq!((now.mode, now.mode_locked), (Mode::Elected, true));
}

#[tokio::test]
async fn a_member_before_38_reads_a_locked_room_as_the_hosts_alone() {
    let (h, ticket) = host().await;
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_35).await;
    assert!(old.state.mode_locked, "its layout has no lock");
    h.intent(Intent::SetModeLock(true));
    wait_state(&h, |s| s.mode_locked).await;
    old.send_msg(&GuestMsg::Intent(Intent::SetMode(ModeKind::Queue)))
        .await;
    let refused = tokio::time::timeout(WAIT, async {
        loop {
            match old.next_msg().await {
                Some(HostMsg::Rejected(r)) => return r,
                Some(_) => {}
                None => panic!("the host dropped the old member"),
            }
        }
    })
    .await
    .expect("no refusal came");
    assert_eq!(refused, Reject::NotHost);
}

#[tokio::test]
async fn the_host_draws_the_shuffle_seed_of_a_guests_turns() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    wait_state(&a, |s| s.members.len() == 2).await;
    a.intent(Intent::SetTurns {
        rule: TurnRule::in_turn(Slot::Song, &[h.me(), a.me()]),
        seed: 7,
    });
    let turns = wait_state(&h, |s| s.turns.is_some()).await.turns.unwrap();
    assert_ne!(turns.seed, 7, "the guest's seed was taken");
}
