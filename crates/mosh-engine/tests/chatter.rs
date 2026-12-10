//! Speech bubbles on real loopback endpoints: what one alien says reaches every member with its
//! sender stamped by the host, the host's floor keeps the room quiet, an answer follows the bubble
//! it answers, a malformed bubble ends the sender's session, and a peer on an older version never
//! gets a line it lacks.

mod common;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode, SecretKey};
use mosh_core::chatter::{
    AUTO_GAP_MS, BUBBLE_MS, Chatter, Cue, Feeling, Quip, REPLIES, REPLY_WINDOW_MS, Reaction, Reply,
    Said, Say, TYPED_EVERY_MS, Words,
};
use mosh_core::ids::SourceId;
use mosh_core::invite::InvitePolicy;
use mosh_core::room::Intent;
use mosh_core::temper::Temperament;
use mosh_core::wire::{
    ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24, ALPN_25, ALPN_26, ALPN_27, ALPN_28, GuestMsg,
    HostMsg, Version,
};
use mosh_engine::chatter::Deaf;
use mosh_engine::{Bubble, Output, Room, Session};
use tokio::sync::{broadcast, mpsc};

/// The next bubble `rx` hears, within `WAIT`.
async fn next(rx: &mut broadcast::Receiver<Bubble>) -> Said {
    next_bubble(rx).await.said
}

/// The next bubble `rx` hears with its feeling, within `WAIT`.
async fn next_bubble(rx: &mut broadcast::Receiver<Bubble>) -> Bubble {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("no bubble came")
        .expect("the bubbles ended")
}

