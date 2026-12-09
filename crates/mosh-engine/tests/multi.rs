//! Multi on real loopback endpoints: who may set a seat's level, and what a member of AudioMosh
//! 0.4.0, on `audiomosh/20`, sees of a room that runs Multi.

mod common;

use std::net::Ipv4Addr;
use std::time::Duration;

use common::*;
use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Mode, ModeKind, Reject, RoomState};
use mosh_core::wire::{ALPN_20, GuestMsg, HostMsg, MAX_STAGE};
use mosh_engine::{Room, RoomTicket};

async fn multi_host() -> (Room, RoomTicket) {
    let (host, ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Multi));
    wait_state(&host, |s| s.mode == Mode::Multi).await;
    (host, ticket)
}

/// A guest that shares source 1 and so takes a free seat.
async fn seated(host: &Room, ticket: &RoomTicket, name: &str) -> Room {
    let g = guest(ticket, name).await;
    g.intent(info());
    let k = key(g.me(), 1);
    wait_state(host, |s| s.on_stage(k)).await;
    g
}

/// What `raw` reads until it hears nothing for half a second.
async fn drain(raw: &mut RawGuest) -> Vec<HostMsg> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), raw.next_msg()).await
    {
        read.push(msg);
    }
    read
}

/// The last room `read` shows.
fn last_state(read: &[HostMsg]) -> &RoomState {
    read.iter()
        .rev()
        .find_map(|m| match m {
            HostMsg::State(s) => Some(s),
            _ => None,
        })
        .expect("a state")
}

fn rejects(read: &[HostMsg]) -> Vec<&Reject> {
    read.iter()
        .filter_map(|m| match m {
            HostMsg::Rejected(r) => Some(r),
            _ => None,
        })
        .collect()
}

/// The host stamps the sender from the connection: no member index in a message makes a seat
/// level someone else's to set. The key it names is the only claim a guest can make.
#[tokio::test]
async fn a_guest_that_sets_another_members_seat_level_gets_not_yours() {
    let (host, ticket) = multi_host().await;
    let a = seated(&host, &ticket, "ann").await;
    let b = seated(&host, &ticket, "bo").await;
    let (ka, kb) = (key(a.me(), 1), key(b.me(), 1));
    let mut raw = RawGuest::join(&ticket, "raw").await;
    // Whichever member it names, and whatever datagrams claim, the seat stays as it was.
    for member in [a.me(), b.me(), host.me()] {
        let k = key(member, 1);
        raw.send_msg(&GuestMsg::Intent(Intent::SetSeatLevel { key: k, level: 5 }))
            .await;
        raw.send_raw_audio(member, 1, 0, &[0u8; 4]);
    }
    let read = drain(&mut raw).await;
    let got = rejects(&read);
    // Ann's and bo's seats are someone else's. The host has none: no seat to set.
    assert_eq!(
        got,
        [&Reject::NotYours, &Reject::NotYours, &Reject::NotSeated]
    );
    let s = host.state().borrow().clone();
    assert_eq!(s.seat(ka).unwrap().level, 100);
    assert_eq!(s.seat(kb).unwrap().level, 100);
    assert!(s.stage.iter().all(|seat| seat.set_by.is_none()));
    // Its own member, and the host, may.
    a.intent(Intent::SetSeatLevel { key: ka, level: 40 });
    host.intent(Intent::SetSeatLevel { key: kb, level: 20 });
    let s = wait_state(&b, |s| {
        s.seat(ka).is_some_and(|x| x.level == 40) && s.seat(kb).is_some_and(|x| x.level == 20)
    })
    .await;
    assert_eq!(s.seat(ka).unwrap().set_by, None);
    assert_eq!(s.seat(kb).unwrap().set_by, Some(host.me()));
}

