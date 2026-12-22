//! A love sent while the play's owner is away (its link dropped, it may come back): the host
//! holds it and sends it once, when the owner is back, after the state and the songs the owner
//! needs to show it. A love sent before the host notices the drop goes out on the dead link, and
//! the host says it again when the owner is back.

mod common;

use std::time::Duration;

use common::freeze::Peer;
use common::*;
use iroh::Endpoint;
use mosh_core::ids::{MemberIdx, SourceId};
use mosh_core::love::{Play, told};
use mosh_core::playing::{Playing, Shown};
use mosh_core::room::{Intent, Mode, ModeKind, RoomState, SourceInfo, SourceKind};
use mosh_core::wire::{GuestMsg, HostMsg};
use mosh_engine::{Room, RoomTicket};

/// The host's idle timeout and a reconnect, with time to spare.
const REJOIN: Duration = Duration::from_secs(30);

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

/// Ann shows a song on stage and bo loves it. Ann leaves for good, and cy takes her index and
/// shows the same song from the same source: the same play, as the wire names it. When cy's link
/// drops and comes back, the host says again only the loves it keeps for cy, and bo's was ann's.
#[tokio::test]
async fn a_newcomer_at_the_index_of_an_owner_who_left_hears_no_love_for_the_owner() {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    let mut ann = RawGuest::join(&ticket, "ann").await;
    let index = ann.me;
    let play = live_song_on_stage(&mut ann, &host, &bo).await;
    bo.love(play);
    assert_eq!(next_love(&mut ann, WAIT).await, Some((bo.me(), play)));
    ann.send_msg(&GuestMsg::Bye).await;
    wait_state(&host, |s| !s.members.contains_key(&index)).await;

    let ep = endpoint().await;
    let mut cy = RawGuest::join_on(ep.clone(), &ticket, "cy").await;
    assert_eq!(cy.me, index, "cy takes ann's index");
    assert_eq!(live_song_on_stage(&mut cy, &host, &bo).await, play);
    cy.conn.close(0u32.into(), b"wifi");
    drop(cy);
    wait_state(&host, |s| {
        s.members.get(&index).is_some_and(|m| m.is_away())
    })
    .await;
    let mut cy = RawGuest::join_on(ep, &ticket, "cy").await;
    assert_eq!(cy.me, index);
    assert_eq!(next_love(&mut cy, Duration::from_secs(3)).await, None);
}

