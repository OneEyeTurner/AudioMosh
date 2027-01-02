//! `Session` against real rooms on loopback. Nothing here opens an audio device.
mod common;

use std::io::Write;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use common::stalls::Stalls;
use common::wavcheck::write_tone;
use common::*;
use mosh_audio::codec::JOIN_PACKETS;
use mosh_audio::levels::Reading;
use mosh_audio::receive::{GAIN_RAMP_MS, StreamStats};
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId, SourceId, StreamKey};
use mosh_core::invite::InviteToken;
use mosh_core::latency::Buffer;
use mosh_core::room::{Intent, RoomState, SourceInfo, SourceKind, apply, join};
use mosh_core::wire::{FrameDecoder, GuestMsg, HostMsg, MAX_SOURCES_PER_MEMBER, encode_frame};
use mosh_engine::{Listen, Output, Room, RoomTicket, Session, SourceInput};

// shortcut: assumes loopback settles within 300 ms, raise it if these tests flake on a loaded CI runner.
const SETTLE: Duration = Duration::from_millis(300);

fn label(label: &str) -> SourceInfo {
    SourceInfo {
        label: label.into(),
        kind: SourceKind::System,
        remote: Default::default(),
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
async fn publish_and_unpublish_leave_the_queue_source_to_the_queue() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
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
        invite: InviteToken([1; 16]),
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
        let host = join(
            &mut state,
            PeerId([0; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        apply(
            &mut state,
            host,
            Intent::Publish(SourceId(1), label("tone")),
            0,
        )
        .unwrap();
        let stage = state
            .first_seat()
            .expect("Open mode stages the only stream");
        let you = join(
            &mut state,
            PeerId(*conn.remote_id().as_bytes()),
            "g".into(),
            PeerAddr::default(),
        )
        .unwrap();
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
    let g = Session::start(room, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();
    // A session starts on the stage. Listen to nothing first, so the first stage subscribe meets
    // the full queue.
    g.listen(Listen::Solo(key(MemberIdx(9), 9)));
    let flood = || (0..1_000).for_each(|_| g.room().intent(Intent::Skip(0)));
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

/// [`tone_pair`] with the 440 Hz tone off stage, where a stream plays at its own gain or the
/// default. A first share at 880 Hz holds the stage: 880 Hz is 40 cycles of the 20-cycle block of
/// [`wavcheck::Wav::amplitude_at`], so it reads as nothing at 440 Hz.
async fn off_stage_pair(output: Output) -> (Session, Session, StreamKey) {
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let seated = SourceInput::Tone { hz: 880.0 };
    host.publish(SourceId(1), label("seated"), seated)
        .await
        .unwrap();
    let stream = key(host.room().me(), 2);
    host.publish(SourceId(2), label("tone"), TONE)
        .await
        .unwrap();
    assert!(!host.room().state().borrow().on_stage(stream));
    let guest = Session::start(guest(&ticket, "g").await, output)
        .await
        .unwrap();
    (host, guest, stream)
}

fn wav_path(name: &str) -> wavcheck::TempWav {
    wavcheck::TempWav::new(name)
}

fn secs_to_samples(d: Duration) -> usize {
    (d.as_secs_f64() * wavcheck::RATE) as usize * 2
}

fn tone_amplitude(path: &std::path::Path, from: Duration) -> f64 {
    let mut wav = wavcheck::read(path);
    wav.samples.drain(..secs_to_samples(from));
    wav.amplitude_at(440.0)
}

#[test]
fn amplitude_at_reads_a_tone_the_drift_correction_shifted() {
    let tone = |hz: f64| wavcheck::Wav {
        samples: (0..secs_to_samples(SETTLE * 2) / 2)
            .flat_map(|i| {
                [(std::f64::consts::TAU * hz * i as f64 / wavcheck::RATE).sin() as f32 * 0.5; 2]
            })
            .collect(),
    };
    // The receiver's drift correction plays a stream up to 0.5% fast or slow.
    for ratio in [0.995, 1.005] {
        let amp = tone(440.0 * ratio).amplitude_at(440.0);
        assert!(amp > 0.45, "a tone at {ratio} x 440 Hz reads {amp}");
    }
    // 660 Hz sits on a null of the 20-cycle block, so 480 Hz checks the skirt between nulls.
    for hz in [480.0, 660.0] {
        let other = tone(hz).amplitude_at(440.0);
        assert!(other < 0.06, "{hz} Hz reads {other} at 440 Hz");
    }
}

/// Waits until `levels()` passes `ok`, or fails with `what` and the last levels.
async fn levels_reach(levels: impl Fn() -> Reading, ok: impl Fn(&[f32; 7]) -> bool, what: &str) {
    let r = tokio::time::timeout(WAIT, async {
        while !ok(&levels().bands) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(r.is_ok(), "{what}: {:?}", levels().bands);
}

#[tokio::test]
async fn the_stage_levels_follow_the_stage_each_member_hears() {
    use mosh_audio::levels::BANDS;
    let bass = |l: &[f32; 7]| l[0] > 0.9 && l[BANDS - 1] < 0.05;
    let quiet = |l: &[f32; 7]| *l == [0.0; BANDS];
    let path = wav_path("levels");
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    // The first source in an open room takes the stage.
    host.publish(SourceId(1), label("bass"), SourceInput::Tone { hz: 60.0 })
        .await
        .unwrap();
    let guest = Session::start(guest(&ticket, "g").await, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();
    // Nothing is measured until someone shows the bars.
    tokio::time::sleep(SETTLE * 2).await;
    assert_eq!(
        guest.stage_levels().bands,
        [0.0; BANDS],
        "the guest measured unasked"
    );
    assert_eq!(
        host.stage_levels().bands,
        [0.0; BANDS],
        "the host measured unasked"
    );
    guest.measure_stage(true);
    host.measure_stage(true);
    // The guest measures the stream it decodes; the host, whose own share is not played back to
    // it, measures the tone it sends.
    levels_reach(|| guest.stage_levels(), bass, "the guest hears 60 Hz").await;
    levels_reach(|| host.stage_levels(), bass, "the host sends 60 Hz").await;
    // Hiding the bars stops the measuring, and the levels drop.
    guest.measure_stage(false);
    host.measure_stage(false);
    levels_reach(|| guest.stage_levels(), quiet, "guest no longer asked").await;
    levels_reach(|| host.stage_levels(), quiet, "host no longer asked").await;
    guest.measure_stage(true);
    host.measure_stage(true);
    levels_reach(|| host.stage_levels(), bass, "the host asked again").await;
    // A guest that listens to something else does not hear the stage, so its bars fall.
    guest.listen(Listen::Solo(key(MemberIdx(9), 9)));
    levels_reach(|| guest.stage_levels(), quiet, "solo elsewhere").await;
    guest.listen(Listen::Stage);
    levels_reach(|| guest.stage_levels(), bass, "back on the stage").await;
    // The share stops: the stage empties and everyone's bars fall.
    host.unpublish(SourceId(1)).await.unwrap();
    levels_reach(
        || guest.stage_levels(),
        quiet,
        "guest after the share stopped",
    )
    .await;
    levels_reach(
        || host.stage_levels(),
        quiet,
        "host after the share stopped",
    )
    .await;
    guest.close().await;
    host.close().await;
}

async fn seats_reach(session: &Session, ok: impl Fn(&[(StreamKey, [f32; 7])]) -> bool, what: &str) {
    let r = tokio::time::timeout(WAIT, async {
        while !ok(&session.seat_levels()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(r.is_ok(), "{what}: {:?}", session.seat_levels());
}

#[tokio::test]
async fn in_multi_each_seat_shows_its_own_levels_and_my_own_share_reads_from_its_tap() {
    use mosh_audio::levels::BANDS;
    use mosh_core::room::{Mode, ModeKind};
    let bass = |l: &[f32; 7]| l[0] > 0.9 && l[BANDS - 1] < 0.05;
    let treble = |l: &[f32; 7]| l[BANDS - 1] > 0.9 && l[0] < 0.05;
    let (host_room, ticket) = host().await;
    host_room.intent(Intent::SetMode(ModeKind::Multi));
    wait_state(&host_room, |s| s.mode == Mode::Multi).await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let (ann_wav, listener_wav) = (wav_path("seats-ann"), wav_path("seats-listener"));
    let ann = Session::start(
        guest(&ticket, "ann").await,
        Output::Wav(ann_wav.to_path_buf()),
    )
    .await
    .unwrap();
    let ka = key(ann.room().me(), 1);
    ann.publish(SourceId(1), label("bass"), SourceInput::Tone { hz: 60.0 })
        .await
        .unwrap();
    wait_state(host.room(), |s| s.on_stage(ka)).await;
    let bo = Session::start(guest(&ticket, "bo").await, Output::None)
        .await
        .unwrap();
    let kb = key(bo.room().me(), 1);
    bo.publish(
        SourceId(1),
        label("treble"),
        SourceInput::Tone { hz: 5_000.0 },
    )
    .await
    .unwrap();
    wait_state(host.room(), |s| s.on_stage(kb)).await;
    let listener = Session::start(
        guest(&ticket, "lis").await,
        Output::Wav(listener_wav.to_path_buf()),
    )
    .await
    .unwrap();
    tokio::time::sleep(SETTLE * 2).await;
    assert!(
        listener
            .seat_levels()
            .iter()
            .all(|(_, l)| *l == [0.0; BANDS]),
        "the listener measured unasked: {:?}",
        listener.seat_levels()
    );
    for s in [&ann, &bo, &listener] {
        s.measure_stage(true);
    }
    seats_reach(
        &listener,
        |s| {
            matches!(s, [(a, first), (b, second)] if *a == ka && *b == kb && bass(first) && treble(second))
        },
        "the listener hears 60 Hz on seat 0 and 5 kHz on seat 1",
    )
    .await;
    seats_reach(
        &ann,
        |s| matches!(s, [(_, first), (_, second)] if bass(first) && treble(second)),
        "ann reads her own seat from her tap and Bo's from her mixer",
    )
    .await;
    seats_reach(
        &bo,
        |s| matches!(s, [_, (k, second)] if *k == kb && treble(second)),
        "bo reads his own seat from his tap",
    )
    .await;
    ann.unpublish(SourceId(1)).await.unwrap();
    seats_reach(
        &listener,
        |s| matches!(s, [(k, first)] if *k == kb && treble(first)),
        "bo's levels moved up to seat 0",
    )
    .await;
    listener.measure_stage(false);
    seats_reach(
        &listener,
        |s| s.iter().all(|(_, l)| *l == [0.0; BANDS]),
        "the listener no longer asked",
    )
    .await;
    for s in [ann, bo, listener] {
        s.close().await;
    }
    host.close().await;
}

#[tokio::test]
async fn in_multi_an_alien_listening_alone_measures_only_the_first_seat() {
    use mosh_audio::levels::BANDS;
    use mosh_core::room::{Mode, ModeKind};
    let bass = |l: &[f32; 7]| l[0] > 0.9 && l[BANDS - 1] < 0.05;
    let treble = |l: &[f32; 7]| l[BANDS - 1] > 0.9 && l[0] < 0.05;
    let silent = |l: &[f32; 7]| *l == [0.0; BANDS];
    let (host_room, ticket) = host().await;
    host_room.intent(Intent::SetMode(ModeKind::Multi));
    wait_state(&host_room, |s| s.mode == Mode::Multi).await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let ann = Session::start(guest(&ticket, "ann").await, Output::None)
        .await
        .unwrap();
    let ka = key(ann.room().me(), 1);
    ann.publish(SourceId(1), label("bass"), SourceInput::Tone { hz: 60.0 })
        .await
        .unwrap();
    wait_state(host.room(), |s| s.on_stage(ka)).await;
    let bo = Session::start(guest(&ticket, "bo").await, Output::None)
        .await
        .unwrap();
    let kb = key(bo.room().me(), 1);
    bo.publish(
        SourceId(1),
        label("treble"),
        SourceInput::Tone { hz: 5_000.0 },
    )
    .await
    .unwrap();
    wait_state(host.room(), |s| s.on_stage(kb)).await;
    let listener_wav = wav_path("alien-seats-listener");
    let listener = Session::start(
        guest(&ticket, "lis").await,
        Output::Wav(listener_wav.to_path_buf()),
    )
    .await
    .unwrap();
    for s in [&ann, &bo, &listener] {
        s.hear_stage(true);
    }
    seats_reach(
        &listener,
        |s| matches!(s, [(a, first), (b, _)] if *a == ka && *b == kb && bass(first)),
        "the listener's alien hears seat 0",
    )
    .await;
    seats_reach(
        &ann,
        |s| matches!(s, [(_, first), _] if bass(first)),
        "ann's tap measures her first seat for her alien",
    )
    .await;
    tokio::time::sleep(SETTLE * 2).await;
    for (who, s) in [("the listener's mixer", &listener), ("bo's tap", &bo)] {
        let seats = s.seat_levels();
        assert!(
            matches!(seats.as_slice(), [_, (_, second)] if silent(second)),
            "{who} measured seat 1 for an alien alone: {seats:?}"
        );
    }
    for s in [&bo, &listener] {
        s.measure_stage(true);
    }
    seats_reach(
        &listener,
        |s| matches!(s, [_, (_, second)] if treble(second)),
        "the bars measure seat 1 in the listener's mixer",
    )
    .await;
    seats_reach(
        &bo,
        |s| matches!(s, [_, (k, second)] if *k == kb && treble(second)),
        "the bars measure bo's seat 1 from his tap",
    )
    .await;
    for s in [ann, bo, listener] {
        s.close().await;
    }
    host.close().await;
}

#[tokio::test]
async fn output_none_subscribes_to_nothing() {
    let (host, guest, _) = tone_pair(Output::None).await;
    tokio::time::sleep(SETTLE * 3).await;
    assert_eq!(guest.stats().packets_received, 0);
    assert!(guest.stats().streams.is_empty());
    guest.close().await;
    host.close().await;
}

#[tokio::test]
async fn gain_scales_a_stream_and_survives_resubscribing() {
    let path = wav_path("gain");
    let (host, guest, stream) = off_stage_pair(Output::Wav(path.to_path_buf())).await;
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
    // 2 to 4 SETTLEs is muted, and gain 1 returns at 5 SETTLEs.
    let muted = {
        let mut w = wavcheck::read(&path);
        w.samples.drain(..secs_to_samples(SETTLE * 2));
        w.samples.truncate(secs_to_samples(SETTLE * 2));
        w.amplitude_at(440.0)
    };
    let loud = tone_amplitude(&path, SETTLE * 7);
    assert!(muted < 0.01, "gain 0 still played: {muted}");
    assert!(loud > 0.2, "gain 1 is silent: {loud}");
}

/// Each step reads from `SETTLE * 3` after its change was asked until the next change was asked,
/// so a slow step, or a freeze over the end of one, moves that step's window and no other (macOS
/// CI, 2026-12-09). A failed check counts the stalls from `LEAD` before each window it read to
/// that window's end. When every failed check saw one, the test runs again, up to three times, and
/// passes only on a run that passes every check; a failed check that saw none fails it at once.
/// Audio recorded across a freeze holds a gap, and a freeze over the end leaves the WAV short: the
/// session closes as soon as the process runs again, before the WAV's writer renders the blocks it
/// missed (Windows CI, 2026-12-09).
#[tokio::test]
async fn a_seated_stream_plays_at_its_seat_level_times_the_stage_gain() {
    // The guest's jitter buffer plays on for 200 ms into a freeze.
    const LEAD: Duration = Duration::from_millis(300);
    let mut runs = Vec::new();
    for _ in 0..3 {
        let stalls = Stalls::watch();
        let Err(faults) = seat_level_and_stage_gain().await else {
            return;
        };
        let mut run = Vec::new();
        for f in faults {
            let held: Duration = f
                .read
                .iter()
                .map(|&(from, to)| stalls.within(from - LEAD, to))
                .sum();
            if held.is_zero() {
                panic!("step {}: {}", f.step, f.why);
            }
            run.push(format!("step {}: {} ({held:?} frozen)", f.step, f.why));
        }
        runs.push(run);
    }
    panic!("each run failed a check while this process was frozen: {runs:#?}");
}

/// A check that failed: the step it judges, and the spans of the run whose audio it read.
struct Fault {
    step: usize,
    why: String,
    read: Vec<(Instant, Instant)>,
}

/// Holds the step that began at `from` for `SETTLE * 5`, then notes when it was heard: from
/// `SETTLE * 3` after its change was asked until now, when the next change is asked.
async fn hold(heard: &mut Vec<(Instant, Instant)>, from: Instant) {
    tokio::time::sleep(SETTLE * 5).await;
    heard.push((from + SETTLE * 3, Instant::now()));
}

/// One run of the test above. Returns the checks that failed.
async fn seat_level_and_stage_gain() -> Result<(), Vec<Fault>> {
    let path = wav_path("stage-gain");
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let stream = key(host.room().me(), 1);
    host.publish(SourceId(1), label("tone"), TONE)
        .await
        .unwrap();
    let room = guest(&ticket, "g").await;
    // The WAV's clock starts with the session: each block lands at the time it played, from here.
    let opened = Instant::now();
    let guest = Session::start(room, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();
    let mut heard = Vec::new();
    // A seated stream plays at the stage gain in every mode, and its own gain waits off stage.
    guest.set_gain(stream, 0.0);
    guest.set_stage_gain(0.5);
    hold(&mut heard, Instant::now()).await;
    host.room()
        .intent(Intent::SetMode(mosh_core::room::ModeKind::Multi));
    wait_state(guest.room(), |s| s.mode == mosh_core::room::Mode::Multi).await;
    guest.set_stage_gain(1.0);
    hold(&mut heard, Instant::now()).await;
    host.room().intent(Intent::SetSeatLevel {
        key: stream,
        level: 50,
    });
    hold(&mut heard, Instant::now()).await;
    guest.set_stage_gain(0.0);
    hold(&mut heard, Instant::now()).await;
    guest.set_stage_gain(2.0);
    hold(&mut heard, Instant::now()).await;
    // Out of Multi the seat is at full level again.
    host.room()
        .intent(Intent::SetMode(mosh_core::room::ModeKind::Open));
    guest.set_stage_gain(0.5);
    hold(&mut heard, Instant::now()).await;
    guest.close().await;
    host.close().await;
    let closed = Instant::now();
    let w = wavcheck::read(&path);
    let at = |t: Instant| ((t - opened).as_secs_f64() * wavcheck::RATE) as usize * 2;
    let mut levels = Vec::new();
    for (step, &(from, to)) in (1..).zip(&heard) {
        let Some(samples) = w.samples.get(at(from)..at(to)) else {
            let ends = w.samples.len() as f64 / 2.0 / wavcheck::RATE;
            return Err(vec![Fault {
                step,
                why: format!("the recording ends at {ends:.2} s"),
                read: vec![(from, closed)],
            }]);
        };
        levels.push(
            wavcheck::Wav {
                samples: samples.to_vec(),
            }
            .amplitude_at(440.0),
        );
    }
    let [open, full, half, silent, doubled, back] = levels[..] else {
        unreachable!("six steps")
    };
    let ratio = |a: f64| a / full;
    // Each check, the step it judges, and any other step whose audio it reads.
    let faults: Vec<Fault> = [
        (
            (0.4..0.6).contains(&ratio(open)),
            1,
            Some(2),
            format!("stage gain 0.5 outside Multi: {}", ratio(open)),
        ),
        (
            full > 0.2,
            2,
            None,
            format!("a seat at 100% in Multi is silent: {full}"),
        ),
        (
            (0.4..0.6).contains(&ratio(half)),
            3,
            Some(2),
            format!("seat level 50: {}", ratio(half)),
        ),
        (
            silent < 0.01,
            4,
            None,
            format!("stage gain 0 played: {silent}"),
        ),
        (
            (0.85..1.15).contains(&ratio(doubled)),
            5,
            Some(2),
            format!("seat 50% times stage 2: {}", ratio(doubled)),
        ),
        (
            (0.4..0.6).contains(&ratio(back)),
            6,
            Some(2),
            format!("a full seat times stage 0.5 back in Open: {}", ratio(back)),
        ),
    ]
    .into_iter()
    .filter(|&(ok, ..)| !ok)
    .map(|(_, step, also, why)| Fault {
        step,
        why,
        read: [Some(step), also]
            .into_iter()
            .flatten()
            .map(|s| heard[s - 1])
            .collect(),
    })
    .collect();
    if faults.is_empty() {
        Ok(())
    } else {
        Err(faults)
    }
}

#[tokio::test]
async fn the_stage_gain_is_local_and_stays_in_range() {
    let (room, _ticket) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    assert_eq!(s.stage_gain(), 1.0);
    for (set, want) in [
        (0.5, 0.5),
        (7.0, 2.0),
        (-1.0, 0.0),
        (f32::NAN, 0.0),
        (2.0, 2.0),
    ] {
        s.set_stage_gain(set);
        assert_eq!(s.stage_gain(), want, "set {set}");
    }
    s.close().await;
}

#[tokio::test]
async fn the_default_gain_sets_streams_without_their_own() {
    let path = wav_path("default-gain");
    let (host, guest, stream) = off_stage_pair(Output::Wav(path.to_path_buf())).await;
    guest.set_default_gain(0.0);
    // A new subscription takes the default.
    guest.listen(Listen::Solo(key(MemberIdx(9), 9)));
    tokio::time::sleep(SETTLE).await;
    guest.listen(Listen::Mix);
    tokio::time::sleep(SETTLE * 4).await;
    // A new default reaches a stream that is already heard.
    guest.set_default_gain(1.0);
    tokio::time::sleep(SETTLE * 4).await;
    // A stream's own gain wins over the default.
    guest.set_gain(stream, 1.0);
    guest.set_default_gain(0.0);
    tokio::time::sleep(SETTLE * 4).await;
    guest.close().await;
    host.close().await;
    let window = |from: u32| {
        let mut w = wavcheck::read(&path);
        w.samples.drain(..secs_to_samples(SETTLE * from));
        w.samples.truncate(secs_to_samples(SETTLE * 2));
        w.amplitude_at(440.0)
    };
    let (muted, raised, own) = (window(2), window(6), window(10));
    assert!(muted < 0.01, "default 0 still played: {muted}");
    assert!(raised > 0.2, "default 1 did not reach the stream: {raised}");
    assert!(
        own > 0.2,
        "the default replaced the stream's own gain: {own}"
    );
}

/// What takes the stage from the host's live share.
#[derive(Clone, Copy)]
enum Next {
    Share,
    QueuedTrack,
}

#[tokio::test]
async fn my_stage_level_holds_when_a_share_takes_the_stage() {
    stage_level_across_a_new_owner(Next::Share).await;
}

#[tokio::test]
async fn my_stage_level_holds_when_a_queued_track_takes_the_stage() {
    stage_level_across_a_new_owner(Next::QueuedTrack).await;
}

/// 45 ms, at least 20 cycles of either tone. Each tone reads as next to nothing at the other's
/// frequency.
struct Window {
    old: f32,
    new: f32,
    /// Part of it is digital silence: a stream had yet to start, had stopped, or ran dry.
    dry: bool,
}

/// Waits until what `listener` counts of `stream` is `enough`, however late its packets come.
/// Returns the packets it skipped, to catch up with a late sender or because they never came.
async fn heard(
    listener: &Session,
    stream: StreamKey,
    enough: impl Fn(&StreamStats) -> bool,
) -> u64 {
    let stats = || {
        let streams = listener.stats().streams;
        streams
            .iter()
            .find(|(k, _)| *k == stream)
            .map_or_else(StreamStats::default, |(_, s)| *s)
    };
    tokio::time::timeout(WAIT * 2, async {
        while !enough(&stats()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{stream:?} is not heard enough: {:?}", stats()));
    let s = stats();
    s.jitter.late + s.jitter.lost
}

/// A listener at stage level 0.3 hears the host's share at 0.3 of its source, then another
/// member's stream takes the stage in Open mode. The new stream plays at 0.3 from its first frame,
/// and the old one never rises above 0.3 and is gone once it has faded out.
///
/// The two streams are told apart by their pitch, not by a silence between them. The new one is
/// silent while its buffer fills, but that fills at once from the packets a late sender held back:
/// with a 200 ms buffer, a sender 100 ms late leaves under 100 ms of silence (macOS CI,
/// 2026-12-28).
///
/// The new owner's start is judged in every run, whatever packets the listener skips before or
/// across it: its decoder hears them, and the first ones of a stream, without playing them. With
/// the network or the whole process frozen for 160 to 1500 ms around the switch, or 1 to 40
/// packets lost, a right start reads at most 0.31. One whose gain falls from 1 over 20 ms reads
/// 0.48 or more with nothing else frozen.
async fn stage_level_across_a_new_owner(next: Next) {
    // Far above the new one, so that its 20 ms fade, or a hard stop, leaks little into a reading of
    // the new one: see `OFF`.
    const OLD_HZ: f64 = 3_000.0;
    const NEW_HZ: f64 = 440.0;
    const WINDOW: usize = (20.0 * wavcheck::RATE / NEW_HZ).round() as usize * 2;
    // Both sources peak at 0.5: the engine's tone and `write_tone`.
    const SOURCE_PEAK: f32 = 0.5;
    const TRACK_SECS: f64 = 5.0;
    const LEVEL: f32 = 0.3;
    // How far a stream may read from `LEVEL`. The most a right one reads over `LEVEL` is 0.014, for
    // a queued track: 0.003 from the codec, which reads 1.01 of a tone, and the old stream's leak.
    // That is at most 0.011 whether it fades over 20 ms under the new one or stops dead, as it does
    // if it runs dry. From an old stream at 880 Hz it would be 0.024 and 0.047.
    const OFF: f32 = 0.02;
    // How much of each stream to hear: 1 s.
    const BLOCKS: u64 = 100;
    // How long the network holds a queued track's packets back. On time, the listener plays up to
    // 80 ms of the silence that goes ahead of a track, and a gain that falls over `GAIN_RAMP_MS` is
    // down before the track sounds. Held back this long, 20 packets come at once, and the listener
    // skips to the last 10, past the silence: the track itself is the start. A freeze of the whole
    // process at that moment holds the sender back too, and then the silence may play after all.
    const LATE: Duration = Duration::from_millis(400);
    // One 10 ms block of the WAV.
    const BLOCK_FRAMES: usize = wavcheck::RATE as usize / 100;
    // Silence at least this long is no zero crossing, which rounds to a sample or two of zero.
    const DRY_MS: f64 = 1.0;
    let path = wav_path(match next {
        Next::Share => "stage-level-share",
        Next::QueuedTrack => "stage-level-queue",
    });
    let track = wav_path("stage-level-track");
    let (host_room, ticket) = host().await;
    let host = Session::start(host_room, Output::None).await.unwrap();
    let first = key(host.room().me(), 1);
    let tone = |hz: f64| SourceInput::Tone { hz: hz as f32 };
    host.publish(SourceId(1), label("tone"), tone(OLD_HZ))
        .await
        .unwrap();
    let b = Session::start(guest(&ticket, "b").await, Output::None)
        .await
        .unwrap();
    // What the new stream peaks at for a listener at level 1. Its owner's device levels a queued
    // track before it plays, so that peak is the tone's times the gain the levelling gives it.
    let (theirs, new_peak) = match next {
        Next::Share => {
            b.publish(SourceId(1), label("tone"), tone(NEW_HZ))
                .await
                .unwrap();
            (key(b.room().me(), 1), SOURCE_PEAK)
        }
        Next::QueuedTrack => {
            write_tone(&track, NEW_HZ, TRACK_SECS);
            b.enqueue(track.to_path_buf()).await.unwrap();
            let tone: Vec<f32> = (0..(wavcheck::RATE * TRACK_SECS) as usize)
                .flat_map(|i| {
                    let s = (std::f64::consts::TAU * NEW_HZ * i as f64 / wavcheck::RATE).sin();
                    [s as f32 * SOURCE_PEAK; 2]
                })
                .collect();
            let mut meter = mosh_audio::loudness::Meter::new();
            meter.push(&tone);
            let levelled = SOURCE_PEAK * meter.finish(true).gain();
            (key(b.room().me(), SourceId::QUEUE.0), levelled)
        }
    };
    let room = guest(&ticket, "listener").await;
    let opened = Instant::now();
    let listener = Session::start(room, Output::Wav(path.to_path_buf()))
        .await
        .unwrap();
    listener.set_stage_gain(LEVEL);
    // The old stream holds 350 ms when it loses the stage, and the new one starts once it holds
    // 200 ms. An old stream that plays its buffer out is then still heard under the new one.
    listener.set_buffer(Buffer::Smooth);
    heard(&listener, first, |s| s.blocks >= BLOCKS).await;
    listener.set_buffer(Buffer::Balanced);
    let longest_rtt_ms = || {
        let delays = b.room().delays();
        let longest = delays.borrow().iter().map(|(_, d)| d.rtt_ms).max();
        longest.unwrap_or(0)
    };
    let mut rtt_ms = longest_rtt_ms();
    let switched = opened.elapsed();
    b.room().intent(Intent::TakeStage(theirs));
    wait_state(listener.room(), |s| s.first_seat() == Some(theirs)).await;
    if matches!(next, Next::QueuedTrack) {
        // The first packets of the silence ahead of the track are here and none of it has played.
        // Every endpoint runs on this thread, so the network stops. The track's own thread sends on.
        heard(&listener, theirs, |s| s.jitter.received > 0).await;
        // The hold stretches what QUIC measures, so the round trip is read ahead of it.
        rtt_ms = rtt_ms.max(longest_rtt_ms());
        let streams = listener.stats().streams;
        let played = streams.iter().find(|(k, _)| *k == theirs);
        if played.is_some_and(|(_, s)| s.blocks > 0) {
            eprintln!(
                "the silence played before the hold: this run does not judge the track's start"
            );
        }
        let flavor = tokio::runtime::Handle::current().runtime_flavor();
        assert_eq!(flavor, tokio::runtime::RuntimeFlavor::CurrentThread);
        std::thread::sleep(LATE);
    }
    let skipped = heard(&listener, theirs, |s| s.blocks >= BLOCKS).await;
    for s in [listener, b, host] {
        s.close().await;
    }

    let mut w = wavcheck::read(&path);
    let after_samples = w.samples.split_off(secs_to_samples(switched));
    let windows = |samples: &[f32]| -> Vec<Window> {
        samples
            .as_chunks::<WINDOW>()
            .0
            .iter()
            .map(|c| {
                let w = wavcheck::Wav {
                    samples: c.to_vec(),
                };
                Window {
                    old: w.amplitude_at(OLD_HZ) as f32,
                    new: w.amplitude_at(NEW_HZ) as f32,
                    dry: w.longest_zero_run_ms(0) >= DRY_MS,
                }
            })
            .collect()
    };
    let (before, after) = (windows(&w.samples), windows(&after_samples));
    // The level a stream plays at while it plays: a stream that ran dry has no level there. That is
    // the median. It stays within 0.005 of `LEVEL` when 1 to 40 packets in a row are lost, because
    // the listener skips a gap instead of playing what the decoder makes up for it. Most of that is
    // drift correction, which plays a tone off pitch: see `amplitude_at`.
    let level = |windows: &[Window], of: fn(&Window) -> f32, peak: f32| {
        let mut on: Vec<f32> = windows.iter().filter(|w| !w.dry).map(of).collect();
        on.sort_by(f32::total_cmp);
        *on.get(on.len() / 2).expect("a stream that plays") / peak
    };
    let first_level = level(&before, |w| w.old, SOURCE_PEAK);
    let new_sounds = |w: &Window| w.new > LEVEL * new_peak / 2.0;
    let start = after
        .iter()
        .position(new_sounds)
        .expect("the new owner is never heard at half its level");
    let settled = level(&after[start..], |w| w.new, new_peak);
    // What a stream reads over each 10 cycles of the new one, 22.7 ms at most, one reading every 1 ms
    // from the switch on. A start above its level can fall to it over `GAIN_RAMP_MS`, and a longer
    // window dilutes that.
    const { assert!(GAIN_RAMP_MS <= 21) };
    const READING_MS: usize = 23;
    let reading = (10.0 * wavcheck::RATE / NEW_HZ).round() as usize;
    let left = wavcheck::Wav {
        samples: after_samples.clone(),
    }
    .left();
    let readings = |hz: f64, peak: f32| -> Vec<f32> {
        left.windows(reading)
            .step_by(wavcheck::RATE as usize / 1000)
            .map(|c| wavcheck::magnitude(c, hz) as f32 / peak)
            .collect()
    };
    let most = |readings: &[f32]| readings.iter().copied().reduce(f32::max);
    let (old, new) = (readings(OLD_HZ, SOURCE_PEAK), readings(NEW_HZ, new_peak));
    // The first reading that holds any of the new stream. Nothing the old one does reads a tenth.
    let onset = new
        .iter()
        .position(|r| *r > LEVEL / 10.0)
        .expect("the new owner is heard");
    let new_most = most(&new).expect("a reading");
    let old_most = most(&old).expect("the recording holds a reading after the switch");
    // It fades from the block that subscribes to the new one, before that one sounds. So it is gone
    // from every reading that starts a reading and a fade past `onset`.
    let old_late = most(&old[onset + READING_MS + GAIN_RAMP_MS as usize..]).expect("a reading");
    // How much of the new owner the recording holds. The listener counted `BLOCKS` of it. Each one
    // sounds, but for the silence ahead of a track (see `silence`) and the codec's 6.5 ms and the
    // resampler's 1.3 ms of delay at a start: under a block. The gaps count the starts.
    let from_onset = wavcheck::Wav {
        samples: after_samples[onset * BLOCK_FRAMES / 10 * 2..].to_vec(),
    };
    let gaps = from_onset.zero_runs(DRY_MS);
    let silent: usize = gaps.iter().map(|gap| gap.len()).sum();
    let sounds = from_onset.samples.len() / 2 - silent;
    let counted = BLOCKS as usize * BLOCK_FRAMES;
    // The most blocks of silence it can have counted ahead of a track. The queue sends
    // `JOIN_PACKETS` + 2 frames of it, one more for each 20 ms of the longest round trip, and a
    // listener never plays the first.
    let silence = match next {
        Next::Share => 0,
        Next::QueuedTrack => (JOIN_PACKETS + 1 + usize::from(rtt_ms) / 20) * 2,
    };
    let least = counted.saturating_sub((silence + gaps.len() + 1) * BLOCK_FRAMES);
    eprintln!(
        "first owner {first_level:.3}, then at most {old_most:.3}, and {old_late:.3} under the new \
         one; new owner settled {settled:.3} and at most {new_most:.3} (of the source), \
         {skipped} packets skipped, sounds for {sounds} frames of at least {least} with {} gaps",
        gaps.len()
    );
    assert!(
        new_most <= LEVEL + OFF,
        "the new owner reaches {new_most}, over {LEVEL}"
    );
    assert!(
        old_most <= LEVEL + OFF,
        "the old owner reaches {old_most} after the switch, over {LEVEL}"
    );
    assert!(
        old_late <= OFF,
        "the old owner plays on under the new one, at {old_late}"
    );
    assert!(
        sounds >= least,
        "the new owner sounds for {sounds} frames of the {counted} the listener counted, at least \
         {least} with {} gaps",
        gaps.len()
    );
    assert!(
        (settled - LEVEL).abs() < OFF,
        "the new owner settles at {settled}, not {LEVEL}"
    );
    assert!(
        (first_level - LEVEL).abs() < OFF,
        "the first owner plays at {first_level}, not {LEVEL}"
    );
}

#[tokio::test]
async fn the_output_switches_while_the_session_runs() {
    let (first, second) = (wav_path("sw1"), wav_path("sw2"));
    let (host, guest, _) = tone_pair(Output::None).await;
    tokio::time::sleep(SETTLE).await;
    assert_eq!(guest.stats().packets_received, 0);

    guest
        .set_output(Output::Wav(first.to_path_buf()))
        .await
        .unwrap();
    tokio::time::sleep(SETTLE * 4).await;
    assert!(
        guest.stats().packets_received > 0,
        "no audio after the switch"
    );

    // An output that cannot open fails the switch.
    let bad = std::path::PathBuf::from("/nonexistent-dir/x.wav");
    assert!(guest.set_output(Output::Wav(bad)).await.is_err());
    guest
        .set_output(Output::Wav(second.to_path_buf()))
        .await
        .unwrap();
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
        let amp = tone_amplitude(path, SETTLE * 2);
        assert!(amp > 0.2, "the {name} output holds no tone: {amp}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn volume_and_output_changes_do_not_deadlock() {
    let (host, guest, stream) = tone_pair(Output::None).await;
    let guest = Arc::new(guest);
    // A deadlock blocks tokio workers too, so only another thread can report it.
    let (done, watchdog) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if let Err(RecvTimeoutError::Timeout) = watchdog.recv_timeout(WAIT * 2) {
            // Straight to stderr: the test harness captures eprintln! and exit discards it.
            let _ = writeln!(
                std::io::stderr(),
                "set_gain, follow and set_output deadlocked"
            );
            std::process::exit(1);
        }
    });
    let gains = {
        let guest = guest.clone();
        std::thread::spawn(move || {
            for i in 0..20_000 {
                guest.set_gain(stream, (i % 3) as f32 / 2.0);
            }
        })
    };
    for i in 0..300 {
        guest.listen(if i % 2 == 0 {
            Listen::Mix
        } else {
            Listen::Stage
        });
        guest.set_output(Output::None).await.unwrap();
    }
    gains.join().unwrap();
    drop(done);
    Session::close_shared(guest).await;
    host.close().await;
}

#[tokio::test]
async fn leaving_while_a_publish_waits_still_says_goodbye() {
    // The host lists nothing, so the guest's `publish` waits out its 3 s.
    let fake = endpoint().await;
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let (publishing_tx, publishing_rx) = tokio::sync::oneshot::channel::<()>();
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
        join(
            &mut state,
            PeerId([0; 32]),
            "host".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let you = join(
            &mut state,
            PeerId(*conn.remote_id().as_bytes()),
            "g".into(),
            PeerAddr::default(),
        )
        .unwrap();
        send.write_all(&encode_frame(&HostMsg::Welcome { you, state }))
            .await
            .unwrap();
        let mut publishing = Some(publishing_tx);
        let mut dec = FrameDecoder::<GuestMsg>::new();
        let mut buf = [0u8; 4096];
        loop {
            while let Some(msg) = dec.next_msg().unwrap() {
                match msg {
                    GuestMsg::Intent(Intent::Publish(..)) => {
                        if let Some(tx) = publishing.take() {
                            let _ = tx.send(());
                        }
                    }
                    GuestMsg::Bye => return (fake, conn, send),
                    _ => {}
                }
            }
            let n = recv
                .read(&mut buf)
                .await
                .unwrap()
                .expect("the guest closed without saying goodbye");
            dec.push(&buf[..n]);
        }
    });
    let room = Room::join(endpoint().await, &ticket, "g".into())
        .await
        .unwrap();
    let session = Arc::new(Session::start(room, Output::None).await.unwrap());
    let publish = tokio::spawn({
        let session = session.clone();
        async move { session.publish(SourceId(1), label("tone"), TONE).await }
    });
    publishing_rx.await.unwrap();
    Session::close_shared(session).await;
    assert!(publish.await.unwrap().is_err());
    tokio::time::timeout(WAIT, fake_host)
        .await
        .expect("the host never heard a goodbye")
        .unwrap();
}