/// 0.4.0 knows one stage, four modes and no seat level. In a Multi room it is told Open, with
/// its own seat as the stage, and it stays.
#[tokio::test]
async fn a_0_4_0_guest_in_a_multi_room_sees_open_with_its_own_seat() {
    let (host, ticket) = multi_host().await;
    let a = seated(&host, &ticket, "ann").await;
    let ka = key(a.me(), 1);
    let mut old = RawGuest::join_old(&ticket, "old").await;
    assert_eq!(old.conn.alpn(), ALPN_20);
    // Joined: the welcome shows Open and the one stage, the first seat, ann's.
    assert_eq!(old.state.mode, Mode::Open);
    assert_eq!(old.state.first_seat(), Some(ka));
    assert_eq!(old.state.stage.len(), 1);
    // It shares, and takes a free seat: its own is now its stage.
    old.send_msg(&GuestMsg::Intent(info())).await;
    let ko = key(old.me, 1);
    let b = seated(&host, &ticket, "bo").await;
    a.intent(Intent::SetSeatLevel { key: ka, level: 10 });
    wait_state(&host, |s| s.seat(ka).is_some_and(|x| x.level == 10)).await;
    assert_eq!(host.state().borrow().stage.len(), 3);
    let read = drain(&mut old).await;
    let shown = last_state(&read);
    assert_eq!(shown.mode, Mode::Open);
    assert_eq!(shown.first_seat(), Some(ko));
    assert_eq!(shown.stage.len(), 1);
    assert_eq!((shown.stage[0].level, shown.stage[0].set_by), (100, None));
    assert!(shown.members.contains_key(&b.me()));
    assert!(old.conn.close_reason().is_none());
    assert!(!host.state().borrow().members[&old.me].is_away());
}

/// A full stage tells a member on this build `StageFull`, and 0.4.0, which has no such word,
/// "not allowed in the current mode".
#[tokio::test]
async fn a_full_stage_turns_a_0_4_0_guest_away_with_wrong_mode() {
    let (host, ticket) = multi_host().await;
    let mut seats = Vec::new();
    for i in 0..MAX_STAGE {
        seats.push(seated(&host, &ticket, &format!("g{i}")).await);
    }
    assert_eq!(host.state().borrow().stage.len(), MAX_STAGE);
    let mut old = RawGuest::join_old(&ticket, "old").await;
    let mut new = RawGuest::join(&ticket, "new").await;
    for raw in [&mut old, &mut new] {
        raw.send_msg(&GuestMsg::Intent(info())).await;
        let me = key(raw.me, 1);
        raw.send_msg(&GuestMsg::Intent(Intent::TakeStage(me))).await;
    }
    let (read_old, read_new) = (drain(&mut old).await, drain(&mut new).await);
    assert_eq!(rejects(&read_old), [&Reject::WrongMode]);
    assert_eq!(rejects(&read_new), [&Reject::StageFull]);
    assert!(old.conn.close_reason().is_none());
}

/// A guest on this build joins a host that speaks only `audiomosh/20`, as 0.4.0 does, and reads
/// the room as 0.4.0 lays it out.
#[tokio::test]
async fn a_new_guest_joins_a_host_that_speaks_only_audiomosh_20() {
    let old = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(SecretKey::generate())
        .alpns(vec![ALPN_20.to_vec()])
        .bind()
        .await
        .unwrap();
    let host = Room::host(old, "host".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let a = guest(&ticket, "ann").await;
    a.intent(info());
    let ka = key(a.me(), 1);
    // The share took the empty Open stage, and the guest reads it in 0.4.0's layout.
    let s = wait_state(&a, |s| s.on_stage(ka)).await;
    assert_eq!(s.mode, Mode::Open);
    assert_eq!(s.stage.len(), 1);
    assert_eq!((s.stage[0].level, s.stage[0].set_by), (100, None));
    // It cannot ask for what 0.4.0 lacks, and stays.
    a.intent(Intent::SetSeatLevel { key: ka, level: 10 });
    a.intent(Intent::LeaveStage(ka));
    let b = guest(&ticket, "bo").await;
    wait_state(&a, |s| s.members.contains_key(&b.me())).await;
    assert!(host.state().borrow().on_stage(ka));
    assert_eq!(host.state().borrow().members.len(), 3);
}
