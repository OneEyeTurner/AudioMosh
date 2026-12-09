//! A love sent while the play's owner is away (its link dropped, it may come back): the host
//! holds it and sends it once, when the owner is back, after the state and the songs the owner
//! needs to show it.

mod common;

use std::time::Duration;

use common::*;
use iroh::Endpoint;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::love::{Play, told};
use mosh_core::playing::{Playing, Shown};
use mosh_core::room::{Intent, Mode, ModeKind, SourceInfo, SourceKind};
use mosh_core::wire::{GuestMsg, HostMsg};
use mosh_engine::{Room, RoomTicket};

#[tokio::test]
async fn a_love_sent_while_the_owner_is_away_reaches_it_once_it_is_back() {
    run(true).await;
}

/// Control: the same steps without the love while away. The harness hears the love.
#[tokio::test]
async fn control_a_love_after_the_owner_is_back_reaches_it() {
    run(false).await;
}

async fn run(love_while_away: bool) {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    let ep = endpoint().await;
    let mut own = RawGuest::join_on(ep.clone(), &ticket, "own").await;
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(&bo, |s| s.mode == Mode::Queue).await;
    own.send_msg(&GuestMsg::Intent(Intent::Enqueue {
        title: "Night".into(),
        duration_ms: Some(600_000),
    }))
    .await;
    let info = SourceInfo {
        label: "queue".into(),
        kind: SourceKind::File,
        remote: Default::default(),
    };
    own.send_msg(&GuestMsg::Intent(Intent::Publish(SourceId::QUEUE, info)))
        .await;
    let play = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(p) = bo
                .stage_plays()
                .into_iter()
                .find(|p| matches!(p, Play::Queued { .. }))
            {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("own's track on stage");

    // Own's link drops without a goodbye: it is away, and keeps its track on stage.
    let who = own.me;
    own.conn.close(0u32.into(), b"wifi");
    drop(own);
    wait_state(&host, |s| s.members.get(&who).is_some_and(|m| m.is_away())).await;
    assert!(
        bo.stage_plays().contains(&play),
        "still on stage while away"
    );

    // Bo favorites the song now.
    if love_while_away {
        bo.love(play);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Own comes back on the same device, and bo's app tries once more.
    let mut own = RawGuest::join_on(ep, &ticket, "own").await;
    assert_eq!(own.me, who);
    wait_state(&host, |s| s.members.get(&who).is_some_and(|m| !m.is_away())).await;
    bo.love(play);
    let heard = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match own.next_msg().await {
                Some(HostMsg::Loved { by, play: p }) => return Some((by, p)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .ok()
    .flatten();
    assert_eq!(
        heard,
        Some((bo.me(), play)),
        "the owner never heard bo's love: the host spent it while the owner was away"
    );
}

/// Bo hearts own's queued track once while own is away, and never again. Own hears it once back.
#[tokio::test]
async fn a_love_sent_once_while_the_owner_is_away_reaches_it_once_when_it_is_back() {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    let ep = endpoint().await;
    let mut own = RawGuest::join_on(ep.clone(), &ticket, "own").await;
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(&bo, |s| s.mode == Mode::Queue).await;
    own.send_msg(&GuestMsg::Intent(Intent::Enqueue {
        title: "Night".into(),
        duration_ms: Some(600_000),
    }))
    .await;
    let info = SourceInfo {
        label: "queue".into(),
        kind: SourceKind::File,
        remote: Default::default(),
    };
    own.send_msg(&GuestMsg::Intent(Intent::Publish(SourceId::QUEUE, info)))
        .await;
    let play = on_stage(&bo, |p| matches!(p, Play::Queued { .. })).await;
    let own = away_and_back(own, ep, &ticket, &host, &bo, play).await;
    assert_eq!(heard(own).await, [(bo.me(), play, true)]);
}

/// The same for a live song: own's view has the song before the love, so own can show it.
#[tokio::test]
async fn a_love_for_a_live_song_held_while_the_owner_is_away_finds_its_song() {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    let ep = endpoint().await;
    let mut own = RawGuest::join_on(ep.clone(), &ticket, "own").await;
    let k = key(own.me, 1);
    own.send_msg(&GuestMsg::Intent(info())).await;
    wait_state(&host, |s| s.is_published(k)).await;
    own.send_msg(&GuestMsg::Intent(Intent::TakeStage(k))).await;
    let song = Playing {
        title: "One".into(),
        artist: "The Artist".into(),
        art: None,
        paused: false,
    };
    own.send_msg(&GuestMsg::Playing(SourceId(1), Some(song)))
        .await;
    let play = on_stage(&bo, |p| matches!(p, Play::Live { key, .. } if key == k)).await;
    let own = away_and_back(own, ep, &ticket, &host, &bo, play).await;
    assert_eq!(heard(own).await, [(bo.me(), play, true)]);
}

async fn on_stage(bo: &Room, mut pred: impl FnMut(Play) -> bool) -> Play {
    tokio::time::timeout(WAIT, async {
        loop {
            if let Some(p) = bo.stage_plays().into_iter().find(|p| pred(*p)) {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("own's play on stage")
}

/// Drops own's link, has bo love `play` once while own is away, and brings own back.
async fn away_and_back(
    own: RawGuest,
    ep: Endpoint,
    ticket: &RoomTicket,
    host: &Room,
    bo: &Room,
    play: Play,
) -> RawGuest {
    let who = own.me;
    own.conn.close(0u32.into(), b"wifi");
    drop(own);
    wait_state(host, |s| s.members.get(&who).is_some_and(|m| m.is_away())).await;
    assert!(
        bo.stage_plays().contains(&play),
        "still on stage while away"
    );
    bo.love(play);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let own = RawGuest::join_on(ep, ticket, "own").await;
    assert_eq!(own.me, who);
    own
}

/// Each love own hears in 3 s, and whether it holds against own's view when it lands: the state
/// and songs the host sent before it, as `Loves::heard` checks it.
async fn heard(mut own: RawGuest) -> Vec<(MemberIdx, Play, bool)> {
    let mut state = own.state.clone();
    let mut shown = Shown::new();
    let mut loves = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(msg) = own.next_msg().await {
            match msg {
                HostMsg::State(s) => state = s,
                HostMsg::Playing(k, Some(p)) => {
                    shown.insert(k, p.into());
                }
                HostMsg::Playing(k, None) => {
                    shown.remove(&k);
                }
                HostMsg::Loved { by, play } => {
                    loves.push((by, play, told(&state, &shown, own.me, by, play).is_some()));
                }
                _ => {}
            }
        }
    })
    .await;
    loves
}

/// Ten members heart own's queued track while own is away: more loves than own's control channel
/// has room for before its writer starts. Own hears each of them once it is back.
#[tokio::test]
async fn every_love_held_while_the_owner_is_away_reaches_it() {
    let (host, ticket) = host().await;
    let ep = endpoint().await;
    let mut own = RawGuest::join_on(ep.clone(), &ticket, "own").await;
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(&host, |s| s.mode == Mode::Queue).await;
    own.send_msg(&GuestMsg::Intent(Intent::Enqueue {
        title: "Night".into(),
        duration_ms: Some(600_000),
    }))
    .await;
    let info = SourceInfo {
        label: "queue".into(),
        kind: SourceKind::File,
        remote: Default::default(),
    };
    own.send_msg(&GuestMsg::Intent(Intent::Publish(SourceId::QUEUE, info)))
        .await;
    let play = on_stage(&host, |p| matches!(p, Play::Queued { .. })).await;
    let mut fans = Vec::new();
    for i in 0..10 {
        fans.push(RawGuest::join(&ticket, &format!("fan{i}")).await);
    }

    let who = own.me;
    own.conn.close(0u32.into(), b"wifi");
    drop(own);
    wait_state(&host, |s| s.members.get(&who).is_some_and(|m| m.is_away())).await;
    for fan in &mut fans {
        fan.send_msg(&GuestMsg::Love(play)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let own = RawGuest::join_on(ep, &ticket, "own").await;
    assert_eq!(own.me, who);

    let mut loves = heard(own).await;
    loves.sort();
    let mut want: Vec<_> = fans.iter().map(|f| (f.me, play, true)).collect();
    want.sort();
    assert_eq!(
        loves,
        want,
        "own heard {} of {} loves",
        loves.len(),
        want.len()
    );
}
