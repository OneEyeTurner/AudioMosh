//! The hand-off driver against a fake control and a room state the test moves by hand. Real
//! time: each test waits out the 1 s debounce once or twice.

use super::*;
use mosh_audio::capture::AppMatch;
use mosh_audio::control::PlayerRef;
use mosh_core::ids::{MemberIdx, PeerAddr, PeerId};
use mosh_core::room::{Intent, SourceInfo, SourceKind, apply, away, join, tick};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Records every call. The counters and `unmuted` steer the answers.
struct Fake {
    calls: Mutex<Vec<&'static str>>,
    support: Support,
    playing: Mutex<bool>,
    muted: Mutex<bool>,
    /// Resumes that time out, and resumes the player would not do.
    resume_fails: Mutex<u32>,
    resume_refused: Mutex<u32>,
    unmute_fails: Mutex<u32>,
    unmuted: Mutex<Unmuted>,
    /// What the player says it can do. `None`: this system cannot press keys.
    can: Mutex<Option<Can>>,
    /// How long a resume takes.
    resume_takes: Mutex<Duration>,
}

impl Fake {
    fn new(support: Support) -> Arc<Fake> {
        Arc::new(Fake {
            calls: Mutex::default(),
            support,
            playing: Mutex::new(true),
            muted: Mutex::new(false),
            resume_fails: Mutex::new(0),
            resume_refused: Mutex::new(0),
            unmute_fails: Mutex::new(0),
            unmuted: Mutex::new(Unmuted::Whole(1)),
            can: Mutex::new(Some(Can {
                next: true,
                previous: true,
                play_pause: true,
            })),
            resume_takes: Mutex::new(Duration::ZERO),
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
    fn play(&self, _: &Target) -> Result<PlayResult, ControlError> {
        self.log("play");
        let mut playing = self.playing.lock().unwrap();
        if *playing {
            return Ok(PlayResult::Nothing);
        }
        *playing = true;
        Ok(PlayResult::Played)
    }
    fn resume(&self, paused: &Paused) -> Result<ResumeResult, ControlError> {
        self.log("resume");
        std::thread::sleep(*self.resume_takes.lock().unwrap());
        let mut fails = self.resume_fails.lock().unwrap();
        if *fails > 0 {
            *fails -= 1;
            return Err(ControlError::Backend("busy".into()));
        }
        let mut refused = self.resume_refused.lock().unwrap();
        if *refused > 0 {
            *refused -= 1;
            return Ok(ResumeResult::Failed(paused.clone()));
        }
        let mut playing = self.playing.lock().unwrap();
        let was = !*playing;
        *playing = true;
        Ok(if was {
            ResumeResult::Resumed
        } else {
            ResumeResult::Nothing
        })
    }
    fn check_paused(&self, _: &mut Paused) -> Result<bool, ControlError> {
        self.log("check");
        Ok(!*self.playing.lock().unwrap())
    }
    fn mute(
        &self,
        target: &Target,
        record: &mut dyn FnMut(&Muted) -> bool,
    ) -> Result<Muted, ControlError> {
        self.log("mute");
        let Target::Apps(apps) = target else {
            return Err(ControlError::Unsupported);
        };
        let muted = Muted {
            apps: apps.clone(),
            ours: vec![7],
            theirs: vec![],
        };
        if !record(&muted) {
            return Err(ControlError::Backend("not recorded".into()));
        }
        *self.muted.lock().unwrap() = true;
        Ok(muted)
    }
    fn check_muted(&self, _: &mut Muted) -> Result<bool, ControlError> {
        self.log("check");
        Ok(*self.muted.lock().unwrap())
    }
    fn unmute(&self, _: &Muted) -> Result<Unmuted, ControlError> {
        self.log("unmute");
        let mut fails = self.unmute_fails.lock().unwrap();
        if *fails > 0 {
            *fails -= 1;
            return Err(ControlError::Backend("busy".into()));
        }
        *self.muted.lock().unwrap() = false;
        Ok(self.unmuted.lock().unwrap().clone())
    }
    fn can(&self, _: &Target) -> Result<Can, ControlError> {
        self.can.lock().unwrap().ok_or(ControlError::Unsupported)
    }
    fn press(&self, _: &Target, action: MediaAction) -> Result<PressResult, ControlError> {
        let Some(can) = *self.can.lock().unwrap() else {
            return Err(ControlError::Unsupported);
        };
        if !can.allows(action) {
            return Ok(PressResult::Refused);
        }
        self.log(match action {
            MediaAction::Next => "next",
            MediaAction::Previous => "previous",
            MediaAction::PlayPause => "playpause",
        });
        if action == MediaAction::PlayPause {
            let mut playing = self.playing.lock().unwrap();
            *playing = !*playing;
        }
        Ok(PressResult::Done)
    }
}

const BOTH: Support = Support {
    pause: true,
    mute: true,
};
const ME: MemberIdx = MemberIdx(1);

/// Me, publishing `MINE` until a test says otherwise.
fn me() -> Me {
    me_publishing(Arc::new(AtomicBool::new(true)))
}

fn me_publishing(mine: Arc<AtomicBool>) -> Me {
    Me {
        peer: PeerId([ME.0; 32]),
        publishes: Arc::new(move |s| s == MINE && mine.load(Relaxed)),
    }
}
const MINE: SourceId = SourceId(0);

fn spotify() -> Target {
    Target::Apps(vec![AppMatch::Name("Spotify".into())])
}

/// Host 0 and me 1, each publishing source 0. My share holds the stage.
fn room() -> RoomState {
    let mut s = RoomState::default();
    for i in 0..2 {
        join(
            &mut s,
            PeerId([i; 32]),
            format!("m{i}").into(),
            PeerAddr::default(),
        )
        .unwrap();
    }
    for m in [1, 0] {
        let info = SourceInfo {
            label: "x".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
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
        state.borrow().first_seat().map(|k| k.member),
        Some(ME),
        "the first publisher holds the stage"
    );
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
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

async fn wait_for_call(fake: &Fake, call: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !fake.calls().contains(&call) {
        assert!(Instant::now() < deadline, "no {call}: {:?}", fake.calls());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_share_picked_with_its_player_paused_plays_it_once() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    // The user paused the player.
    *fake.playing.lock().unwrap() = false;
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    wait_for_call(&fake, "pause").await;
    take_stage(&tx, 1);
    wait_for_call(&fake, "play").await;
    assert!(*fake.playing.lock().unwrap());
    assert_eq!(fake.calls(), ["pause", "play"]);
    // The user pauses it on stage: it stays paused.
    *fake.playing.lock().unwrap() = false;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(fake.calls(), ["pause", "play"]);
    assert!(events.try_recv().is_err(), "a play holds nothing");
    h.close().await;
    assert_eq!(fake.calls(), ["pause", "play"], "ending plays nothing");
}

#[tokio::test]
async fn stopping_the_share_unmutes_at_once() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal.clone());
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
    // The UI let go of the share: no event follows.
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn turning_it_off_restores_and_a_room_that_closes_restores_too() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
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
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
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
    *fake.unmuted.lock().unwrap() = Unmuted::Whole(0);
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    assert!(journal.leftovers().is_empty(), "the share holds it");
    h.untrack(MINE).await;
    let left = journal.leftovers();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1.ours, [7]);

    // The app plays again: repair unmutes it and forgets the entry.
    *fake.unmuted.lock().unwrap() = Unmuted::Whole(1);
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
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal.clone());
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

/// Windows with an output device that cannot be read: the unmute reaches the other devices and
/// the share lets go, since the app plays there. Repair takes what is left, keeps the streams
/// each try read as the user's, and forgets it once a try reads every device.
#[tokio::test]
async fn an_unmute_that_reads_part_lets_the_share_go_and_leaves_the_rest_to_repair() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let left = |ours: Vec<u32>, theirs: Vec<u32>| Muted {
        apps: vec![AppMatch::Name("Spotify".into())],
        ours,
        theirs,
    };
    *fake.unmuted.lock().unwrap() = Unmuted::Part(left(vec![7], vec![8]));
    let journal = Journal::in_memory();
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(h.status()[0].3, Held::Nothing);
    assert_eq!(fake.calls(), ["mute", "unmute"]);
    let kept = journal.leftovers();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].1, left(vec![7], vec![8]));