/// Whether `rx` hears nothing for `ms`.
async fn quiet_for(rx: &mut broadcast::Receiver<Bubble>, ms: u64) -> bool {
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
    a.say(words("hi"), Feeling::Plain);
    h.say(Say::React(Reaction::TractorBeam), Feeling::Plain);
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
    a.say(words("one"), Feeling::Plain);
    a.say(words("two"), Feeling::Plain);
    a.say(quip(Cue::SongChange, 1), Feeling::Plain);
    assert_eq!(next(&mut rx).await.say, words("one"));
    let q = next(&mut rx).await;
    assert_eq!((q.from, q.say), (a.me(), quip(Cue::SongChange, 1)));
    // Another alien's quip inside the room's gap.
    b.say(quip(Cue::Loud, 0), Feeling::Plain);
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
    a.say(quip(Cue::SongChange, 0), Feeling::Plain);
    let q = next(&mut rx).await;
    // Too early: the quip still shows.
    b.say(Say::Reply(Reply::new(q.id, 0).unwrap()), Feeling::Plain);
    assert!(quiet_for(&mut rx, 500).await);
    tokio::time::sleep(Duration::from_millis(BUBBLE_MS)).await;
    b.say(Say::Reply(Reply::new(q.id, 7).unwrap()), Feeling::Plain);
    let r = next(&mut rx).await;
    assert_eq!(r.from, b.me());
    let Say::Reply(reply) = r.say else {
        panic!("not a reply")
    };
    assert_eq!((reply.to(), reply.text()), (q.id, "Good pick, captain."));
    // Never an answer to an answer.
    a.say(Say::Reply(Reply::new(r.id, 0).unwrap()), Feeling::Plain);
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
        let show = |b: &Bubble| {
            let _ = tx.send(b.said.clone());
        };
        let temper = || Temperament::from_chatter(level);
        mosh_engine::chatter::run(&room, &Deaf, temper, || roll, show).await;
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
    h.say(words("who's there?"), Feeling::Plain);
    let asked = next(&mut hears).await;
    let reply = tokio::time::timeout(
        Duration::from_millis(BUBBLE_MS + REPLY_WINDOW_MS),
        hears.recv(),
    )
    .await
    .expect("no answer")
    .unwrap()
    .said;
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
    wait_state(&h, |s| s.first_seat() == Some(key(h.me(), 1))).await;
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
    a.say(words("anyone?"), Feeling::Plain);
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

/// A quip, an answer to it and then words, in a room with a guest on `audiomosh/20` (0.4.0) and
/// one on `/21`. Returns the three bubbles, and the ids of the bubbles each older guest read.
async fn past_older_guests(first: Say, answer: u16) -> ([Said; 3], [Vec<u64>; 2]) {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let mut older = [
        RawGuest::join_speaking(&ticket, "v20", ALPN_20).await,
        RawGuest::join_speaking(&ticket, "v21", ALPN_21).await,
    ];
    wait_state(&b, |s| s.members.len() == 5).await;
    let mut rx = b.bubbles();
    a.say(first, Feeling::Plain);
    let q = next(&mut rx).await;
    tokio::time::sleep(Duration::from_millis(BUBBLE_MS)).await;
    b.say(
        Say::Reply(Reply::new(q.id, answer).unwrap()),
        Feeling::Plain,
    );
    let r = next(&mut rx).await;
    a.say(words("after"), Feeling::Plain);
    let w = next(&mut rx).await;
    let mut read = [Vec::new(), Vec::new()];
    for (g, ids) in older.iter_mut().zip(&mut read) {
        let quiet = Duration::from_millis(500);
        while let Ok(Some(msg)) = tokio::time::timeout(quiet, g.next_msg()).await {
            if let HostMsg::Said(said) = msg {
                ids.push(said.id);
            }
        }
        assert!(g.conn.close_reason().is_none(), "an older guest stays");
        assert!(h.state().borrow().members.contains_key(&g.me));
    }
    ([q, r, w], read)
}

#[tokio::test]
async fn older_peers_see_only_the_lines_they_know() {
    let newest = REPLIES.len() as u16 - 1;
    let (([_, r, w], new_quip), ([q, _, w2], new_answer)) = tokio::join!(
        // A quip past 0.4.0's lines, answered with one 0.4.0 knows ("Good pick, captain.").
        past_older_guests(quip(Cue::Join, 0), 7),
        // A quip 0.4.0 knows, answered with one past its lines.
        past_older_guests(quip(Cue::SongChange, 0), newest),
    );
    for ids in new_quip {
        assert_eq!(ids, [r.id, w.id], "the quip skipped");
    }
    for ids in new_answer {
        assert_eq!(ids, [q.id, w2.id], "the answer skipped");
    }
}

/// A loopback endpoint that accepts only `alpn`, as a build that speaks only it binds.
async fn endpoint_speaking(alpn: &[u8]) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .secret_key(SecretKey::generate())
        .alpns(vec![alpn.to_vec()])
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_guest_of_an_older_host_sends_only_the_lines_it_knows() {
    for alpn in [ALPN_20, ALPN_21] {
        let h = Room::host(endpoint_speaking(alpn).await, "host".into())
            .await
            .unwrap();
        let (_, ticket) = h.invite(InvitePolicy::OPEN, None).await.unwrap();
        let g = guest(&ticket, "ann").await;
        let mut rx = h.bubbles();
        // The host reads at `alpn`: a line past 0.4.0's would end the guest's session.
        g.say(quip(Cue::Join, 0), Feeling::Plain);
        g.say(words("still here"), Feeling::Plain);
        assert_eq!(next(&mut rx).await.say, words("still here"));
        assert!(quiet_for(&mut rx, 300).await);
        assert!(h.state().borrow().members.contains_key(&g.me()));
    }
}

/// Typed words in a feeling reach a `/23` member with it, a member on an older version as plain
/// words, and the floor still counts them as the one bubble every member sends in five seconds.
#[tokio::test]
async fn a_felt_bubble_reaches_a_new_guest_felt_and_an_older_one_plain() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    let b = guest(&ticket, "bo").await;
    let mut new = RawGuest::join(&ticket, "v23").await;
    let mut older = [
        RawGuest::join_speaking(&ticket, "v20", ALPN_20).await,
        RawGuest::join_speaking(&ticket, "v22", ALPN_22).await,
    ];
    wait_state(&b, |s| s.members.len() == 6).await;
    let (mut hb, mut bb) = (h.bubbles(), b.bubbles());
    let sent = Words::new("so good").unwrap();
    a.say(Say::Typed(sent.clone()), Feeling::Excited);
    for rx in [&mut hb, &mut bb] {
        let got = next_bubble(rx).await;
        assert_eq!(got.said.from, a.me());
        assert_eq!(got.said.say, Say::Typed(sent.clone()));
        assert_eq!(got.feeling, Feeling::Excited);
    }
    // The host's own words carry its feeling too, and a second bubble from ann is hushed.
    h.say(Say::Typed(sent.clone()), Feeling::Weird);
    assert_eq!(next_bubble(&mut bb).await.feeling, Feeling::Weird);
    a.say(words("again"), Feeling::Smug);
    assert!(quiet_for(&mut bb, 300).await);
    assert_eq!(h.drops().bubbles_hushed, 1);
    // A quip shows its line's own feeling, and a reaction none.
    h.say(quip(Cue::Loud, 0), Feeling::Chill);
    let q = next_bubble(&mut bb).await;
    assert_eq!(q.feeling, Quip::new(Cue::Loud, 0).unwrap().feeling());
    h.say(Say::React(Reaction::Alien), Feeling::Chill);
    assert_eq!(next_bubble(&mut bb).await.feeling, Feeling::Plain);

    // The raw `/23` guest was sent the felt message, and each older one the plain `Said`.
    let mut felt = None;
    while let Some(msg) = new.next_msg().await {
        if let HostMsg::SaidFelt { words, feeling, .. } = msg {
            felt = Some((words, feeling));
            break;
        }
    }
    assert_eq!(felt, Some((sent.clone(), Feeling::Excited)));
    for g in &mut older {
        let mut plain = Vec::new();
        let quiet = Duration::from_millis(500);
        while let Ok(Some(msg)) = tokio::time::timeout(quiet, g.next_msg()).await {
            match msg {
                HostMsg::Said(Said {
                    say: Say::Typed(w),
                    from,
                    ..
                }) => plain.push((from, w)),
                HostMsg::SaidFelt { .. } => panic!("an older guest was sent a felt bubble"),
                _ => {}
            }
        }
        assert_eq!(plain, [(a.me(), sent.clone()), (h.me(), sent.clone())]);
        assert!(g.conn.close_reason().is_none(), "an older guest stays");
        assert!(h.state().borrow().members.contains_key(&g.me));
    }
}

