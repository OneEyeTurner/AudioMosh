//! Speech bubbles on real loopback endpoints: what one alien says reaches every member with its
//! sender stamped by the host, the host's floor keeps the room quiet, an answer follows the bubble
//! it answers, and a malformed bubble ends the sender's session.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use mosh_core::chatter::{
    AUTO_GAP_MS, BUBBLE_MS, Chatter, Cue, Quip, REPLIES, REPLY_WINDOW_MS, Reaction, Reply, Said,
    Say, TYPED_EVERY_MS, Words,
};
use mosh_core::ids::SourceId;
use mosh_core::room::Intent;
use mosh_core::wire::{GuestMsg, HostMsg};
use mosh_engine::{Output, Room, Session};
use tokio::sync::{broadcast, mpsc};

/// The next bubble `rx` hears, within `WAIT`.
async fn next(rx: &mut broadcast::Receiver<Said>) -> Said {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("no bubble came")
        .expect("the bubbles ended")
}

/// Whether `rx` hears nothing for `ms`.
async fn quiet_for(rx: &mut broadcast::Receiver<Said>, ms: u64) -> bool {
    tokio::time::timeout(Duration::from_millis(ms), rx.recv())
        .await
        .is_err()
}

fn words(s: &str) -> Say {
    Say::Typed(Words::new(s).unwrap())
}

fn quip(cue: Cue, line: u8) -> Say {
    Say::Quip(Quip::new(cue, line).unwrap())
}

/// A control frame holding `GuestMsg::Say` whose `Say` is the raw postcard `say`, so a test can
/// send what no `Say` value encodes to.
fn say_frame(say: &[u8]) -> Vec<u8> {
    // `Say::React(Reaction::Alien)` is the message's tag, then [3, 0].
    let mut body = postcard::to_stdvec(&GuestMsg::Say(Say::React(Reaction::Alien))).unwrap();
    assert_eq!(body[body.len() - 2..], [3, 0]);
    body.truncate(body.len() - 2);
    body.extend_from_slice(say);
    let mut frame = (body.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(&body);
    frame
}

/// The raw postcard of `Say::Typed` holding the unchecked string `s`.
fn raw_typed(s: &str) -> Vec<u8> {
    let mut out = vec![0];
    out.extend_from_slice(&postcard::to_stdvec(s).unwrap());
    out
}

#[tokio::test]
async fn typed_words_reach_every_member_cleaned_and_from_their_sender() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let mut raw = RawGuest::join(&ticket, "trudy").await;
    wait_state(&a, |s| s.members.len() == 3).await;
    let (mut hb, mut ab) = (h.bubbles(), a.bubbles());
    // A bidi override, a newline and padding, straight onto the wire: the host cleans them.
    assert!(
        raw.try_send(&say_frame(&raw_typed("  hello\u{202E} there\n ")))
            .await
    );
    for rx in [&mut hb, &mut ab] {
        let said = next(rx).await;
        assert_eq!(said.from, raw.me, "the host stamps the sender");
        assert_eq!(said.say, words("hello there"));
    }
    // The sender's own copy comes back over the wire too.
    let echo = loop {
        if let HostMsg::Said(s) = raw.next_msg().await.expect("the host hung up") {
            break s;
        }
    };
    assert_eq!((echo.from, echo.say), (raw.me, words("hello there")));
    // A guest's room handle and the host's speak the same way.
    a.say(words("hi"));
    h.say(Say::React(Reaction::TractorBeam));
    let mut seen = vec![next(&mut ab).await, next(&mut ab).await];
    seen.sort_by_key(|s| s.from);
    let seen: Vec<_> = seen.into_iter().map(|s| (s.from, s.say)).collect();
    assert_eq!(
        seen,
        [
            (h.me(), Say::React(Reaction::TractorBeam)),
            (a.me(), words("hi")),
        ]
    );
}

#[tokio::test]
async fn the_host_keeps_a_chatty_room_quiet() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    let mut rx = b.bubbles();
    // Two typed bubbles at once: the second comes before its sender's wait is over. Both waits
    // last longer than this test watches.
    const _: () = assert!(TYPED_EVERY_MS > 1_000 && AUTO_GAP_MS > 1_000);
    a.say(words("one"));
    a.say(words("two"));
    a.say(quip(Cue::SongChange, 1));
    assert_eq!(next(&mut rx).await.say, words("one"));
    let q = next(&mut rx).await;
    assert_eq!((q.from, q.say), (a.me(), quip(Cue::SongChange, 1)));
    // Another alien's quip inside the room's gap.
    b.say(quip(Cue::Loud, 0));
    assert!(quiet_for(&mut rx, 1_000).await, "nothing more shows");
    assert_eq!(h.drops().bubbles_hushed, 2);
}

