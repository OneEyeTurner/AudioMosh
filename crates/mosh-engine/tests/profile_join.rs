//! The host's Discord join code on its members' side: who is sent it, when it goes, and what a
//! host cannot make a member believe.
mod common;

use std::time::Duration;

use common::freeze::Peer;
use common::*;
use iroh::endpoint::{Connection, SendStream};
use mosh_core::avatar::Avatar;
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId};
use mosh_core::invite::InviteToken;
use mosh_core::room::{Profile, RoomState, join};
use mosh_core::wire::{ALPN, ALPN_32, HostMsg, ProfileJoinCode, encode_frame};
use mosh_engine::{Endpoint, Room, RoomTicket, SecretKey};

/// The join code of a ticket for `host`.
fn code(host: PeerId, token: u8) -> String {
    let ticket = RoomTicket {
        invite: InviteToken([token; 16]),
        ..RoomTicket::on_key(host).unwrap()
    };
    ticket.join_code()
}

fn stranger() -> PeerId {
    PeerId(*SecretKey::generate().public().as_bytes())
}

/// Waits until `room` holds `want` as its host's code.
async fn wait_code(room: &Room, want: Option<&str>) {
    let mut rx = room.profile_join();
    let held = rx.wait_for(|c| c.as_ref().map(ProfileJoinCode::as_str) == want);
    tokio::time::timeout(WAIT, held)
        .await
        .expect("the code never matched")
        .unwrap();
}