/// The reactions a raw guest is sent, until it hears nothing for half a second.
async fn reactions_sent(g: &mut RawGuest) -> Vec<Reaction> {
    let quiet = Duration::from_millis(500);
    let mut seen = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(quiet, g.next_msg()).await {
        if let HostMsg::Said(Said {
            say: Say::React(r), ..
        }) = msg
        {
            seen.push(r);
        }
    }
    seen
}

/// The reactions past 0.4.0's reach a `/28` member and a newer one and no one on an older version,
/// who still see the reactions they know and stay.
#[tokio::test]
async fn a_new_reaction_reaches_a_28_member_and_no_older_one() {
    let (h, ticket) = host().await;
    let a = guest(&ticket, "ann").await;
    assert_eq!(a.host_speaks(), Version::NEWEST);
    let mut new = RawGuest::join(&ticket, "v30").await;
    let mut v28 = RawGuest::join_speaking(&ticket, "v28", ALPN_28).await;
    let mut older = [
        RawGuest::join_speaking(&ticket, "v20", ALPN_20).await,
        RawGuest::join_speaking(&ticket, "v22", ALPN_22).await,
        RawGuest::join_speaking(&ticket, "v23", ALPN_23).await,
        RawGuest::join_speaking(&ticket, "v24", ALPN_24).await,
        RawGuest::join_speaking(&ticket, "v25", ALPN_25).await,
        RawGuest::join_speaking(&ticket, "v26", ALPN_26).await,
        RawGuest::join_speaking(&ticket, "v27", ALPN_27).await,
    ];
    wait_state(&a, |s| s.members.len() == 11).await;
    let mut ha = a.bubbles();
    h.say(Say::React(Reaction::Headbang), Feeling::Plain);
    assert_eq!(
        next_bubble(&mut ha).await.said.say,
        Say::React(Reaction::Headbang)
    );
    h.say(Say::React(Reaction::Ufo), Feeling::Plain);
    assert_eq!(
        next_bubble(&mut ha).await.said.say,
        Say::React(Reaction::Ufo)
    );
    assert_eq!(
        reactions_sent(&mut new).await,
        [Reaction::Headbang, Reaction::Ufo]
    );
    assert_eq!(
        reactions_sent(&mut v28).await,
        [Reaction::Headbang, Reaction::Ufo]
    );
    for g in &mut older {
        assert_eq!(reactions_sent(g).await, [Reaction::Ufo]);
        assert!(g.conn.close_reason().is_none(), "an older guest stays");
        assert!(h.state().borrow().members.contains_key(&g.me));
    }
}

