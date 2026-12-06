//! `Session` against real rooms on loopback. Nothing here opens an audio device.
mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::{MemberIdx, PeerId, SourceId, StreamKey};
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
    let s = Session::start(room, Output::None).await.unwrap();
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
    let s = Session::start(room, Output::None).await.unwrap();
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
async fn publish_fails_when_the_host_never_lists_the_source() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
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
    // An output that plays, because `Output::None` subscribes to nothing.
    let path = wav_path("full-queue");
    let g = Session::start(room, Output::Wav(path.clone()))
        .await
        .unwrap();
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
    std::fs::remove_file(path).unwrap();
}

/// A host that publishes a 440 Hz tone, and a guest whose output starts as `output`.
async fn tone_pair(output: Output) -> (Session, Session, StreamKey) {
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let stream = key(host.room().me(), 1);
    host.publish(SourceId(1), label("tone"), TONE)
        .await
        .unwrap();
    let guest = Session::start(guest(&ticket, "g").await, output)
        .await
        .unwrap();
    (host, guest, stream)
}

fn wav_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("mosh-{name}-{}.wav", std::process::id()))
}

/// The WAV from `from` seconds on, measured at 440 Hz.
fn tone_amplitude(path: &std::path::Path, from: f64) -> f64 {
    let mut wav = wavcheck::read(path);
    wav.samples.drain(..(from * wavcheck::RATE) as usize * 2);
    wav.amplitude_at(440.0)
}

#[tokio::test]
async fn output_none_subscribes_to_nothing() {
    let (host, guest, _) = tone_pair(Output::None).await;
    tokio::time::sleep(SETTLE * 3).await;
    // The host router forwards only what a member subscribed to, and a session without an
    // output subscribes to nothing.
    assert_eq!(guest.stats().packets_received, 0);
    assert!(guest.stats().streams.is_empty());
    guest.close().await;
    host.close().await;
}

#[tokio::test]
async fn gain_scales_a_stream_and_survives_resubscribing() {
    let path = wav_path("gain");
    let (host, guest, stream) = tone_pair(Output::Wav(path.clone())).await;
    guest.set_gain(stream, 0.0);
    // Mix subscribes the stream again, and a new subscription starts at gain 1.
    guest.listen(Listen::Solo(key(MemberIdx(9), 9)));
    tokio::time::sleep(SETTLE).await;
    guest.listen(Listen::Mix);
    tokio::time::sleep(SETTLE * 4).await;
    guest.set_gain(stream, 1.0);
    tokio::time::sleep(SETTLE * 4).await;
    guest.close().await;
    host.close().await;
    // 0.4 to 1.2 s is muted, and gain 1 returns at about 1.5 s.
    let muted = {
        let mut w = wavcheck::read(&path);
        w.samples.drain(..(0.4 * wavcheck::RATE) as usize * 2);
        w.samples.truncate((0.8 * wavcheck::RATE) as usize * 2);
        w.amplitude_at(440.0)
    };
    let loud = tone_amplitude(&path, 2.0);
    std::fs::remove_file(&path).unwrap();
    assert!(muted < 0.01, "gain 0 still played: {muted}");
    assert!(loud > 0.2, "gain 1 is silent: {loud}");
}

#[tokio::test]
async fn the_output_switches_while_the_session_runs() {
    let (first, second) = (wav_path("sw1"), wav_path("sw2"));
    let (host, guest, _) = tone_pair(Output::None).await;
    tokio::time::sleep(SETTLE).await;
    assert_eq!(guest.stats().packets_received, 0);

    guest.set_output(Output::Wav(first.clone())).await.unwrap();
    tokio::time::sleep(SETTLE * 4).await;
    assert!(
        guest.stats().packets_received > 0,
        "no audio after the switch"
    );

    // A device that cannot open fails the switch and leaves the old output playing.
    let bad = std::path::PathBuf::from("/nonexistent-dir/x.wav");
    assert!(guest.set_output(Output::Wav(bad)).await.is_err());
    guest.set_output(Output::Wav(second.clone())).await.unwrap();
    tokio::time::sleep(SETTLE * 4).await;

    guest.set_output(Output::None).await.unwrap();
    tokio::time::sleep(SETTLE).await;
    let before = guest.stats().packets_received;
    tokio::time::sleep(SETTLE * 2).await;
    assert_eq!(
        guest.stats().packets_received,
        before,
        "None still receives"
    );
    guest.close().await;
    host.close().await;
    for (path, name) in [(&first, "first"), (&second, "second")] {
        let amp = tone_amplitude(path, 0.5);
        std::fs::remove_file(path).unwrap();
        assert!(amp > 0.2, "the {name} output holds no tone: {amp}");
    }
}
