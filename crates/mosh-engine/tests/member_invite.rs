//! A member's invite between real endpoints on loopback: who is sent the host's code, who may
//! fetch it from a member, and what the friend does with it.
mod common;

use std::time::Duration;

use common::freeze::Peer;
use common::*;
use mosh_core::avatar::Avatar;
use mosh_core::invite::InviteToken;
use mosh_core::room::Profile;
use mosh_core::wire::{ALPN_35, HostMsg, ProfileJoinCode, encode_frame};
use mosh_engine::{Room, RoomTicket};

/// Waits until `room` holds `want` as the code its friends knock with.
async fn wait_code(room: &Room, want: Option<&str>) {
    let mut rx = room.member_invite();
    let held = rx.wait_for(|c| c.as_ref().map(ProfileJoinCode::as_str) == want);
    tokio::time::timeout(WAIT, held)
        .await
        .expect("the code never matched")
        .unwrap();
}

/// Every member invite code `raw` reads until `quiet` passes with no message of any kind, or the
/// connection ends.
async fn codes_read(raw: &mut RawGuest, quiet: Duration) -> Vec<Option<String>> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(quiet, raw.next_msg()).await {
        if let HostMsg::MemberInvite(c) = msg {
            read.push(c.map(|c| c.as_str().to_owned()));
        }
    }
    read
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_hold_the_hosts_member_code_until_it_changes_or_is_taken_back() {
    let (h, ticket) = host().await;
    let (first, second) = (code(h.peer(), 1), code(h.peer(), 2));
    let early = guest(&ticket, "early").await;
    assert!(early.member_invite().borrow().is_none());
    h.set_member_invite(Some(first.clone())).unwrap();
    wait_code(&early, Some(&first)).await;
    let late = guest(&ticket, "late").await;
    wait_code(&late, Some(&first)).await;
    assert!(
        h.member_invite().borrow().is_none(),
        "a host is sent no code"
    );
    h.set_member_invite(Some(second.clone())).unwrap();
    for g in [&early, &late] {
        wait_code(g, Some(&second)).await;
        assert!(
            g.profile_join().borrow().is_none(),
            "the two codes are apart"
        );
    }
    h.set_member_invite(None).unwrap();
    for g in [&early, &late] {
        wait_code(g, None).await;
    }
    assert!(early.set_member_invite(Some(first)).is_err(), "host only");
    assert!(h.set_member_invite(Some("mosh2 no".into())).is_err());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_guest_and_a_listener_are_sent_no_member_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    let mut new = RawGuest::join(&ticket, "new").await;
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_35).await;
    let listener = Profile {
        listen_only: true,
        ..Profile::new("listener", Avatar::default())
    };
    let listener = Room::join(endpoint().await, &ticket, listener)
        .await
        .unwrap();
    h.set_member_invite(None).unwrap();
    h.set_member_invite(Some(shared.clone())).unwrap();
    let quiet = Duration::from_millis(500);
    let read = codes_read(&mut new, quiet).await;
    assert_eq!(read.last(), Some(&Some(shared)));
    assert!(codes_read(&mut old, quiet).await.is_empty());
    assert!(old.conn.close_reason().is_none());
    assert!(listener.member_invite().borrow().is_none());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_member_is_never_sent_the_member_code_that_replaces_its_own() {
    let (h, ticket) = host().await;
    let stays = guest(&ticket, "stays").await;
    for round in 0..20u8 {
        let mut kicked = RawGuest::join(&ticket, "kicked").await;
        let fresh = code(h.peer(), 100 + round);
        h.kick(kicked.me).unwrap();
        // Queued right behind the kick, while the kicked member's connection lingers.
        h.set_member_invite(Some(fresh.clone())).unwrap();
        let read = codes_read(&mut kicked, WAIT).await;
        assert!(!read.contains(&Some(fresh.clone())), "round {round}");
        wait_code(&stays, Some(&fresh)).await;
    }
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_or_handed_over_member_forgets_the_member_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    let kicked = guest(&ticket, "kicked").await;
    let heir = guest(&ticket, "heir").await;
    for g in [&kicked, &heir] {
        wait_code(g, Some(&shared)).await;
    }
    h.kick(kicked.me()).unwrap();
    wait_code(&kicked, None).await;
    h.transfer(heir.me()).await.unwrap();
    wait_state(&heir, |s| s.host == heir.me()).await;
    wait_code(&heir, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_forgets_the_member_code_once_its_link_is_lost() {
    let (h, ticket) = Peer::host("host").await;
    let g = guest(&ticket, "ann").await;
    let shared = code(h.peer(), 1);
    h.set_member_invite(Some(shared.clone())).unwrap();
    wait_code(&g, Some(&shared)).await;
    h.freeze();
    let mut rx = g.member_invite();
    tokio::time::timeout(Duration::from_secs(16), rx.wait_for(Option::is_none))
        .await
        .expect("still held after the host vanished")
        .unwrap();
}

/// The room's state is the lying host's own word, so the connection's key vouches for a code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_code_that_names_another_computer_is_dropped_and_the_link_stays() {
    let ep = endpoint().await;
    let host = mosh_core::ids::PeerId(*ep.id().as_bytes());
    let victim = stranger();
    let ticket = RoomTicket {
        addr: ep.addr(),
        invite: InviteToken([1; 16]),
    };
    let lying = tokio::spawn(lying_host(ep, victim));
    let g = guest(&ticket, "ann").await;
    let (conn, mut send) = lying.await.unwrap();
    let mut say = async |code: String| {
        let msg = HostMsg::MemberInvite(Some(ProfileJoinCode::new(code).unwrap()));
        send.write_all(&encode_frame(&msg)).await.unwrap();
    };
    let own = code(host, 1);
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    say(code(victim, 2)).await;
    wait_code(&g, None).await;
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    say("mosh2aaaa".into()).await;
    wait_code(&g, None).await;
    assert!(conn.close_reason().is_none(), "the link stays");
}