    *fake.unmuted.lock().unwrap() = Unmuted::Part(left(vec![], vec![8, 7]));
    let control: Arc<dyn Control> = fake.clone();
    let repairing = tokio::spawn(repair(journal.clone(), control));
    let deadline = Instant::now() + Duration::from_secs(10);
    while journal.leftovers().first().map(|(_, m)| m) != Some(&left(vec![], vec![8, 7])) {
        assert!(
            Instant::now() < deadline,
            "repair kept {:?}",
            journal.leftovers()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    *fake.unmuted.lock().unwrap() = Unmuted::Whole(2);
    while !journal.leftovers().is_empty() {
        assert!(Instant::now() < deadline, "repair never read every device");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    repairing.abort();
    h.close().await;
}

#[tokio::test]
async fn a_failed_resume_is_tried_again() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.resume_fails.lock().unwrap() = 1;
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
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
async fn a_player_that_will_not_play_is_tried_three_times_then_let_go() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.resume_refused.lock().unwrap() = 1;
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Paused);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(fake.calls().iter().filter(|c| **c == "resume").count(), 2);
    assert!(*fake.playing.lock().unwrap(), "the second try played it");

    // Refused every time: three tries, then nothing is held and nothing is tried again.
    *fake.resume_refused.lock().unwrap() = 3;
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Paused);
    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    assert_eq!(fake.calls().iter().filter(|c| **c == "resume").count(), 5);
    h.close().await;
    assert_eq!(fake.calls().iter().filter(|c| **c == "resume").count(), 5);
}