/// Every join code message `raw` reads until `quiet` passes with none of any kind, or the
/// connection ends.
async fn codes_read(raw: &mut RawGuest, quiet: Duration) -> Vec<Option<String>> {
    let mut read = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(quiet, raw.next_msg()).await {
        if let HostMsg::ProfileJoin(c) = msg {
            read.push(c.map(|c| c.as_str().to_owned()));
        }
    }
    read
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_hold_the_hosts_code_until_it_changes_or_is_taken_back() {
    let (h, ticket) = host().await;
    let (first, second) = (code(h.peer(), 1), code(h.peer(), 2));
    let early = guest(&ticket, "early").await;
    assert!(early.profile_join().borrow().is_none());
    h.set_profile_join(Some(first.clone())).unwrap();
    wait_code(&early, Some(&first)).await;
    let late = guest(&ticket, "late").await;
    wait_code(&late, Some(&first)).await;
    assert!(
        h.profile_join().borrow().is_none(),
        "a host is sent no code"
    );
    h.set_profile_join(Some(second.clone())).unwrap();
    for g in [&early, &late] {
        wait_code(g, Some(&second)).await;
    }
    h.set_profile_join(None).unwrap();
    for g in [&early, &late] {
        wait_code(g, None).await;
    }
    assert!(early.set_profile_join(Some(first)).is_err(), "host only");
    assert!(h.set_profile_join(Some("mosh2 no".into())).is_err());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_guest_and_a_listener_are_sent_no_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_profile_join(Some(shared.clone())).unwrap();
    let mut new = RawGuest::join(&ticket, "new").await;
    let mut old = RawGuest::join_speaking(&ticket, "old", ALPN_32).await;
    let listener = Profile {
        listen_only: true,
        ..Profile::new("listener", Avatar::default())
    };
    let listener = Room::join(endpoint().await, &ticket, listener)
        .await
        .unwrap();
    h.set_profile_join(None).unwrap();
    h.set_profile_join(Some(shared.clone())).unwrap();
    let quiet = Duration::from_millis(500);
    let read = codes_read(&mut new, quiet).await;
    assert_eq!(read.last(), Some(&Some(shared)));
    assert!(codes_read(&mut old, quiet).await.is_empty());
    assert!(old.conn.close_reason().is_none());
    assert!(listener.profile_join().borrow().is_none());
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_member_is_never_sent_the_code_that_replaces_its_own() {
    let (h, ticket) = host().await;
    let stays = guest(&ticket, "stays").await;
    let gate = h.gate_watch();
    for round in 0..20u8 {
        let mut kicked = RawGuest::join(&ticket, "kicked").await;
        let fresh = code(h.peer(), 100 + round);
        h.kick(kicked.me).unwrap();
        // Queued right behind the kick, while the kicked member's connection lingers.
        h.set_profile_join(Some(fresh.clone())).unwrap();
        let read = codes_read(&mut kicked, WAIT).await;
        assert!(!read.contains(&Some(fresh.clone())), "round {round}");
        wait_code(&stays, Some(&fresh)).await;
    }
    assert_eq!(gate.borrow().kicks, 20);
    // A member that leaves by itself counts as no kick.
    let leaver = guest(&ticket, "leaver").await;
    leaver.leave().await;
    wait_state(&h, |s| s.members.len() == 2).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(gate.borrow().kicks, 20);
    h.leave().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kicked_or_handed_over_member_forgets_the_code() {
    let (h, ticket) = host().await;
    let shared = code(h.peer(), 1);
    h.set_profile_join(Some(shared.clone())).unwrap();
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
    // The new host shares its own, and the member that stepped down now holds that one.
    let own = code(heir.peer(), 3);
    wait_state(&h, |s| s.host == heir.me()).await;
    heir.set_profile_join(Some(own.clone())).unwrap();
    wait_code(&h, Some(&own)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_forgets_the_code_once_its_link_is_lost() {
    let (h, ticket) = Peer::host("host").await;
    let g = guest(&ticket, "ann").await;
    let shared = code(h.peer(), 1);
    h.set_profile_join(Some(shared.clone())).unwrap();
    wait_code(&g, Some(&shared)).await;
    h.freeze();
    let mut rx = g.profile_join();
    tokio::time::timeout(Duration::from_secs(16), rx.wait_for(Option::is_none))
        .await
        .expect("still held after the host vanished")
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_that_names_another_computer_is_dropped_and_the_link_stays() {
    let (h, ticket) = host().await;
    let g = guest(&ticket, "ann").await;
    let honest = code(h.peer(), 1);
    h.set_profile_join(Some(honest.clone())).unwrap();
    wait_code(&g, Some(&honest)).await;
    h.set_profile_join(Some(code(stranger(), 2))).unwrap();
    wait_code(&g, None).await;
    h.set_profile_join(Some(honest.clone())).unwrap();
    wait_code(&g, Some(&honest)).await;
    assert_eq!(h.state().borrow().members.len(), 2);
    h.leave().await;
}

/// A host whose state says another key hosts the room.
async fn lying_host(ep: Endpoint, named: PeerId) -> (Connection, SendStream) {
    let conn = ep.accept().await.unwrap().accept().unwrap().await.unwrap();
    assert_eq!(conn.alpn(), ALPN);
    let (mut send, recv) = conn.accept_bi().await.unwrap();
    let mut state = RoomState::default();
    join(&mut state, named, "host".into(), PeerAddr::default()).unwrap();
    let guest = PeerId(*conn.remote_id().as_bytes());
    let you = join(&mut state, guest, "ann".into(), PeerAddr::default()).unwrap();
    assert_eq!(you, MemberIdx(1));
    let welcome = encode_frame(&HostMsg::Welcome { you, state });
    send.write_all(&welcome).await.unwrap();
    // Kept open, so the guest's `Hello` finds a reader.
    tokio::spawn(async move {
        let _keep = (ep, recv);
        std::future::pending::<()>().await
    });
    (conn, send)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_connections_key_vouches_for_a_code_and_the_rooms_state_does_not() {
    let ep = endpoint().await;
    let host = PeerId(*ep.id().as_bytes());
    let victim = stranger();
    let ticket = RoomTicket {
        addr: ep.addr(),
        invite: InviteToken([1; 16]),
    };
    let lying = tokio::spawn(lying_host(ep, victim));
    let g = guest(&ticket, "ann").await;
    let (conn, mut send) = lying.await.unwrap();
    let mut say = async |code: String| {
        let msg = HostMsg::ProfileJoin(Some(ProfileJoinCode::new(code).unwrap()));
        send.write_all(&encode_frame(&msg)).await.unwrap();
    };
    let own = code(host, 1);
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    // The state and the code agree on the victim, and the connection does not.
    say(code(victim, 2)).await;
    wait_code(&g, None).await;
    // Letters that are no ticket at all count as none too.
    say(own.clone()).await;
    wait_code(&g, Some(&own)).await;
    say("mosh2aaaa".into()).await;
    wait_code(&g, None).await;
    assert!(conn.close_reason().is_none(), "the link stays");
}