/// `own` publishes source 1, takes the stage with it and shows the song "One" on it.
async fn live_song_on_stage(own: &mut RawGuest, host: &Room, bo: &Room) -> Play {
    let k = key(own.me, 1);
    own.send_msg(&GuestMsg::Intent(info())).await;
    wait_state(host, |s| s.is_published(k)).await;
    own.send_msg(&GuestMsg::Intent(Intent::TakeStage(k))).await;
    let song = Playing {
        title: "One".into(),
        artist: "The Artist".into(),
        art: None,
        paused: false,
    };
    own.send_msg(&GuestMsg::Playing(SourceId(1), Some(song)))
        .await;
    on_stage(bo, |p| matches!(p, Play::Live { key, .. } if key == k)).await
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

/// The owner's queued track `Night`, on stage in Queue mode, as bo sees it.
async fn own_track_on_stage(own: &mut RawGuest, host: &Room, bo: &Room) -> Play {
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(bo, |s| s.mode == Mode::Queue).await;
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
    on_stage(bo, |p| matches!(p, Play::Queued { .. })).await
}

/// The next love own hears within `wait`, skipping other messages.
async fn next_love(own: &mut RawGuest, wait: Duration) -> Option<(MemberIdx, Play)> {
    tokio::time::timeout(wait, async {
        loop {
            match own.next_msg().await {
                Some(HostMsg::Loved { by, play }) => return Some((by, play)),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .ok()
    .flatten()
}

/// An owner on this build keeps the loves it showed across its connections, so when it comes back
/// the host says again each love it keeps for the owner's play on stage. An owner on 0.4.0 shows
/// each love its connection has not seen, so the host says none again to it.
#[tokio::test]
async fn an_owner_back_hears_again_each_love_kept_for_its_play_unless_it_runs_0_4_0() {
    for old in [false, true] {
        let (host, ticket) = host().await;
        let bo = guest(&ticket, "bo").await;
        let ep = endpoint().await;
        let join = async |ep: Endpoint| match old {
            true => RawGuest::join_old_on(ep, &ticket, "own").await,
            false => RawGuest::join_on(ep, &ticket, "own").await,
        };
        let mut own = join(ep.clone()).await;
        let play = own_track_on_stage(&mut own, &host, &bo).await;
        bo.love(play);
        assert_eq!(next_love(&mut own, WAIT).await, Some((bo.me(), play)));

        let who = own.me;
        own.conn.close(0u32.into(), b"wifi");
        drop(own);
        wait_state(&host, |s| s.members.get(&who).is_some_and(|m| m.is_away())).await;
        let mut own = join(ep).await;
        assert_eq!(own.me, who);
        let again = next_love(&mut own, Duration::from_secs(3)).await;
        let want = (!old).then_some((bo.me(), play));
        assert_eq!(again, want, "old: {old}");
    }
}

/// A member back on this build hears again only the loves for its own plays: cy owns no play on
/// stage, so it hears none of the loves the host keeps for own's track.
#[tokio::test]
async fn a_member_back_hears_no_love_for_a_play_it_does_not_own() {
    let (host, ticket) = host().await;
    let bo = guest(&ticket, "bo").await;
    let mut own = RawGuest::join(&ticket, "own").await;
    let ep = endpoint().await;
    let cy = RawGuest::join_on(ep.clone(), &ticket, "cy").await;
    let play = own_track_on_stage(&mut own, &host, &bo).await;
    bo.love(play);
    assert_eq!(next_love(&mut own, WAIT).await, Some((bo.me(), play)));

    let who = cy.me;
    cy.conn.close(0u32.into(), b"wifi");
    drop(cy);
    wait_state(&host, |s| s.members.get(&who).is_some_and(|m| m.is_away())).await;
    let mut cy = RawGuest::join_on(ep, &ticket, "cy").await;
    assert_eq!(cy.me, who);
    assert_eq!(next_love(&mut cy, Duration::from_secs(3)).await, None);
}

/// Ann's app goes silent, and bo loves her song before the host notices, so the host sends the
/// love on the link that went quiet. When ann's app reconnects, the host says every love it keeps
/// for her song again, and ann shows bo's love once and not cy's from before the drop again. A
/// frozen app's socket keeps what the host sent meanwhile, so bo's love may also arrive on the old
/// link at the thaw, where a dropped network would lose it: the test above shows that the host
/// says it again.
#[tokio::test]
async fn an_owner_back_from_a_silent_drop_shows_each_love_once() {
    let (host, ticket) = host().await;
    let ann = Peer::join(&ticket, "ann").await;
    let bo = guest(&ticket, "bo").await;
    let cy = guest(&ticket, "cy").await;
    let who = ann.me();
    host.intent(Intent::SetMode(ModeKind::Queue));
    wait_state(&ann, |s| s.mode == Mode::Queue).await;
    ann.intent(Intent::Enqueue {
        title: "Night".into(),
        duration_ms: Some(600_000),
    });
    wait_state(&ann, |s| s.has_queued(who)).await;
    let info = SourceInfo {
        label: "queue".into(),
        kind: SourceKind::File,
        remote: Default::default(),
    };
    ann.intent(Intent::Publish(SourceId::QUEUE, info));
    let play = on_stage(&bo, |p| matches!(p, Play::Queued { .. })).await;
    cy.love(play);
    assert_eq!(loved(&ann, WAIT).await, toast("cy"));

    let frozen = ann.freeze();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let current = |s: &RoomState| s.members.get(&who).is_some_and(|m| !m.is_away());
    assert!(current(&host.state().borrow()), "the host has not noticed");
    bo.love(play);
    wait_within(&host, REJOIN, |s| {
        s.members.get(&who).is_some_and(|m| m.is_away())
    })
    .await;
    frozen.thaw();
    wait_within(&host, REJOIN, current).await;
    let mut toasts = Vec::new();
    while let Some(t) = loved(&ann, Duration::from_secs(3)).await {
        toasts.push(t);
    }
    assert_eq!(toasts, [toast("bo").unwrap()]);
}

fn toast(name: &str) -> Option<(String, String)> {
    Some((name.into(), "Night".into()))
}