#[tokio::test]
async fn a_mute_the_journal_cannot_record_does_not_happen() {
    let blocker = std::env::temp_dir().join(format!("mosh-handoff-blocked-{}", std::process::id()));
    std::fs::write(&blocker, b"").unwrap();
    let journal = Journal::open(blocker.join("handoff.json"));
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal);
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !fake.calls().contains(&"mute") {
        assert!(Instant::now() < deadline, "no mute was tried");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!*fake.muted.lock().unwrap());
    assert!(events.try_recv().is_err(), "nothing is held");
    h.close().await;
    std::fs::remove_file(blocker).unwrap();
}

#[tokio::test]
async fn repair_leaves_a_live_mute_of_the_same_app_alone() {
    let journal = Journal::in_memory();
    // A mute an earlier share could not undo: the app had no stream then.
    let old = journal
        .begin(&Muted {
            apps: vec![AppMatch::Name("Spotify".into())],
            ours: vec![3],
            theirs: vec![],
        })
        .unwrap();
    journal.orphan(old);
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.unmuted.lock().unwrap() = Unmuted::Whole(0);
    let control: Arc<dyn Control> = fake.clone();
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), journal.clone());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    let unmutes = || fake.calls().iter().filter(|c| **c == "unmute").count();
    assert_eq!(unmutes(), 0);

    // The app has a stream now. Repair must wait for the share.
    *fake.unmuted.lock().unwrap() = Unmuted::Whole(1);
    let repairing = tokio::spawn(repair(journal.clone(), control));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(unmutes(), 0, "{:?}", fake.calls());
    assert!(*fake.muted.lock().unwrap());

    take_stage(&tx, 1);
    assert_eq!(next_event(&mut events).await.held, Held::Nothing);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !journal.leftovers().is_empty() {
        assert!(Instant::now() < deadline, "the old mute was never repaired");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(unmutes(), 2, "the share's unmute, then the repair");
    repairing.abort();
    h.close().await;
}

#[tokio::test]
async fn a_share_the_room_drops_restores_at_once_and_is_forgotten() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let mine = Arc::new(AtomicBool::new(true));
    let me = me_publishing(mine.clone());
    let (h, mut events) = Handoff::start(me, state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Mute);
    take_stage(&tx, 0);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    // The capture died: the engine unpublished the source.
    mine.store(false, Relaxed);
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
    mine.store(true, Relaxed);
    tx.send_modify(|s| {
        let info = SourceInfo {
            label: "x".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(s, ME, Intent::Publish(MINE, info), 0).unwrap();
    });
    h.track(MINE, spotify(), Policy::Mute);
    assert_eq!(next_event(&mut events).await.held, Held::Muted);
    h.close().await;
    assert!(!*fake.muted.lock().unwrap());
}

