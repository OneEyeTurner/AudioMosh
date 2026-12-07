//! Needs the internet. Run with `cargo test -p mosh-engine -- --ignored`.
mod common;

use std::time::Duration;

use common::*;
use iroh::SecretKey;
use mosh_core::ids::SourceId;
use mosh_core::invite::InvitePolicy;
use mosh_engine::{Relays, Room, bind};

#[tokio::test]
#[ignore = "needs the internet and the n0 relays"]
async fn audio_flows_between_guests_through_the_n0_relays() {
    let ep = |_| async { bind(SecretKey::generate(), Relays::Default).await.unwrap() };
    let host = Room::host(ep(0).await, "host".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    assert!(
        ticket.addr.relay_urls().next().is_some(),
        "host has no home relay"
    );
    let a = Room::join(ep(1).await, &ticket, "a".into()).await.unwrap();
    let b = Room::join(ep(2).await, &ticket, "b".into()).await.unwrap();
    a.intent(info());
    let k = key(a.me(), 1);
    a.subscribe(vec![k]);
    b.subscribe(vec![k]);
    wait_state(&host, |s| s.is_published(k)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // Datagrams can be lost, so keep sending until one lands.
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        for seq in 0.. {
            a.send_audio(SourceId(1), seq, b"live");
            if let Ok(Some(p)) =
                tokio::time::timeout(Duration::from_millis(200), b.recv_audio()).await
            {
                return p;
            }
        }
        unreachable!()
    })
    .await
    .expect("no audio arrived");
    assert_eq!(got.stream, k);
    assert_eq!(&got.payload[..], b"live");
    assert!(
        tokio::time::timeout(Duration::from_millis(300), a.recv_audio())
            .await
            .is_err()
    );
}

/// A join code, the ticket Discord carries, has no address: the guest finds the host by its id
/// through the n0 address lookup that the host publishes to.
#[tokio::test]
#[ignore = "needs the internet and the n0 address lookup"]
async fn a_join_code_finds_the_host_by_its_id_alone() {
    let ep = |_| async { bind(SecretKey::generate(), Relays::Default).await.unwrap() };
    let host = Room::host(ep(0).await, "host".into()).await.unwrap();
    let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
    let code = mosh_engine::parse_join_code(&ticket.join_code()).unwrap();
    assert!(code.addr.addrs.is_empty());
    // The host publishes its address a moment after it binds.
    let joined = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match Room::join(ep(1).await, &code, "a".into()).await {
                Ok(room) => return room,
                Err(_) => tokio::time::sleep(Duration::from_secs(2)).await,
            }
        }
    })
    .await
    .expect("never found the host by its id");
    assert_eq!(joined.state().borrow().members.len(), 2);
}