#[tokio::test]
async fn an_answer_shows_once_the_bubble_it_answers_has_gone() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&b, |s| s.members.len() == 3).await;
    let mut rx = h.bubbles();
    a.say(quip(Cue::SongChange, 0));
    let q = next(&mut rx).await;
    // Too early: the quip still shows.
    b.say(Say::Reply(Reply::new(q.id, 0).unwrap()));
    assert!(quiet_for(&mut rx, 500).await);
    tokio::time::sleep(Duration::from_millis(BUBBLE_MS)).await;
    b.say(Say::Reply(Reply::new(q.id, 7).unwrap()));
    let r = next(&mut rx).await;
    assert_eq!(r.from, b.me());
    let Say::Reply(reply) = r.say else {
        panic!("not a reply")
    };
    assert_eq!((reply.to(), reply.text()), (q.id, "Good pick, captain."));
    // Never an answer to an answer.
    a.say(Say::Reply(Reply::new(r.id, 0).unwrap()));
    assert!(quiet_for(&mut rx, 500).await);
    assert_eq!(h.drops().bubbles_hushed, 2);
}

#[tokio::test]
async fn a_malformed_bubble_ends_its_session() {
    let (h, ticket) = host().await;
    let watcher = guest(&ticket, "bo").await;
    let mut rx = watcher.bubbles();
    let long = raw_typed(&"y".repeat(41));
    let invisible = raw_typed(" \u{202E}\n\u{200B} ");
    let spaced = raw_typed("\u{200B} \u{200B}");
    // A reply past the table of answers: `Say::Reply`, to bubble 0.
    let past = [
        vec![2],
        postcard::to_stdvec(&(0u64, REPLIES.len() as u16)).unwrap(),
    ]
    .concat();
    let bad: [&[u8]; 6] = [
        // A quip past its cue's lines: `Say::Quip`, `Cue::StageEmpty`, line 255, which no table
        // reaches.
        &[1, 1, 255],
        &past,
        // A reaction no one drew.
        &[3, 77],
        // Words longer than a bubble takes.
        &long,
        // Words with nothing visible once cleaned, or nothing but a space between.
        &invisible,
        &spaced,
    ];
    for say in bad {
        let mut raw = RawGuest::join(&ticket, "trudy").await;
        wait_state(&watcher, |s| s.members.len() == 3).await;
        let _ = raw.try_send(&say_frame(say)).await;
        let s = wait_state(&h, |s| s.members.len() == 2).await;
        assert!(!s.members.contains_key(&raw.me));
    }
    assert!(quiet_for(&mut rx, 300).await, "no one saw a bubble");
}

/// Runs `room`'s alien at `level`, with every draw 0, which always speaks and always answers.
/// Returns what its screen shows.
fn alien(room: &Arc<Room>, level: Chatter) -> mpsc::UnboundedReceiver<Said> {
    alien_drawing(room, level, 0)
}

/// `alien`, drawing `roll` for every choice.
fn alien_drawing(room: &Arc<Room>, level: Chatter, roll: u32) -> mpsc::UnboundedReceiver<Said> {
    let (tx, rx) = mpsc::unbounded_channel();
    let room = room.clone();
    tokio::spawn(async move {
        let show = |s: &Said| {
            let _ = tx.send(s.clone());
        };
        mosh_engine::chatter::run(&room, || level, || roll, show).await;
    });
    rx
}

#[tokio::test]
async fn an_alien_beaten_to_an_answer_keeps_it() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    wait_state(&h, |s| s.members.len() == 3).await;
    let (h, a, b) = (Arc::new(h), Arc::new(a), Arc::new(b));
    let mut hears = h.bubbles();
    // Both always answer: ann 7.3 s after a bubble, bo at the end of the spread, 8.8 s after.
    let _on_a = alien(&a, Chatter::Lively);
    let _on_b = alien_drawing(&b, Chatter::Lively, 1_499_000);
    h.say(words("who's there?"));
    let asked = next(&mut hears).await;
    let reply = tokio::time::timeout(
        Duration::from_millis(BUBBLE_MS + REPLY_WINDOW_MS),
        hears.recv(),
    )
    .await
    .expect("no answer")
    .unwrap();
    assert!(
        matches!(reply.say, Say::Reply(r) if r.to() == asked.id),
        "{reply:?}"
    );
    assert_eq!(reply.from, a.me());
    // bo saw ann's answer before its own was due, so it never sent one for the floor to drop.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(h.drops().bubbles_hushed, 0);
    assert!(hears.try_recv().is_err());
}