#[tokio::test]
async fn a_press_runs_on_the_shares_player_only_while_it_holds_the_stage() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    assert_eq!(h.press(MINE, MediaAction::Next).await, MediaResult::Done);
    assert_eq!(
        h.press(MINE, MediaAction::PlayPause).await,
        MediaResult::Done
    );
    assert!(!*fake.playing.lock().unwrap(), "the room paused it");
    assert_eq!(fake.calls(), ["next", "playpause"]);
    // Another member takes the stage: the hand-off finds the player paused already, and the
    // room's keys no longer reach it.
    take_stage(&tx, 0);
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    for a in [MediaAction::PlayPause, MediaAction::Next] {
        assert_eq!(h.press(MINE, a).await, MediaResult::NotOnStage);
    }
    assert_eq!(fake.calls(), ["next", "playpause", "pause"]);
    assert!(!*fake.playing.lock().unwrap());
    assert!(events.try_recv().is_err(), "the hand-off holds nothing");
    assert_eq!(
        h.press(SourceId(5), MediaAction::Next).await,
        MediaResult::NoPlayer,
        "not tracked"
    );
    h.close().await;
}

#[tokio::test]
async fn a_press_that_waited_behind_a_slow_resume_is_dropped_not_run_late() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, _events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    take_stage(&tx, 0);
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(fake.calls(), ["pause"]);
    // The stage comes back and the resume takes 3 s. A Next pressed meanwhile waits behind it.
    *fake.resume_takes.lock().unwrap() = Duration::from_secs(3);
    take_stage(&tx, ME.0);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(fake.calls(), ["pause", "resume"]);
    assert_eq!(
        h.press(MINE, MediaAction::Next).await,
        MediaResult::NoAnswer
    );
    assert_eq!(fake.calls(), ["pause", "resume"], "the late Next never ran");
    // A fresh press runs.
    assert_eq!(h.press(MINE, MediaAction::Next).await, MediaResult::Done);
    assert_eq!(fake.calls(), ["pause", "resume", "next"]);
    h.close().await;
}

