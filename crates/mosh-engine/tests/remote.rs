//! Room control over real loopback rooms: a member presses a media key on the share on stage, the
//! host checks it and passes it to the sharer only, the sharer's own task runs it on a fake
//! player, and the answer goes back to the member who pressed and to no one else.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use mosh_audio::capture::AppMatch;
use mosh_audio::control::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PressResult,
    ResumeResult, Target, Unmuted,
};
use mosh_core::ids::{SourceId, StreamKey};
use mosh_core::remote::{MediaResult, Remote, SHARE_GAP_MS};
use mosh_core::room::{Intent, SourceInfo, SourceKind};
use mosh_core::wire::{GuestMsg, HostMsg, encode_frame};
use mosh_engine::handoff::{Control, Handoff, Journal, Me, Policy, Support, serve};
use mosh_engine::{Room, RoomEvent};

const SRC: SourceId = SourceId(1);

/// A player that takes every key and records it. It never plays or pauses for the hand-off.
#[derive(Default)]
struct Player(Mutex<Vec<MediaAction>>);

impl Player {
    fn keys(&self) -> Vec<MediaAction> {
        self.0.lock().unwrap().clone()
    }
}

impl Control for Player {
    fn support(&self, _: &Target) -> Support {
        Support::default()
    }
    fn pause(&self, _: &Target) -> Result<PauseResult, ControlError> {
        Ok(PauseResult::NotPlaying)
    }
    fn play(&self, _: &Target) -> Result<PlayResult, ControlError> {
        Ok(PlayResult::Nothing)
    }
    fn resume(&self, _: &Paused) -> Result<ResumeResult, ControlError> {
        Ok(ResumeResult::Nothing)
    }
    fn check_paused(&self, _: &mut Paused) -> Result<bool, ControlError> {
        Ok(false)
    }
    fn mute(&self, _: &Target, _: &mut dyn FnMut(&Muted) -> bool) -> Result<Muted, ControlError> {
        Err(ControlError::Unsupported)
    }
    fn check_muted(&self, _: &mut Muted) -> Result<bool, ControlError> {
        Ok(false)
    }
    fn unmute(&self, _: &Muted) -> Result<Unmuted, ControlError> {
        Ok(Unmuted::Whole(0))
    }
    fn can(&self, _: &Target) -> Result<Can, ControlError> {
        Ok(Can {
            next: true,
            previous: true,
            play_pause: true,
        })
    }
    fn press(&self, _: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
        self.0.lock().unwrap().push(action);
        Ok(PressResult::Done)
    }
}

/// `room` shares source 1 with every key and `guests` as asked, serves the room's presses through
/// a hand-off over `player`, and tells the room what the player can do. Returns the hand-off.
async fn share(room: &Arc<Room>, guests: bool, player: Arc<Player>) -> Arc<Handoff> {
    let info = SourceInfo {
        label: "Spotify".into(),
        kind: SourceKind::Apps,
        remote: Remote {
            can: Can::default(),
            guests,
        },
    };
    room.intent(Intent::Publish(SRC, info));
    // Tracked once the room lists it, as the app does after `publish`.
    let k = key(room.me(), SRC.0);
    wait_state(room, |s| s.is_published(k)).await;
    let weak = Arc::downgrade(room);
    let announce = Arc::new(move |source, can| match weak.upgrade() {
        Some(r) => r.update_remote(source, |remote| remote.can = can),
        None => Err("gone"),
    });
    let (handoff, _) = Handoff::start(Me::of(room), room.state(), player, Journal::in_memory());
    let handoff = Arc::new(handoff.with_announce(announce));
    handoff.track(
        SRC,
        Target::Apps(vec![AppMatch::Name("Spotify".into())]),
        Policy::Off,
    );
    tokio::spawn(serve(room.take_presses().unwrap(), handoff.clone()));
    wait_state(room, |s| {
        s.first_seat() == Some(k) && remote_of(s, k).can.next
    })
    .await;
    handoff
}

/// The room control the state lists for share `k`, or none.
fn remote_of(s: &mosh_core::room::RoomState, k: StreamKey) -> Remote {
    s.members
        .get(&k.member)
        .and_then(|m| m.sources.get(&k.source))
        .map_or(Remote::default(), |i| i.remote)
}

/// The answer to this member's last press.
async fn pressed(room: &Room) -> MediaResult {
    loop {
        let ev = tokio::time::timeout(WAIT, room.next_event())
            .await
            .expect("no answer")
            .expect("events closed");
        if let RoomEvent::Pressed { result, .. } = ev {
            return result;
        }
    }
}

/// No press answer reaches `room` for a while.
async fn hears_no_answer(room: &Room) {
    let quiet = tokio::time::timeout(Duration::from_millis(400), async {
        loop {
            if let Some(RoomEvent::Pressed { .. }) = room.next_event().await {
                return;
            }
        }
    })
    .await;
    assert!(
        quiet.is_err(),
        "an answer reached a member who did not press"
    );
}