async fn shown(rx: &mut mpsc::UnboundedReceiver<Said>, within: Duration) -> Said {
    tokio::time::timeout(within, rx.recv())
        .await
        .expect("nothing showed")
        .expect("the alien stopped")
}

#[tokio::test]
async fn a_share_on_stage_gets_one_quip_and_one_answer() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    wait_state(&a, |s| s.members.len() == 2).await;
    let (h, a) = (Arc::new(h), Arc::new(a));
    let mut hs = alien(&h, Chatter::Lively);
    let mut on_a = alien(&a, Chatter::Lively);
    // A share takes the empty stage: both aliens quip, and the floor shows the first.
    h.intent(info());
    let quip = shown(&mut hs, WAIT).await;
    let Say::Quip(q) = quip.say else {
        panic!("not a quip: {quip:?}")
    };
    // The first song either alien hears.
    assert_eq!(q.cue(), Cue::FirstSong);
    // The other alien answers once the quip has gone, inside the window the floor allows.
    let reply = shown(&mut hs, Duration::from_millis(BUBBLE_MS + REPLY_WINDOW_MS)).await;
    let Say::Reply(r) = reply.say else {
        panic!("not a reply: {reply:?}")
    };
    assert_eq!(r.to(), quip.id);
    assert_ne!(reply.from, quip.from, "an alien does not answer itself");
    // Both screens showed the same two bubbles, and nothing answers the answer.
    assert_eq!(shown(&mut on_a, WAIT).await, quip);
    assert_eq!(shown(&mut on_a, WAIT).await, reply);
    tokio::time::sleep(Duration::from_millis(BUBBLE_MS + 2_000)).await;
    assert!(hs.try_recv().is_err() && on_a.try_recv().is_err());
    // The losing quip, if one was sent, is the only bubble the floor held back.
    assert!(h.drops().bubbles_hushed <= 1);
}

#[tokio::test]
async fn a_queue_taking_the_stage_in_open_mode_gets_a_song_quip() {
    let (h, ticket) = host().await;
    let h = Arc::new(h);
    h.intent(info());
    wait_state(&h, |s| s.stage == Some(key(h.me(), 1))).await;
    let g = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let me = g.room().me();
    let wav = std::env::temp_dir().join(format!("mosh-chatter-queue-{}.wav", std::process::id()));
    common::wavcheck::write_tone(&wav, 440.0, 2.0);
    g.enqueue(&wav).await.unwrap();
    wait_state(&h, |s| s.has_queued(me)).await;
    // The host's alien starts with the share on stage, then the guest's queue takes it. The queue
    // holds the stage before its owner's queue task publishes it: that is a new song, not an empty
    // stage.
    let mut hs = alien(&h, Chatter::Lively);
    tokio::time::sleep(Duration::from_millis(200)).await;
    g.room()
        .intent(Intent::TakeStage(key(me, SourceId::QUEUE.0)));
    let quip = shown(&mut hs, WAIT).await;
    let _ = std::fs::remove_file(&wav);
    let Say::Quip(q) = quip.say else {
        panic!("not a quip: {quip:?}")
    };
    // The queue takes the stage from the share, with its one and last track: a new song.
    assert!(q.cue().starts_song(), "{:?}", q.cue());
    g.close().await;
}

#[tokio::test]
async fn an_alien_set_to_off_never_speaks_on_its_own() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    wait_state(&a, |s| s.members.len() == 2).await;
    let (h, a) = (Arc::new(h), Arc::new(a));
    let mut hs = alien(&h, Chatter::Off);
    let _on_a = alien(&a, Chatter::Off);
    h.intent(info());
    a.say(words("anyone?"));
    assert_eq!(shown(&mut hs, WAIT).await.say, words("anyone?"));
    tokio::time::sleep(Duration::from_millis(BUBBLE_MS + 2_000)).await;
    assert!(hs.try_recv().is_err(), "no quip, no answer");
}

#[tokio::test]
async fn a_friend_who_joins_gets_a_welcome() {
    let (h, ticket) = host().await;
    let h = Arc::new(h);
    let mut hs = alien(&h, Chatter::Lively);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let a = guest(&ticket, "ann").await;
    let mut on_a = a.bubbles();
    // The welcome waits 3 s for the newcomer's screen, and the alien looks every 5 s.
    let quip = shown(&mut hs, Duration::from_secs(10)).await;
    let Say::Quip(q) = quip.say else {
        panic!("not a quip: {quip:?}")
    };
    assert_eq!((quip.from, q.cue()), (h.me(), Cue::Join));
    // The newcomer sees it too.
    assert_eq!(next(&mut on_a).await, quip);
}