#[tokio::test]
async fn a_key_the_player_refuses_or_a_system_without_keys_says_so() {
    let (_tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    *fake.can.lock().unwrap() = Some(Can {
        next: true,
        ..Can::default()
    });
    let (h, _events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Off);
    assert_eq!(
        h.press(MINE, MediaAction::Previous).await,
        MediaResult::Refused
    );
    *fake.can.lock().unwrap() = None;
    assert_eq!(
        h.press(MINE, MediaAction::Next).await,
        MediaResult::Unsupported
    );
    assert!(fake.calls().is_empty());
    h.close().await;
}

#[tokio::test]
async fn the_room_hears_what_the_player_can_do_and_each_change() {
    let (_tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let told: Arc<Mutex<Vec<(SourceId, Can)>>> = Arc::default();
    let record = told.clone();
    let announce: AnnounceCan = Arc::new(move |source, can| {
        record.lock().unwrap().push((source, can));
        Ok(true)
    });
    let (h, _events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    let h = h.with_announce(announce);
    h.track(MINE, spotify(), Policy::Pause);
    let all = Can {
        next: true,
        previous: true,
        play_pause: true,
    };
    let only_next = Can {
        next: true,
        ..Can::default()
    };
    let wait_for = |n: usize| {
        let told = told.clone();
        async move {
            for _ in 0..100 {
                if told.lock().unwrap().len() >= n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    };
    wait_for(1).await;
    *fake.can.lock().unwrap() = Some(only_next);
    wait_for(2).await;
    assert_eq!(*told.lock().unwrap(), [(MINE, all), (MINE, only_next)]);
    h.untrack(MINE).await;

    // A system that cannot press keys tells the room nothing.
    *fake.can.lock().unwrap() = None;
    told.lock().unwrap().clear();
    h.track(MINE, spotify(), Policy::Pause);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(told.lock().unwrap().is_empty());
    h.close().await;
}

#[tokio::test]
async fn the_sharer_runs_a_guests_press_only_while_it_lets_guests_in_whatever_the_host_says() {
    let endpoint = crate::bind(iroh::SecretKey::generate(), crate::Relays::Disabled)
        .await
        .unwrap();
    let room = Room::host(endpoint, "me".into()).await.unwrap();
    let info = SourceInfo {
        label: "Spotify".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    room.intent(Intent::Publish(MINE, info));
    let press = |from: u8, source: u8| Press {
        id: 0,
        from: MemberIdx(from),
        source: SourceId(source),
        action: MediaAction::Next,
        received: std::time::Instant::now(),
    };
    let me = room.me().0;
    assert_eq!(may_run(&room, &press(9, 0)), Err(MediaResult::NotAllowed));
    assert_eq!(
        may_run(&room, &press(me, 0)),
        Ok(()),
        "this member, the host here"
    );
    assert_eq!(may_run(&room, &press(9, 3)), Err(MediaResult::NotOnStage));
    assert_eq!(
        may_run(&room, &press(me, SourceId::QUEUE.0)),
        Err(MediaResult::NotOnStage)
    );
    assert_eq!(room.update_remote(MINE, |r| r.guests = true), Ok(true));
    assert_eq!(room.update_remote(MINE, |r| r.guests = true), Ok(false));
    assert_eq!(may_run(&room, &press(9, 0)), Ok(()));
    assert!(room.update_remote(SourceId::QUEUE, |_| {}).is_err());
    assert!(room.update_remote(SourceId(3), |_| {}).is_err());
    // A press that waited behind earlier ones is not run late.
    let mut old = press(me, 0);
    old.received -= PRESS_STALE + std::time::Duration::from_millis(10);
    assert_eq!(may_run(&room, &old), Err(MediaResult::NoAnswer));
    room.leave().await;
}

/// After a fail-over, the new host drops a member whose grace ran out. The member joins it again
/// as a new member, at another index, and says its shares again a moment later. Its share's task
/// follows it there: it acts on that share, and on no stream another member holds at its old
/// index.
#[tokio::test]
async fn a_share_follows_its_member_to_a_new_index() {
    let (tx, state) = watch::channel(room());
    let fake = Fake::new(BOTH);
    let (h, mut events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    assert_eq!(h.press(MINE, MediaAction::Next).await, MediaResult::Done);
    let info = || SourceInfo {
        label: "x".into(),
        kind: SourceKind::Apps,
        remote: Default::default(),
    };
    let (newcomer, moved) = (MemberIdx(1), MemberIdx(2));
    // The host dropped me. A newcomer took my index with a share of the same id and the stage,
    // then I joined again: my share is not listed yet.
    tx.send_modify(|s| {
        away(s, ME, 0);
        tick(s, 1);
        let at = join(s, PeerId([9; 32]), "new".into(), PeerAddr::default()).unwrap();
        assert_eq!(at, newcomer, "my old index");
        apply(s, newcomer, Intent::Publish(MINE, info()), 0).unwrap();
        let theirs = StreamKey {
            member: newcomer,
            source: MINE,
        };
        apply(s, newcomer, Intent::TakeStage(theirs), 0).unwrap();
        let at = join(s, me().peer, "m1".into(), PeerAddr::default()).unwrap();
        assert_eq!(at, moved);
    });
    assert_eq!(
        h.press(MINE, MediaAction::Next).await,
        MediaResult::NotOnStage,
        "the newcomer's share holds the stage"
    );
    // I say my share again, and it takes the stage.
    tx.send_modify(|s| {
        apply(s, moved, Intent::Publish(MINE, info()), 0).unwrap();
    });
    take_stage(&tx, moved.0);
    assert_eq!(h.press(MINE, MediaAction::Next).await, MediaResult::Done);
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(fake.calls(), ["next", "next"], "never paused on stage");
    assert!(events.try_recv().is_err(), "the hand-off holds nothing");
    h.close().await;
}

/// A host that does not list me holds no stream of mine, so my share is off stage. Host 0's share
/// of the same id holds the stage, and index 0 is what an index read from nothing would be.
#[tokio::test]
async fn a_share_whose_member_is_not_listed_is_off_stage() {
    let (tx, state) = watch::channel(room());
    take_stage(&tx, 0);
    tx.send_modify(|s| {
        away(s, ME, 0);
        tick(s, 1);
        assert!(!s.members.contains_key(&ME), "the host dropped me");
    });
    let fake = Fake::new(BOTH);
    let (h, _events) = Handoff::start(me(), state, fake.clone(), Journal::in_memory());
    h.track(MINE, spotify(), Policy::Pause);
    assert_eq!(
        h.press(MINE, MediaAction::Next).await,
        MediaResult::NotOnStage,
        "host 0's share holds the stage"
    );
    assert!(!fake.calls().contains(&"next"), "{:?}", fake.calls());
    h.close().await;
}
