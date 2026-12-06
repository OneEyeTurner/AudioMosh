//! `Session` against real rooms on loopback. Nothing here opens an audio device.
mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::{MemberIdx, PeerId, SourceId};
use mosh_core::room::{Intent, RoomState, SourceInfo, SourceKind, apply, join};
use mosh_core::wire::{
    FrameDecoder, GuestMsg, HostMsg, MAX_SOURCES_PER_MEMBER, RoomSecret, encode_frame,
};
use mosh_engine::{Listen, Output, Room, RoomTicket, Session, SourceInput};

// shortcut: assumes loopback settles within 300 ms, raise it if these tests flake on a loaded CI runner.
const SETTLE: Duration = Duration::from_millis(300);

fn label(label: &str) -> SourceInfo {
    SourceInfo {
        label: label.into(),
        kind: SourceKind::System,
    }
}

const TONE: SourceInput = SourceInput::Tone { hz: 440.0 };

#[tokio::test]
async fn publish_returns_once_the_host_lists_the_source_and_then_sends() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    s.publish(SourceId(1), label("tone"), TONE).await.unwrap();
    assert!(
        s.room()
            .state()
            .borrow()
            .is_published(key(s.room().me(), 1))
    );
    tokio::time::timeout(WAIT, async {
        while s.stats().packets_sent == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the source never sent");
    s.close().await;
}

#[tokio::test]
async fn publish_refuses_a_bad_label_before_sending_it() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    for bad in ["", "tab\there"] {
        let r = tokio::time::timeout(SETTLE, s.publish(SourceId(1), label(bad), TONE)).await;
        assert!(
            r.is_ok_and(|r| r.is_err()),
            "{bad:?} was not refused at once"
        );
    }
    tokio::time::sleep(SETTLE).await;
    assert!(
        s.room().state().borrow().members[&s.room().me()]
            .sources
            .is_empty()
    );
    s.close().await;
}

#[tokio::test]
async fn publish_and_unpublish_leave_the_queue_source_to_the_queue() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    let queue = key(s.room().me(), SourceId::QUEUE.0);
    assert!(
        s.publish(SourceId::QUEUE, label("tone"), TONE)
            .await
            .is_err()
    );
    tokio::time::sleep(SETTLE).await;
    assert!(!s.room().state().borrow().is_published(queue));
    // Stands in for the queue task's own Publish.
    s.room()
        .intent(Intent::Publish(SourceId::QUEUE, label("song")));
    wait_state(s.room(), |st| st.is_published(queue)).await;
    assert!(s.unpublish(SourceId::QUEUE).await.is_err());
    tokio::time::sleep(SETTLE).await;
    assert!(s.room().state().borrow().is_published(queue));
    s.close().await;
}

#[tokio::test]
async fn publish_fails_when_the_host_never_lists_the_source() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).unwrap();
    for i in 0..MAX_SOURCES_PER_MEMBER as u8 {
        s.publish(SourceId(i), label("tone"), TONE).await.unwrap();
    }
    // The reducer refuses a member's source past the limit.
    let extra = SourceId(MAX_SOURCES_PER_MEMBER as u8);
    let e = s.publish(extra, label("tone"), TONE).await.unwrap_err();
    assert!(e.to_string().contains("did not list"), "{e}");
    s.close().await;
}

#[tokio::test]
async fn a_subscribe_the_full_command_queue_refused_is_sent_again() {
    // Until told to, the fake host reads nothing, so the guest's writes stall at the stream
    // window and its command queue fills.
    let fake = stingy_endpoint(256).await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        secret: RoomSecret([1; 16]),
    };
    let (read_tx, read_rx) = tokio::sync::oneshot::channel::<()>();
    let fake_host = tokio::spawn(async move {
        let conn = fake
            .accept()
            .await
            .unwrap()
            .accept()
            .unwrap()
            .await
            .unwrap();
        let (mut send, mut recv) = conn.accept_bi().await.unwrap();
        let mut state = RoomState::default();
        let host = join(&mut state, PeerId([0; 32]), "host".into()).unwrap();
        apply(
            &mut state,
            host,
            Intent::Publish(SourceId(1), label("tone")),
            0,
        )
        .unwrap();
        let stage = state.stage.expect("Open mode stages the only stream");
        let you = join(&mut state, PeerId(*conn.remote_id().as_bytes()), "g".into()).unwrap();
        let welcome = HostMsg::Welcome { you, state };
        send.write_all(&encode_frame(&welcome)).await.unwrap();
        read_rx.await.unwrap();
        let mut dec = FrameDecoder::<GuestMsg>::new();
        let mut buf = [0u8; 4096];
        loop {
            while let Some(msg) = dec.next_msg().unwrap() {
                if msg == GuestMsg::Subscribe(vec![stage]) {
                    return (fake, conn, send);
                }
            }
            let n = recv.read(&mut buf).await.unwrap().expect("guest closed");
            dec.push(&buf[..n]);
        }
    });
    let room = Room::join(endpoint().await, &ticket, "g".into())
        .await
        .unwrap();
    let g = Session::start(room, Output::None).unwrap();
    // A session starts on the stage. Listen to nothing first, so the first stage subscribe meets
    // the full queue.
    g.listen(Listen::Solo(key(MemberIdx(9), 9)));
    let flood = || (0..1_000).for_each(|_| g.room().intent(Intent::Skip));
    flood();
    tokio::time::sleep(SETTLE).await;
    // Refill what the guest task wrote before it stalled, so the subscribe finds the queue full.
    flood();
    g.listen(Listen::Stage);
    tokio::time::sleep(SETTLE).await;
    read_tx.send(()).unwrap();
    let _held = tokio::time::timeout(WAIT, fake_host)
        .await
        .expect("the stage subscription never reached the host")
        .unwrap();
    g.close().await;
}