async fn gap() {
    tokio::time::sleep(Duration::from_millis(SHARE_GAP_MS + 100)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_press_reaches_only_the_sharer_once_the_sharer_lets_guests_in() {
    let (host, ticket) = host().await;
    let ann = Arc::new(guest(&ticket, "ann").await);
    let bo = guest(&ticket, "bo").await;
    let mut cy = RawGuest::join(&ticket, "cy").await;
    let player = Arc::new(Player::default());
    let _handoff = share(&ann, false, player.clone()).await;
    let k = key(ann.me(), SRC.0);
    wait_state(&bo, |s| {
        remote_of(s, k).can.next && s.first_seat() == Some(k)
    })
    .await;

    // A guest is not let in yet: the host refuses, and nothing reaches the player.
    bo.press(k, MediaAction::Next).unwrap();
    assert_eq!(pressed(&bo).await, MediaResult::NotAllowed);
    // The host always may.
    host.press(k, MediaAction::Next).unwrap();
    assert_eq!(pressed(&host).await, MediaResult::Done);
    assert_eq!(player.keys(), [MediaAction::Next]);
    hears_no_answer(&bo).await;

    // The sharer lets guests in.
    assert_eq!(ann.update_remote(SRC, |r| r.guests = true), Ok(true));
    wait_state(&bo, |s| remote_of(s, k).guests).await;
    gap().await;
    bo.press(k, MediaAction::PlayPause).unwrap();
    assert_eq!(pressed(&bo).await, MediaResult::Done);
    assert_eq!(player.keys(), [MediaAction::Next, MediaAction::PlayPause]);
    hears_no_answer(&host).await;

    // Two presses within a second: the share takes one.
    gap().await;
    bo.press(k, MediaAction::Next).unwrap();
    host.press(k, MediaAction::Next).unwrap();
    let mut answers = [pressed(&bo).await, pressed(&host).await];
    answers.sort_by_key(|r| *r != MediaResult::Done);
    assert_eq!(answers, [MediaResult::Done, MediaResult::TooFast]);
    assert_eq!(player.keys().len(), 3, "one song skipped");

    // The bystander saw none of it: no press and no answer came its way.
    let seen = tokio::time::timeout(Duration::from_millis(300), async {
        loop {
            match cy.next_msg().await {
                Some(HostMsg::Press { .. } | HostMsg::Answer { .. }) => return true,
                Some(_) => {}
                None => return false,
            }
        }
    })
    .await;
    assert_ne!(seen, Ok(true), "a press or an answer reached a bystander");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_host_runs_presses_on_its_own_share() {
    let (host, ticket) = host().await;
    let host = Arc::new(host);
    let bo = guest(&ticket, "bo").await;
    let player = Arc::new(Player::default());
    let _handoff = share(&host, true, player.clone()).await;
    let k = key(host.me(), SRC.0);
    wait_state(&bo, |s| remote_of(s, k).can.next).await;
    bo.press(k, MediaAction::Previous).unwrap();
    assert_eq!(pressed(&bo).await, MediaResult::Done);
    assert_eq!(player.keys(), [MediaAction::Previous]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_off_stage_is_refused_and_a_forged_answer_reaches_no_one() {
    let (host, ticket) = host().await;
    let ann = Arc::new(guest(&ticket, "ann").await);
    let bo = guest(&ticket, "bo").await;
    let mut cy = RawGuest::join(&ticket, "cy").await;
    let player = Arc::new(Player::default());
    let _handoff = share(&ann, true, player.clone()).await;
    let k = key(ann.me(), SRC.0);

    // A share that is not on stage, and the queue source, are not the host's to forward.
    let off = StreamKey {
        member: ann.me(),
        source: SourceId(4),
    };
    cy.send_msg(&GuestMsg::Press(off, MediaAction::Next)).await;
    cy.send_msg(&GuestMsg::Press(key(ann.me(), 255), MediaAction::Next))
        .await;
    for _ in 0..2 {
        let answer = loop {
            match cy.next_msg().await.expect("closed") {
                HostMsg::Answer { result, .. } => break result,
                _ => continue,
            }
        };
        assert_eq!(answer, MediaResult::NotOnStage);
    }

    // A guest that is not the sharer answers a press the host never passed it. The answer goes
    // nowhere and breaks nothing. Whether a forged answer to a live press id reaches anyone is
    // the core's `an_answer_reaches_only_the_member_who_pressed_and_only_from_the_sharer` test,
    // which can pick the id.
    bo.press(k, MediaAction::Next).unwrap();
    cy.send_msg(&GuestMsg::Answer(0, MediaResult::Refused))
        .await;
    assert_eq!(pressed(&bo).await, MediaResult::Done);
    hears_no_answer(&bo).await;
    assert_eq!(player.keys(), [MediaAction::Next]);
    // A forged answer is no protocol error: cy is still in the room.
    assert!(host.state().borrow().members.contains_key(&cy.me));
}

/// Each refused press gets an answer, so a guest's presses share its intent limit: past the
/// burst of 250 the host drops them unanswered.
#[tokio::test(flavor = "multi_thread")]
async fn a_press_flood_is_cut_by_the_intent_limit() {
    let (host, ticket) = host().await;
    let mut cy = RawGuest::join(&ticket, "cy").await;
    // Nothing is published, so the desk refuses each one with an answer: the first few as off
    // stage, the rest as too fast.
    let off = key(host.me(), 4);
    let sent = 600;
    let flood: Vec<u8> = (0..sent)
        .flat_map(|_| encode_frame(&GuestMsg::Press(off, MediaAction::Next)))
        .collect();
    let before = host.drops().intents_rate_limited;
    assert!(cy.try_send(&flood).await);
    let mut answers = 0;
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), cy.next_msg()).await
    {
        if let HostMsg::Answer { result, .. } = msg {
            assert!(
                matches!(result, MediaResult::NotOnStage | MediaResult::TooFast),
                "{result:?}"
            );
            answers += 1;
        }
    }
    let dropped = host.drops().intents_rate_limited - before;
    assert!(dropped >= 300, "the host dropped {dropped} of {sent}");
    assert!(answers <= sent - dropped, "{answers} answers");
    assert!(host.state().borrow().members.contains_key(&cy.me));
}
