mod common;

use std::net::Ipv4Addr;
use std::time::Duration;

use common::*;
use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::invite::InvitePolicy;
use mosh_core::room::{Intent, Mode, ModeKind, Reject, RoomState};
use mosh_core::wire::{
    ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24, ALPN_25, GuestMsg, HostMsg, MAX_STAGE,
};
use mosh_engine::{Room, RoomTicket};

async fn multi_host() -> (Room, RoomTicket) {
    let (host, ticket) = host().await;
    host.intent(Intent::SetMode(ModeKind::Multi));
    wait_state(&host, |s| s.mode == Mode::Multi).await;
    (host, ticket)
}

async fn seated(host: &Room, ticket: &RoomTicket, name: &str) -> Room {
    let g = guest(ticket, name).await;
    g.intent(info());
    let k = key(g.me(), 1);
    wait_state(host, |s| s.on_stage(k)).await;
    g
}

async fn drain(raw: &mut RawGuest) -> Vec<HostMsg> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), raw.next_msg()).await
    {
        read.push(msg);
    }
    read
}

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

#[tokio::test]
async fn a_guest_that_sets_another_members_seat_level_gets_not_yours() {
    let (host, ticket) = multi_host().await;
    let a = seated(&host, &ticket, "ann").await;
    let b = seated(&host, &ticket, "bo").await;
    let (ka, kb) = (key(a.me(), 1), key(b.me(), 1));
    let mut raw = RawGuest::join(&ticket, "raw").await;
    for member in [a.me(), b.me(), host.me()] {
        let k = key(member, 1);
        raw.send_msg(&GuestMsg::Intent(Intent::SetSeatLevel { key: k, level: 5 }))
            .await;
        raw.send_raw_audio(member, 1, 0, &[0u8; 4]);
    }
    let read = drain(&mut raw).await;
    let got = rejects(&read);
    assert_eq!(
        got,
        [&Reject::NotYours, &Reject::NotYours, &Reject::NotSeated]
    );
    let s = host.state().borrow().clone();
    assert_eq!(s.seat(ka).unwrap().level, 100);
    assert_eq!(s.seat(kb).unwrap().level, 100);
    assert!(s.stage.iter().all(|seat| seat.set_by.is_none()));
    a.intent(Intent::SetSeatLevel { key: ka, level: 40 });
    host.intent(Intent::SetSeatLevel { key: kb, level: 20 });
    let s = wait_state(&b, |s| {
        s.seat(ka).is_some_and(|x| x.level == 40) && s.seat(kb).is_some_and(|x| x.level == 20)
    })
    .await;
    assert_eq!(s.seat(ka).unwrap().set_by, None);
    assert_eq!(s.seat(kb).unwrap().set_by, Some(host.me()));
}

const OLDER: [&[u8]; 6] = [ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24, ALPN_25];

#[tokio::test]
async fn an_older_guest_in_a_multi_room_sees_open_with_its_own_seat() {
    for alpn in OLDER {
        an_older_guest_sees_open_with_its_own_seat(alpn).await;
    }
}

async fn an_older_guest_sees_open_with_its_own_seat(alpn: &[u8]) {
    let (host, ticket) = multi_host().await;
    let a = seated(&host, &ticket, "ann").await;
    let ka = key(a.me(), 1);
    let mut old = RawGuest::join_speaking(&ticket, "old", alpn).await;
    assert_eq!(old.conn.alpn(), alpn);
    assert_eq!(old.state.mode, Mode::Open);
    assert_eq!(old.state.first_seat(), Some(ka));
    assert_eq!(old.state.stage.len(), 1);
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

#[tokio::test]
async fn a_full_stage_turns_an_older_guest_away_with_wrong_mode() {
    for alpn in OLDER {
        a_full_stage_turns_away_with_wrong_mode(alpn).await;
    }
}

async fn a_full_stage_turns_away_with_wrong_mode(alpn: &[u8]) {
    let (host, ticket) = multi_host().await;
    let mut seats = Vec::new();
    for i in 0..MAX_STAGE {
        seats.push(seated(&host, &ticket, &format!("g{i}")).await);
    }
    assert_eq!(host.state().borrow().stage.len(), MAX_STAGE);
    let mut old = RawGuest::join_speaking(&ticket, "old", alpn).await;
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

#[tokio::test]
async fn a_new_guest_joins_an_older_host() {
    for alpn in OLDER {
        a_new_guest_joins_a_host_that_speaks_only(alpn).await;
    }
}

async fn a_new_guest_joins_a_host_that_speaks_only(alpn: &[u8]) {
    let old = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(SecretKey::generate())
        .alpns(vec![alpn.to_vec()])
        .bind()
        .await
        .unwrap();
    let host = Room::host(old, "host".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let a = guest(&ticket, "ann").await;
    a.intent(info());
    let ka = key(a.me(), 1);
    let s = wait_state(&a, |s| s.on_stage(ka)).await;
    assert_eq!(s.mode, Mode::Open);
    assert_eq!(s.stage.len(), 1);
    assert_eq!((s.stage[0].level, s.stage[0].set_by), (100, None));
    a.intent(Intent::SetSeatLevel { key: ka, level: 10 });
    a.intent(Intent::LeaveStage(ka));
    let b = guest(&ticket, "bo").await;
    wait_state(&a, |s| s.members.contains_key(&b.me())).await;
    assert!(host.state().borrow().on_stage(ka));
    assert_eq!(host.state().borrow().members.len(), 3);
}