/// A guest sends a new reaction only to a host on `/28`: an older host is never sent one, which
/// would end the guest's session.
#[tokio::test]
async fn a_guest_of_an_older_host_knows_it_and_sends_only_the_reactions_it_knows() {
    for alpn in [
        ALPN_20, ALPN_21, ALPN_22, ALPN_23, ALPN_24, ALPN_25, ALPN_26, ALPN_27,
    ] {
        let h = Room::host(endpoint_speaking(alpn).await, "host".into())
            .await
            .unwrap();
        let (_, ticket) = h.invite(InvitePolicy::OPEN, None).await.unwrap();
        let g = guest(&ticket, "ann").await;
        // What the page reads to dim the reactions the host cannot show.
        assert_eq!(Some(g.host_speaks()), Version::from_alpn(alpn));
        assert_eq!(h.host_speaks(), Version::NEWEST);
        let mut rx = h.bubbles();
        for r in [Reaction::Headbang, Reaction::Dizzy, Reaction::Hype] {
            g.say(Say::React(r), Feeling::Plain);
        }
        g.say(Say::React(Reaction::Ufo), Feeling::Plain);
        assert_eq!(
            next_bubble(&mut rx).await.said.say,
            Say::React(Reaction::Ufo)
        );
        assert!(quiet_for(&mut rx, 300).await);
        assert!(h.state().borrow().members.contains_key(&g.me()));
    }
}

/// The state a guest shows changes again once its link to the host is up. A view drawn when the
/// state arrived read the newest protocol, and draws again with the host's.
#[tokio::test]
async fn a_guest_shows_its_state_again_once_its_link_speaks_23() {
    let h = Room::host(endpoint_speaking(ALPN_23).await, "host".into())
        .await
        .unwrap();
    let (_, ticket) = h.invite(InvitePolicy::OPEN, None).await.unwrap();
    let g = guest(&ticket, "ann").await;
    // Read before the room's own task first runs, so no later message from the host can stand in
    // for the change.
    assert!(g.state().has_changed().unwrap());
    assert_eq!(g.host_speaks(), Version::V23);
}

/// A guest of a host on an older version sends its felt words as plain ones, and stays.
#[tokio::test]
async fn a_guest_of_an_older_host_sends_felt_words_plainly() {
    for alpn in [ALPN_20, ALPN_21, ALPN_22] {
        let h = Room::host(endpoint_speaking(alpn).await, "host".into())
            .await
            .unwrap();
        let (_, ticket) = h.invite(InvitePolicy::OPEN, None).await.unwrap();
        let g = guest(&ticket, "ann").await;
        let mut rx = h.bubbles();
        g.say(words("still here"), Feeling::Wholesome);
        let got = next_bubble(&mut rx).await;
        assert_eq!(got.said.say, words("still here"));
        assert_eq!(got.feeling, Feeling::Plain);
        assert!(h.state().borrow().members.contains_key(&g.me()));
        // Its looks are not sent to a host that cannot read them.
        g.set_looks(mosh_core::looks::Looks::default());
        assert!(quiet_for(&mut rx, 300).await);
        assert!(h.state().borrow().members.contains_key(&g.me()));
    }
}
