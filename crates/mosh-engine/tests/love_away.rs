//! A love sent while the play's owner is away (its link dropped, it may come back) reaches no
//! one, yet the host spends the sender's one love for that play: the owner never hears it.

mod common;

use std::time::Duration;

use common::*;
use mosh_core::ids::SourceId;
use mosh_core::love::Play;
use mosh_core::room::{Intent, Mode, ModeKind, SourceInfo, SourceKind};
use mosh_core::wire::{GuestMsg, HostMsg};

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
            if let Some(p) = bo.stage_play().filter(|p| matches!(p, Play::Queued { .. })) {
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
    assert_eq!(bo.stage_play(), Some(play), "still on stage while away");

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
