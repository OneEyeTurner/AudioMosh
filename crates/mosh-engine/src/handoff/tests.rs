//! The hand-off driver against a fake control and a room state the test moves by hand. Real
//! time: each test waits out the 1 s debounce once or twice.

use super::*;
use mosh_audio::capture::AppMatch;
use mosh_audio::control::PlayerRef;
use mosh_core::ids::PeerId;
use mosh_core::room::{Intent, SourceInfo, SourceKind, apply, join};

/// Records every call. `pause_result` and `unmute_seen` steer the answers.
struct Fake {
    calls: Mutex<Vec<&'static str>>,
    support: Support,
    playing: Mutex<bool>,
    muted: Mutex<bool>,
    resume_fails: Mutex<u32>,
    unmute_fails: Mutex<u32>,
    unmute_seen: Mutex<usize>,
}

impl Fake {
    fn new(support: Support) -> Arc<Fake> {
        Arc::new(Fake {
            calls: Mutex::default(),
            support,
            playing: Mutex::new(true),
            muted: Mutex::new(false),
            resume_fails: Mutex::new(0),
            unmute_fails: Mutex::new(0),
            unmute_seen: Mutex::new(1),
        })
    }
    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
    fn log(&self, call: &'static str) {
        self.calls.lock().unwrap().push(call);
    }
}

impl Control for Fake {
    fn support(&self, _: &Target) -> Support {
        self.support
    }
    fn pause(&self, _: &Target) -> Result<PauseResult, ControlError> {
        self.log("pause");
        let mut playing = self.playing.lock().unwrap();
        if !*playing {
            return Ok(PauseResult::NotPlaying);
        }
        *playing = false;
        Ok(PauseResult::Paused(Paused {
            players: vec![PlayerRef {
                name: "org.mpris.MediaPlayer2.fake".into(),
                owner: ":1.1".into(),
            }],
        }))
    }
    fn resume(&self, _: &Paused) -> Result<usize, ControlError> {
        self.log("resume");
        let mut fails = self.resume_fails.lock().unwrap();
        if *fails > 0 {
            *fails -= 1;
            return Err(ControlError::Backend("busy".into()));
        }
        let mut playing = self.playing.lock().unwrap();
        let was = !*playing;
        *playing = true;
        Ok(usize::from(was))
    }
    fn check_paused(&self, _: &mut Paused) -> Result<bool, ControlError> {
        self.log("check");
        Ok(!*self.playing.lock().unwrap())
    }
    fn mute(&self, target: &Target) -> Result<Muted, ControlError> {
        self.log("mute");
        *self.muted.lock().unwrap() = true;
        let Target::Apps(apps) = target else {
            return Err(ControlError::Unsupported);
        };
        Ok(Muted {
            apps: apps.clone(),
            ours: vec![7],
            theirs: vec![],
        })
    }
    fn check_muted(&self, _: &mut Muted) -> Result<bool, ControlError> {
        self.log("check");
        Ok(*self.muted.lock().unwrap())
    }
    fn unmute(&self, _: &Muted) -> Result<usize, ControlError> {
        self.log("unmute");
        let mut fails = self.unmute_fails.lock().unwrap();
        if *fails > 0 {
            *fails -= 1;
            return Err(ControlError::Backend("busy".into()));
        }
        *self.muted.lock().unwrap() = false;
        Ok(*self.unmute_seen.lock().unwrap())
    }
}

const BOTH: Support = Support {
    pause: true,
    mute: true,
};
const ME: MemberIdx = MemberIdx(1);
const MINE: SourceId = SourceId(0);

fn spotify() -> Target {
    Target::Apps(vec![AppMatch::Name("Spotify".into())])
}

/// Host 0 and me 1, each publishing source 0. My share holds the stage.
fn room() -> RoomState {
    let mut s = RoomState::default();
    for i in 0..2 {
        join(&mut s, PeerId([i; 32]), format!("m{i}")).unwrap();
    }
    for m in [1, 0] {
        let info = SourceInfo {
            label: "x".into(),
            kind: SourceKind::Apps,
        };
        apply(&mut s, MemberIdx(m), Intent::Publish(MINE, info), 0).unwrap();
    }
    s
}

fn take_stage(tx: &watch::Sender<RoomState>, member: u8) {
    tx.send_modify(|s| {
        let key = StreamKey {
            member: MemberIdx(member),
            source: MINE,
        };
        apply(s, MemberIdx(member), Intent::TakeStage(key), 0).unwrap();
    });
}

async fn next_event(rx: &mut mpsc::UnboundedReceiver<HandoffEvent>) -> HandoffEvent {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("no hand-off event")
        .expect("events closed")
}

#[tokio::test]
async fn pauses_while_another_member_holds_the_stage_and_resumes_after() {
    let (tx, state) = watch::channel(room());
    assert_eq!(
        state.borrow().stage.map(|k| k.member),
        Some(ME),
        "the first publisher holds the stage"
    );
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    let paused = next_event(&mut events).await;
    assert_eq!(paused.held, Held::Paused);
    assert_eq!(h.status()[0].3, Held::Paused);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    let calls = fake.calls();
    assert_eq!(calls.first(), Some(&"pause"));
    assert_eq!(calls.last(), Some(&"resume"));
    h.close().await;
}

#[tokio::test]
async fn stopping_the_share_unmutes_at_once() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    let started = Instant::now();
    h.untrack(MINE).await;
    assert!(started.elapsed() < RESTORE_WAIT);
    assert_eq!(fake.calls(), ["mute", "unmute"]);
    assert!(!*fake.muted.lock().unwrap());
    assert!(journal.leftovers().is_empty());
    assert!(h.status().is_empty());
}

#[tokio::test]
async fn turning_it_off_restores_and_a_room_that_closes_restores_too() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Paused);
    assert!(h.set_policy(MINE, Policy::Off));
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert!(!h.set_policy(SourceId(5), Policy::Off), "not tracked");

    assert!(h.set_policy(MINE, Policy::Mute));
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    drop(tx);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(fake.calls().last(), Some(&"unmute"));
}

#[tokio::test]
async fn a_player_the_user_resumed_is_not_resumed_or_paused_again() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Paused);
    *fake.playing.lock().unwrap() = true;
    // The next check, within 2 s, sees it playing.
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    take_stage(&tx, 1);
    tokio::time::sleep(Duration::from_millis(600)).await;
    h.close().await;
    assert!(!fake.calls().contains(&"resume"), "{:?}", fake.calls());
    assert_eq!(fake.calls().iter().filter(|c| **c == "pause").count(), 1);
}

#[tokio::test]
async fn an_unmute_with_no_stream_to_see_is_left_to_repair() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.unmute_seen.lock().unwrap() = 0;
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    assert!(journal.leftovers().is_empty(), "the share holds it");
    h.untrack(MINE).await;
    let left = journal.leftovers();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1.ours, [7]);

    // The app plays again: repair unmutes it and forgets the entry.
    *fake.unmute_seen.lock().unwrap() = 1;
    let control: Arc<dyn Control> = fake.clone();
    let repairing = tokio::spawn(repair(journal.clone(), control));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !journal.leftovers().is_empty() {
        assert!(Instant::now() < deadline, "repair never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    repairing.abort();
}

#[tokio::test]
async fn a_failed_unmute_is_retried_until_it_works() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.unmute_fails.lock().unwrap() = 1;
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(
        fake.calls().iter().filter(|c| **c == "unmute").count(),
        2,
        "{:?}",
        fake.calls()
    );
    assert!(journal.leftovers().is_empty());
    h.close().await;
}

#[tokio::test]
async fn a_failed_resume_is_tried_again() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.resume_fails.lock().unwrap() = 1;
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Paused);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(
        fake.calls().iter().filter(|c| **c == "resume").count(),
        2,
        "{:?}",
        fake.calls()
    );
    assert!(*fake.playing.lock().unwrap());
    h.close().await;
}

#[tokio::test]
async fn a_share_the_room_drops_restores_at_once_and_is_forgotten() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(ME, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    // The capture died: the engine unpublished the source.
    tx.send_modify(|s| {
        apply(s, ME, Intent::Unpublish(MINE), 0).unwrap();
    });
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert!(!*fake.muted.lock().unwrap());
    let deadline = Instant::now() + Duration::from_secs(2);
    while !h.status().is_empty() {
        assert!(Instant::now() < deadline, "still tracked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // A new share of the same source starts fresh.
    tx.send_modify(|s| {
        let info = SourceInfo {
            label: "x".into(),
            kind: SourceKind::Apps,
        };
        apply(s, ME, Intent::Publish(MINE, info), 0).unwrap();
    });
    h.track(MINE, spotify(), Policy::Mute);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    h.close().await;
    assert!(!*fake.muted.lock().unwrap());
}
