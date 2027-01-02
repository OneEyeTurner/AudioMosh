//! The monitor over real loopback connections, with WAV files for outputs and a made-up player for
//! the capture, so no test needs an audio device. Run with `--nocapture` for the numbers.

use iroh::SecretKey;
use mosh_audio::receive::StreamStats;
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::invite::InvitePolicy;
use mosh_core::invite::InviteToken;
use mosh_core::latency::Delay;
use mosh_core::monitor::{Blocked, DISCORD_GONE_MS, DRY_MS, Refusal, SETTLE_MS};
use mosh_core::room::{Intent, SourceInfo, join};
use mosh_core::wire::{AudioHeader, HostMsg, encode_datagram, encode_frame};

use super::super::{Arrived, Cmd, Listen, Output, Running, Session, SourceInput};
use super::*;
use crate::{Relays, RoomTicket, bind};

#[path = "../../tests/common/wavcheck.rs"]
mod wavcheck;
use wavcheck::TempWav;

const SHARE: SourceId = SourceId(1);
const LONG: Duration = Duration::from_secs(15);
/// What a restore takes at most: 200 ms of buffer and 500 ms, a count read every 100 ms, and a
/// process that stands still for 600 ms and then wakes a thread 160 ms late.
const SOON: Duration = Duration::from_secs(2);
const BURST_EVERY: u64 = SAMPLE_RATE as u64 / 2;

/// What a [`Player440`] was told, when, and its switches.
#[derive(Default)]
struct Told {
    silenced: Mutex<Vec<(Instant, bool)>>,
    /// The player is paused: the capture delivers nothing.
    paused: AtomicBool,
    refuses: AtomicBool,
    /// The capture sees a Discord screen share with audio.
    discord: AtomicBool,
    /// How long the audio server takes to answer, in ms.
    answer_ms: AtomicU64,
}

impl Told {
    fn last(&self) -> Option<(Instant, bool)> {
        self.silenced.lock().unwrap().last().copied()
    }
    fn moves(&self) -> usize {
        self.silenced.lock().unwrap().len()
    }
    fn pause(&self, on: bool) {
        self.paused.store(on, Ordering::Relaxed);
    }
    fn tell(&self, on: bool) {
        self.silenced.lock().unwrap().push((Instant::now(), on));
    }
    /// When the player was first silenced after its first `moves` changes.
    async fn silenced_after(&self, moves: usize) -> Instant {
        let silenced = async {
            loop {
                let since = self.silenced.lock().unwrap()[moves..].to_vec();
                if let Some((at, _)) = since.iter().find(|(_, on)| *on) {
                    return *at;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let found = tokio::time::timeout(LONG, silenced).await;
        found.expect("never silenced again")
    }
    /// When the player was last restored, which must be within `within`.
    async fn restored(&self, within: Duration) -> Instant {
        let end = Instant::now() + within;
        loop {
            match self.last() {
                Some((at, false)) => return at,
                _ if Instant::now() > end => panic!("still silenced after {within:?}"),
                _ => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    }
}

/// A player in real time: a 440 Hz burst of 50 ms every 500 ms. Restores on drop, as `Capture`
/// does.
struct Player440 {
    told: Arc<Told>,
    start: Instant,
    at: u64,
    silent: bool,
    /// Why it is not silent, until the next request.
    why: Option<Refusal>,
    /// The request it has yet to answer, and when it will.
    asked: Option<(Instant, bool)>,
}

impl Player440 {
    fn answer(&mut self) {
        let refusal = if self.discord_share() {
            Some(Refusal::DiscordShare)
        } else {
            let refuses = self.told.refuses.load(Ordering::Relaxed);
            refuses.then(|| "it cannot be moved".into())
        };
        if let Some((_, on)) = self.asked.take_if(|(due, _)| Instant::now() >= *due) {
            self.why = refusal.filter(|_| on);
            self.turn(on && self.why.is_none());
        } else if self.silent && refusal.is_some() {
            self.why = refusal;
            self.turn(false);
        }
    }

    fn turn(&mut self, silent: bool) {
        if silent != self.silent {
            self.told.tell(silent);
            self.silent = silent;
        }
    }
}

impl Feed for Player440 {
    fn read(&mut self, out: &mut Vec<f32>) {
        self.answer();
        let now = self.start.elapsed().as_micros() as u64 * u64::from(SAMPLE_RATE) / 1_000_000;
        if !self.told.paused.load(Ordering::Relaxed) {
            for n in self.at..now {
                let on = n % BURST_EVERY < BURST_EVERY / 10;
                let t = n as f32 * 440.0 / SAMPLE_RATE as f32;
                let v = f32::from(on) * 0.5 * (t.fract() * std::f32::consts::TAU).sin();
                out.extend([v, v]);
            }
        }
        self.at = now;
    }
    fn is_running(&self) -> bool {
        true
    }
    fn set_silenced(&mut self, on: bool) {
        let answer = Duration::from_millis(self.told.answer_ms.load(Ordering::Relaxed));
        self.asked = Some((Instant::now() + answer, on));
        self.answer();
    }
    fn player(&self) -> Option<Player> {
        if self.asked.is_some() {
            return None;
        }
        Some(match &self.why {
            Some(why) => Player::Refused(why.clone()),
            None if self.silent => Player::Silenced,
            None => Player::Audible,
        })
    }
    fn discord_share(&self) -> bool {
        self.told.discord.load(Ordering::Relaxed)
    }
}

impl Drop for Player440 {
    fn drop(&mut self) {
        if self.silent {
            self.told.tell(false);
        }
    }
}

async fn host() -> (Room, RoomTicket) {
    let endpoint = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
    let room = Room::host(endpoint, "host".into()).await.unwrap();
    let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
    (room, ticket)
}

async fn guest(ticket: &RoomTicket, name: &str) -> Room {
    let endpoint = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
    Room::join(endpoint, ticket, name.into()).await.unwrap()
}

/// A session that records to a WAV, and when the WAV's clock started.
async fn recorded(room: Room, name: &str) -> (Session, TempWav, Instant) {
    let wav = TempWav::new(&format!("monitor-{name}"));
    let t0 = Instant::now();
    let session = Session::start(room, Output::Wav(wav.to_path_buf()))
        .await
        .unwrap();
    (session, wav, t0)
}

fn info(kind: SourceKind) -> SourceInfo {
    SourceInfo {
        label: "player".into(),
        kind,
        remote: Default::default(),
    }
}

async fn share(session: &Session) -> Arc<Told> {
    let told = Arc::<Told>::default();
    let player = Player440 {
        told: told.clone(),
        start: Instant::now(),
        at: 0,
        silent: false,
        why: None,
        asked: None,
    };
    let running = Running::Feed(Box::new(player));
    session
        .publish_running(SHARE, info(SourceKind::Apps), running)
        .await
        .unwrap();
    told
}

async fn until(session: &Session, what: &str, done: impl Fn(&Status) -> bool) -> Status {
    let mut status = session.hear_with_room();
    let found = tokio::time::timeout(LONG, status.wait_for(|s| done(s))).await;
    match found {
        Ok(s) => s.unwrap().clone(),
        Err(_) => panic!("never {what}: {:?}", session.hear_with_room().borrow()),
    }
}

async fn until_on(session: &Session) -> u16 {
    match until(session, "on", |s| matches!(s, Status::On { .. })).await {
        Status::On { heard_ms, .. } => heard_ms,
        other => panic!("{other:?}"),
    }
}

/// A host with a silent output and one app share on stage, heard with the room.
async fn lone_sharer(name: &str) -> (Session, TempWav, Arc<Told>) {
    let (session, wav, _) = recorded(host().await.0, name).await;
    session.set_hear_with_room(true, 0);
    let told = share(&session).await;
    until_on(&session).await;
    (session, wav, told)
}

async fn until_held(room: &Room, guests: &[MemberIdx]) {
    let held = |d: &Delay| d.own_ms.is_some_and(|ms| ms >= 320);
    let all = |t: &crate::Delays| {
        guests
            .iter()
            .all(|g| t.iter().any(|(who, d)| who == g && held(d)))
    };
    tokio::time::timeout(LONG, room.delays().wait_for(|t| all(t)))
        .await
        .expect("the guests' delays never came")
        .unwrap();
}

/// When each burst starts in the recording, in seconds since `t0` from `from` on.
fn bursts(wav: &TempWav, started: Instant, t0: Instant) -> Vec<f64> {
    let left = wavcheck::read(wav).left();
    let shift = started.duration_since(t0).as_secs_f64();
    let (mut found, mut quiet) = (vec![], usize::MAX / 2);
    for (i, s) in left.iter().enumerate() {
        if s.abs() > 0.15 {
            if quiet > SAMPLE_RATE as usize / 5 {
                found.push(i as f64 / wavcheck::RATE + shift);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    found
}

/// Ears `a` after ears `b`, in ms, over the last `n` bursts of `a`.
fn after(a: &[f64], b: &[f64], n: usize) -> Vec<f64> {
    a[a.len().saturating_sub(n + 1)..a.len() - 1]
        .iter()
        .map(|a| {
            let near = b
                .iter()
                .map(|b| a - b)
                .min_by(|x, y| x.abs().total_cmp(&y.abs()));
            near.expect("no bursts") * 1_000.0
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_hears_its_share_when_its_held_guest_does() {
    let (room, ticket) = host().await;
    let (host, host_wav, t0) = recorded(room, "host").await;
    let (held, guest_wav, t1) = recorded(guest(&ticket, "held").await, "host-guest").await;
    held.set_hold(Duration::from_millis(120));
    until_held(host.room(), &[held.room().me()]).await;

    // The switch is off: the guest hears the share, and the host's output carries none of it.
    let told = share(&host).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(told.last(), None, "touched the player");
    let on_at = Instant::now();
    host.set_hear_with_room(true, 0);
    let heard = until_on(&host).await;
    let silenced = told.last().expect("never silenced");
    assert!(silenced.1);
    tokio::time::sleep(Duration::from_secs(6)).await;
    host.close().await;
    held.close().await;

    let (own, theirs) = (bursts(&host_wav, t0, t0), bursts(&guest_wav, t1, t0));
    let on_at = (on_at - t0).as_secs_f64();
    let silenced = (silenced.0 - t0).as_secs_f64();
    let apart = after(&own, &theirs, 8);
    println!(
        "on {heard} ms; the copy's first burst {:.0} ms and the silence {:.0} ms after the switch; \
         host's ears after the guest's (ms): {apart:.1?}",
        (own[0] - on_at) * 1_000.0,
        (silenced - on_at) * 1_000.0,
    );
    assert!(theirs[0] < on_at, "the guest heard nothing before");
    let before = wavcheck::read(&host_wav).left();
    let before = &before[..(on_at * wavcheck::RATE) as usize];
    assert!(
        before.iter().all(|s| *s == 0.0),
        "a copy with the switch off"
    );
    assert!(silenced - on_at > 0.3 + 0.25 - 0.02, "silenced too early");
    assert!((310..=360).contains(&heard), "{heard}");
    assert!(apart.iter().all(|ms| ms.abs() <= 30.0), "{apart:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_hears_its_share_when_the_held_guests_do() {
    let (room, ticket) = host().await;
    let host = Session::start(room, Output::None).await.unwrap();
    let (sharer, own_wav, t0) = recorded(guest(&ticket, "sharer").await, "sharer").await;
    let (a, a_wav, t1) = recorded(guest(&ticket, "a").await, "sharer-a").await;
    let (b, _b_wav, _) = recorded(guest(&ticket, "b").await, "sharer-b").await;
    for held in [&a, &b] {
        held.set_hold(Duration::from_millis(120));
    }
    until_held(sharer.room(), &[a.room().me(), b.room().me()]).await;
    sharer.set_hear_with_room(true, 0);
    share(&sharer).await;
    let heard = until_on(&sharer).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    for s in [sharer, a, b, host] {
        s.close().await;
    }
    let apart = after(&bursts(&own_wav, t0, t0), &bursts(&a_wav, t1, t0), 8);
    println!("on {heard} ms; the sharer's ears after a held guest's (ms): {apart:.1?}");
    assert!((310..=360).contains(&heard), "{heard}");
    assert!(apart.iter().all(|ms| ms.abs() <= 30.0), "{apart:?}");
}

/// Hangs the session's output until the returned end drops.
fn hang(s: &Session) -> std::sync::mpsc::Sender<()> {
    let (release, until) = std::sync::mpsc::channel();
    let sink = s.sink.borrow().clone();
    let Sink::Wav { tx, .. } = &*sink else {
        panic!("not a WAV");
    };
    let (at, cmd) = (Instant::now(), Cmd::Hang(until));
    tx.send(Arrived { at, cmd }).unwrap();
    release
}

/// What the output and the monitor did during one pause.
#[derive(Debug, Default)]
struct Watched {
    /// The latest the output can have run behind its clock.
    late: Duration,
    /// Each status that was not `On`.
    off: Vec<Status>,
}

impl Watched {
    /// Watches for `span`. `t0` is when the output's clock started.
    async fn watch(&mut self, s: &Session, t0: Instant, span: Duration) {
        let end = Instant::now() + span;
        while Instant::now() < end {
            let rendered = s.sink.borrow().rendered();
            tokio::time::sleep(Duration::from_millis(10)).await;
            // The count is from before the sleep, so a stall that ends before this task wakes
            // shows too, as when the whole process was frozen.
            let clock = Duration::from_millis(10 * rendered);
            self.late = self.late.max(t0.elapsed().saturating_sub(clock));
            let now = s.hear_with_room().borrow().clone();
            if !matches!(now, Status::On { .. }) && self.off.last() != Some(&now) {
                self.off.push(now);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_player_stays_silent_and_its_copy_comes_back() {
    // An output this late can rightly give the player back: the copy may miss `DRY_MS`, less the
    // 100 ms between two reads of its count and 50 ms for a packet, a tick and a capture poll.
    const LATE: Duration = Duration::from_millis(DRY_MS - 150);
    let (s, wav, t0) = recorded(host().await.0, "paused").await;
    // The copy's buffer then takes longer to fill than a dry copy may last.
    s.set_hear_with_room(true, 400);
    let told = share(&s).await;
    let mut resumes = vec![];
    for pause_ms in [700, 3_000] {
        let mut tries = 0;
        loop {
            until_on(&s).await;
            let moves = told.moves();
            let mut seen = Watched::default();
            seen.watch(&s, t0, Duration::from_secs(1)).await;
            told.pause(true);
            seen.watch(&s, t0, Duration::from_millis(pause_ms)).await;
            told.pause(false);
            let resumed = Instant::now();
            seen.watch(&s, t0, Duration::from_secs(3)).await;
            let touched = told.moves() - moves;
            println!("paused {pause_ms} ms: {touched} change(s) to the player, {seen:?}");
            if seen.late < LATE {
                let kept = touched == 0 && seen.off.is_empty();
                assert!(kept, "the pause touched the player: {seen:?}");
                resumes.push((pause_ms, resumed, seen.late));
                break;
            }
            // The output stalled, so this pause says nothing about the rule. Pause again.
            tries += 1;
            assert!(tries < 5, "the output stalled in each of {tries} pauses");
        }
    }
    // A file still being written can have more data than its header says.
    s.close().await;
    let heard = bursts(&wav, t0, t0);
    for (pause_ms, resumed, late) in resumes {
        let resumed = (resumed - t0).as_secs_f64();
        let back = heard.iter().find(|b| **b > resumed).map(|b| b - resumed);
        println!(
            "paused {pause_ms} ms: the copy's first burst {back:.2?} s after the player resumed"
        );
        // 600 ms of buffer, up to 500 ms to the next burst, and what the machine ran late.
        let soon = 1.3 + late.as_secs_f64();
        assert!(back.is_some_and(|s| s < soon), "{back:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_player_sounds_again_soon_after_the_copy_or_the_output_stops() {
    let (s, _wav, told) = lone_sharer("dry").await;
    // A runner that stands still can stop the output for real, and the player then comes back for
    // that and not for what the test did. Each part says nothing then, and runs again.
    const TRIES: usize = 5;
    // The sink drops the copy while the share still sends.
    let mut why = vec![];
    while why.last() != Some(&Status::Blocked(Blocked::Dry)) {
        assert!(why.len() < TRIES, "never for a dry copy: {why:?}");
        until_on(&s).await;
        s.sink.borrow().subscribe(&[]);
        let cut = Instant::now();
        let back = told.restored(LONG).await - cut;
        let moves = told.moves();
        println!("the copy was cut, and the player sounds {back:?} later");
        assert!(back < SOON, "{back:?}");
        why.push(until(&s, "off", |s| !matches!(s, Status::On { .. })).await);
        // It comes back by itself.
        told.silenced_after(moves).await;
    }

    // The output hangs, while the player plays and while it is paused.
    for paused in [false, true] {
        let mut tries = 0;
        loop {
            until_on(&s).await;
            told.pause(paused);
            tokio::time::sleep(Duration::from_secs(2)).await;
            if told.last().unwrap().1 {
                break;
            }
            told.pause(false);
            tries += 1;
            assert!(tries < TRIES, "the player came back in each of {tries}");
        }
        let release = hang(&s);
        let hung = Instant::now();
        let back = told.restored(LONG).await - hung;
        println!("the output hung (paused: {paused}), and the player sounds {back:?} later");
        assert!(back < SOON, "{back:?}");
        until(&s, "no output", |s| {
            *s == Status::Blocked(Blocked::NoOutput)
        })
        .await;
        // The output runs again, and the copy and the silence come back by themselves.
        let moves = told.moves();
        told.pause(false);
        let released = Instant::now();
        drop(release);
        let silent = told.silenced_after(moves).await - released;
        println!("the output ran again, and the player is silent {silent:?} later");
        until_on(&s).await;
    }

    // An output that plays nothing.
    s.set_output(Output::None).await.unwrap();
    told.restored(SOON).await;
    until(&s, "no output", |s| {
        *s == Status::Blocked(Blocked::NoOutput)
    })
    .await;
    s.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_output_leaves_the_player_silent_while_a_long_buffer_fills() {
    let (s, _wav, _) = recorded(host().await.0, "switched").await;
    s.set_hear_with_room(true, 400);
    let told = share(&s).await;
    until_on(&s).await;
    let next = TempWav::new("monitor-switched-to");
    s.set_output(Output::Wav(next.to_path_buf())).await.unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(sounded(&s.sink.borrow()) > 0, "no copy on the new output");
    assert_eq!(told.moves(), 1, "the new output touched the player");
    s.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_quick_off_and_on_still_waits_for_the_new_copy() {
    let (s, _wav, told) = lone_sharer("quick").await;
    // The count is read every 100 ms, and the old copy's shows until the next read, so the switch
    // goes off at a different moment of it each time.
    for n in 0..8 {
        tokio::time::sleep(Duration::from_millis(500 + 15 * n)).await;
        let old = sounded(&s.sink.borrow());
        s.set_hear_with_room(false, 0);
        // On again as soon as the player is back, while the old copy's count still shows. The
        // share's thread may take any time to give it back, so no fixed wait stands in for it.
        told.restored(LONG).await;
        let moves = told.moves();
        // The latest moment the copy was seen not to sound. It is the switch itself when the
        // copy comes back so fast that its player is kept and never stops sounding. When a new
        // player takes over, the count falls, and it is the last read that showed the old count
        // or none. A read that wakes late only makes this earlier, so a slow runner cannot fail
        // the bound below, and an early silence cannot pass it.
        let mut quiet_at = Instant::now();
        let (mut new_copy, mut read_at) = (false, quiet_at);
        s.set_hear_with_room(true, 0);
        let silenced = async {
            while told.moves() == moves {
                let now = Instant::now();
                let count = sounded(&s.sink.borrow());
                if !new_copy && count < old {
                    (new_copy, quiet_at) = (true, read_at);
                }
                if new_copy && count == 0 {
                    quiet_at = now;
                }
                read_at = now;
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(LONG, silenced).await.unwrap();
        let (at, silent) = told.last().unwrap();
        let after = at.saturating_duration_since(quiet_at);
        let which = if new_copy { "a new" } else { "the same" };
        println!("the player is silent {after:?} after {which} copy was last seen not to sound");
        assert!(silent);
        assert!(after >= Duration::from_millis(SETTLE_MS), "{after:?}");
    }
    s.close().await;
}

#[test]
fn an_output_that_changes_at_any_moment_never_blocks_the_monitor() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let (s, _wav, _told) = rt.block_on(lone_sharer("switches"));
    let until = Instant::now() + Duration::from_secs(3);
    let (done, all_done) = std::sync::mpsc::channel();
    for _ in 0..4 {
        let (sink, same, done) = (s.sink.clone(), s.sink.borrow().clone(), done.clone());
        std::thread::spawn(move || {
            while Instant::now() < until {
                sink.send_replace(same.clone());
            }
            let _ = done.send(());
        });
    }
    for _ in 0..4 {
        if all_done.recv_timeout(LONG).is_err() {
            // Dropping either would wait for the blocked threads.
            std::mem::forget(s);
            rt.shutdown_background();
            panic!("the sink's watch is blocked");
        }
    }
    rt.block_on(s.close());
}

/// The longest time between two of `arrived` that overlaps `from..to`.
fn longest_gap(arrived: &[Instant], from: Instant, to: Instant) -> Duration {
    let gaps = arrived.windows(2).filter(|w| w[1] > from && w[0] < to);
    gaps.map(|w| w[1] - w[0]).max().expect("no packets")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_room_hears_the_share_while_the_audio_server_is_slow() {
    let (room, ticket) = host().await;
    let (s, _wav, _) = recorded(room, "slow").await;
    let listener = Arc::new(guest(&ticket, "listener").await);
    let told = share(&s).await;
    listener.subscribe(vec![StreamKey {
        member: s.room().me(),
        source: SHARE,
    }]);
    let arrived = Arc::new(Mutex::new(vec![]));
    let hearing = tokio::spawn({
        let (listener, arrived) = (listener.clone(), arrived.clone());
        async move {
            while listener.recv_audio().await.is_some() {
                arrived.lock().unwrap().push(Instant::now());
            }
        }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    const ANSWER: Duration = Duration::from_millis(1_500);
    told.answer_ms.store(1_500, Ordering::Relaxed);
    let mut gaps = vec![];
    for on in [true, false] {
        s.set_hear_with_room(on, 0);
        let silent = async {
            while told.last().is_none_or(|(_, last)| last != on) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(LONG, silent).await.unwrap();
        let (answered, _) = told.last().unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let arrived = arrived.lock().unwrap();
        gaps.push(longest_gap(&arrived, answered - ANSWER, answered));
    }
    println!(
        "longest gap at the guest while a silence, then a restore, took {ANSWER:?}: {gaps:.1?}"
    );
    hearing.abort();
    s.close().await;
    // A share's thread that waits for the answer leaves a gap of the whole 1.5 s. A thread on a
    // busy CI runner can wake 160 ms late, so the bound is half the answer: room for several late
    // wakes, and far under the gap it must catch.
    assert!(gaps.iter().all(|g| *g < ANSWER / 2), "{gaps:?}");
}

/// A capture whose audio server answers nothing, as the capture reports it once the time is up.
struct Deaf {
    asked: Vec<bool>,
    player: Player,
}

impl Feed for Deaf {
    fn read(&mut self, _: &mut Vec<f32>) {}
    fn is_running(&self) -> bool {
        true
    }
    fn set_silenced(&mut self, on: bool) {
        self.asked.push(on);
        self.player = if on {
            Player::Refused("no answer".into())
        } else {
            Player::Silenced
        };
    }
    fn player(&self) -> Option<Player> {
        Some(self.player.clone())
    }
}

#[test]
fn a_silence_or_a_restore_that_fails_waits_before_it_is_tried_again() {
    let desk = Desk::open(&Desks::default(), SHARE);
    let ask = |silence| {
        Some(OwnCopy {
            source: SHARE,
            frames: frames(200),
            run: desk.run,
            silence,
        })
    };
    let (copy, asked) = watch::channel(ask(true));
    let (_sink, sink) = watch::channel(Arc::new(Sink::None));
    let back = LoopBack::new(desk.clone(), asked, sink);
    let mut feed = Deaf {
        asked: vec![],
        player: Player::Audible,
    };
    let poll = |feed: &mut Deaf, ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            back.serve(Some(feed));
            std::thread::sleep(Duration::from_millis(10));
        }
        std::mem::take(&mut feed.asked)
    };
    assert_eq!(poll(&mut feed, 200), [true]);
    assert_eq!(desk.player(), Player::Refused("no answer".into()));
    // A failed silence does not hold the restore up.
    copy.send_replace(ask(false));
    assert_eq!(poll(&mut feed, 500), [false]);
    assert_eq!(poll(&mut feed, 1_000), [false], "once a second");
    // The player is back, and the next silence fails too, twice within the second.
    for want in [&[true][..], &[]] {
        feed.player = Player::Audible;
        copy.send_replace(ask(true));
        assert_eq!(poll(&mut feed, 200), want);
    }
}

/// A host that lies about whose audio it sends cannot feed the copy's player.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn audio_from_the_network_never_reaches_the_copy() {
    let fake = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
    let ticket = RoomTicket {
        addr: fake.addr(),
        invite: InviteToken([1; 16]),
    };
    let fake_host = tokio::spawn(async move {
        let conn = fake.accept().await.unwrap().await.unwrap();
        let (mut send, recv) = conn.accept_bi().await.unwrap();
        let mut state = RoomState::default();
        let mut add = |id, name: &str| {
            join(&mut state, PeerId(id), name.into(), PeerAddr::default()).unwrap()
        };
        add([0; 32], "host");
        let you = add(*conn.remote_id().as_bytes(), "ann");
        let welcome = HostMsg::Welcome { you, state };
        send.write_all(&encode_frame(&welcome)).await.unwrap();
        (fake, conn, send, recv)
    });
    let room = guest(&ticket, "ann").await;
    let (_fake, conn, _send, _recv) = fake_host.await.unwrap();
    let (s, _wav, _) = recorded(room, "liar").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let real = StreamKey {
        member: MemberIdx(0),
        source: SHARE,
    };
    // As `follow` subscribes the sink while the copy runs.
    s.sink.borrow().subscribe(&[KEY, real]);
    let mut sender = mosh_audio::send::Sender::new(0);
    for hold_ms in [0, 50] {
        s.set_hold(Duration::from_millis(hold_ms));
        for _ in 0..30 {
            sender.push(&[0.1; 2 * FRAME_SAMPLES], |seq, payload| {
                for StreamKey { member, source } in [KEY, real] {
                    let header = AudioHeader {
                        member,
                        source,
                        seq,
                    };
                    let mut datagram = vec![];
                    encode_datagram(&header, payload, &mut datagram).unwrap();
                    conn.send_datagram(datagram.into()).unwrap();
                }
            });
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let heard: Vec<_> = s.sink.borrow().streams().iter().map(|(k, _)| *k).collect();
    assert_eq!(heard, [real]);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_player_sounds_again_when_the_share_ends() {
    let soon = Duration::from_millis(500);
    // The switch goes off.
    let (s, _wav, told) = lone_sharer("ends").await;
    s.set_hear_with_room(false, 0);
    told.restored(soon).await;
    until(&s, "idle", |s| *s == Status::Idle).await;

    // Another stream takes the stage, and gives it back.
    s.set_hear_with_room(true, 0);
    until_on(&s).await;
    let tone = SourceInput::Tone { hz: 330.0 };
    s.publish(SourceId(2), info(SourceKind::System), tone)
        .await
        .unwrap();
    let take = |source| {
        let member = s.room().me();
        s.room()
            .intent(Intent::TakeStage(StreamKey { member, source }))
    };
    take(SourceId(2));
    told.restored(soon).await;
    until(&s, "not an app", |s| {
        *s == Status::Blocked(Blocked::NotAnApp)
    })
    .await;
    take(SHARE);
    until_on(&s).await;

    // Unpublished, then closed.
    s.unpublish(SHARE).await.unwrap();
    assert!(!told.last().unwrap().1, "unpublished and still silent");
    until(&s, "off", |s| !matches!(s, Status::On { .. })).await;
    let told = share(&s).await;
    take(SHARE);
    until_on(&s).await;
    s.close().await;
    assert!(!told.last().unwrap().1, "closed and still silent");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refusal_gives_the_player_back_and_says_why() {
    let (s, _wav, told) = lone_sharer("refused").await;
    told.refuses.store(true, Ordering::Relaxed);
    told.restored(SOON).await;
    let refused = Status::Blocked(Blocked::Refused("it cannot be moved".into()));
    until(&s, "refused", |s| *s == refused).await;
    s.set_hear_with_room(false, 0);
    until(&s, "idle", |s| *s == Status::Idle).await;
    s.set_hear_with_room(true, 0);
    until(&s, "refused", |s| *s == refused).await;
    assert!(!told.last().unwrap().1);
    s.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_comes_back_by_itself_when_a_discord_share_ends() {
    let (s, _wav, told) = lone_sharer("discord").await;
    let blocked = Status::Blocked(Blocked::Refused(Refusal::DiscordShare));
    let began = Instant::now();
    told.discord.store(true, Ordering::Relaxed);
    let back = told.restored(LONG).await - began;
    assert!(back < SOON, "{back:?}");
    until(&s, "blocked", |s| *s == blocked).await;
    let mut copy = s.copy.clone();
    let stopped = tokio::time::timeout(LONG, copy.wait_for(Option::is_none)).await;
    stopped.expect("the copy plays on").unwrap();
    let moves = told.moves();

    // Neither time, nor a gap, nor the switch starts a copy while the share is on.
    tokio::time::sleep(Duration::from_millis(DISCORD_GONE_MS + 1_000)).await;
    told.discord.store(false, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(1)).await;
    told.discord.store(true, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(1)).await;
    s.set_hear_with_room(false, 0);
    until(&s, "idle", |s| *s == Status::Idle).await;
    s.set_hear_with_room(true, 0);
    until(&s, "blocked", |s| *s == blocked).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!copy.has_changed().unwrap(), "a copy started");
    assert_eq!(told.moves(), moves, "the player was touched");

    let ended = Instant::now();
    told.discord.store(false, Ordering::Relaxed);
    let started = tokio::time::timeout(LONG, copy.wait_for(Option::is_some)).await;
    started.expect("the copy never came back").unwrap();
    let started = ended.elapsed();
    let silent = told.silenced_after(moves).await - ended;
    println!(
        "the player sounds {back:.0?} after a Discord share starts; the copy starts {started:.0?} \
         and the player is silent {silent:.0?} after it ends"
    );
    // The monitor last saw the share a tick before it ended, or 760 ms before on a slow runner.
    assert!(
        silent > Duration::from_millis(DISCORD_GONE_MS - 1_000),
        "{silent:?}"
    );
    assert!(
        started < Duration::from_millis(DISCORD_GONE_MS + 3_000),
        "{started:?}"
    );
    until_on(&s).await;
    s.close().await;
}

/// The host hands the room over: the share and its copy play on. Then the room ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_host_keeps_the_copy_and_a_room_that_ends_restores_the_player() {
    let (room, ticket) = host().await;
    let first = Session::start(room, Output::None).await.unwrap();
    let (sharer, _wav, _) = recorded(guest(&ticket, "sharer").await, "moved").await;
    let last = Session::start(guest(&ticket, "last").await, Output::None)
        .await
        .unwrap();
    first.room().intent(Intent::SetHeir(Some(last.room().me())));
    sharer.set_hear_with_room(true, 0);
    let told = share(&sharer).await;
    let before = until_on(&sharer).await;
    first.close().await;
    let hosts = |s: &RoomState| s.host == last.room().me();
    tokio::time::timeout(LONG, sharer.room().state().wait_for(hosts))
        .await
        .expect("no new host")
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let now = until_on(&sharer).await;
    let moves = told.moves();
    println!(
        "heard {before} ms before the new host and {now} ms after, {moves} change(s) to the player"
    );
    assert_eq!(moves, 1, "a host change touched the player");

    last.room().end_on_leave(true);
    last.close().await;
    told.restored(Duration::from_secs(5)).await;
    sharer.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sharing_guest_reports_the_same_own_delay_with_and_without_the_copy() {
    let (room, ticket) = host().await;
    let host = Session::start(room, Output::None).await.unwrap();
    let (s, _wav, _) = recorded(guest(&ticket, "sharer").await, "own").await;
    share(&s).await;
    let own = || s.sink.borrow().own_delay_ms(200, Duration::ZERO);
    let off = own();
    s.set_hear_with_room(true, 0);
    until_on(&s).await;
    // The copy is now on its way to a target 400 ms further, so its fill is far under it.
    s.set_hear_with_room(true, 400);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let copy = s.sink.borrow().streams();
    let error = copy.iter().find(|(k, _)| *k == KEY).unwrap().1.error_ms;
    println!(
        "own delay {off:?} off and {:?} on, the copy {error:.0} ms off its target",
        own()
    );
    assert!(error < -300.0, "{error}");
    assert_eq!(own(), off);
    assert!(s.stats().streams.is_empty(), "the copy shows as a stream");
    s.close().await;
    host.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_bars_read_the_copy_while_it_sounds() {
    let (s, _wav, _) = recorded(host().await.0, "bars").await;
    s.measure_stage(true);
    s.listen(Listen::Stage);
    let tone = SourceInput::Tone { hz: 440.0 };
    s.publish(SHARE, info(SourceKind::Apps), tone)
        .await
        .unwrap();
    let key = StreamKey {
        member: s.room().me(),
        source: SHARE,
    };
    let peak = |bands: [f32; mosh_audio::levels::BANDS]| bands.into_iter().fold(0.0, f32::max);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!s.sink_plays(key));
    assert_eq!(peak(s.sink.borrow().levels()[0].bands), 0.0);
    assert!(peak(s.stage_levels().bands) > 0.1, "the tap");
    s.set_hear_with_room(true, 0);
    until_on(&s).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(s.sink_plays(key));
    // With the tap's own reading gone, what shows is the copy's.
    s.own_stage.add(&Default::default(), &mut 0);
    assert!(peak(s.sink.borrow().levels()[0].bands) > 0.1);
    assert!(peak(s.seat_levels()[0].1) > 0.1 && peak(s.stage_levels().bands) > 0.1);
    s.close().await;
}

/// What the host's table says each of `who` adds to the way out, once `ready`.
async fn own_delays(host: &Session, who: &[&Session], ready: impl Fn(&[u16]) -> bool) -> Vec<u16> {
    let own = |t: &crate::Delays| -> Option<Vec<u16>> {
        who.iter()
            .map(|s| {
                let me = s.room().me();
                t.iter().find(|(m, _)| *m == me)?.1.own_ms
            })
            .collect()
    };
    let mut table = host.room().delays();
    let found = tokio::time::timeout(LONG, table.wait_for(|t| own(t).is_some_and(|o| ready(&o))));
    let Ok(t) = found.await else {
        panic!(
            "the figures never came: {:?}",
            host.room().delays().borrow()
        );
    };
    own(&t.unwrap()).unwrap()
}

/// Waits for 3 s with every stream that `who` hears within 10 ms of its target at both ends, and
/// returns when they ended. A thread that wakes late as a stream starts, or runs a buffer dry,
/// leaves the stream off its target, and the sink then slews it back at 5 ms a second.
async fn settled(who: &[&Session]) -> Instant {
    let on_target = || {
        who.iter().all(|s| {
            let streams = s.sink.borrow().streams();
            let near = |s: &StreamStats| s.blocks > 0 && s.error_ms.abs() <= 10.0;
            !streams.is_empty() && streams.iter().all(|(_, s)| near(s))
        })
    };
    let held = async {
        loop {
            if on_target() {
                tokio::time::sleep(Duration::from_secs(3)).await;
                if on_target() {
                    return Instant::now();
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(6 * LONG, held)
        .await
        .expect("the streams never settled")
}

/// Ears `a` after ears `b`, in ms, over the 3 s before `end`, which is in seconds as they are.
fn apart(a: &[f64], b: &[f64], end: f64) -> f64 {
    let a: Vec<f64> = a
        .iter()
        .copied()
        .filter(|a| (end - 3.0..end).contains(a))
        .collect();
    let apart = after(&a, b, a.len());
    apart.iter().sum::<f64>() / apart.len() as f64
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lone_sharer_hears_itself_at_its_own_buffer_and_no_earlier() {
    let (s, _wav, _) = recorded(host().await.0, "alone").await;
    s.set_buffer(Buffer::Smooth);
    s.set_hear_with_room(true, 50);
    share(&s).await;
    until_on(&s).await;
    let on = |heard_ms, at_floor| Status::On { heard_ms, at_floor };
    until(&s, "50 ms later", |now| *now == on(400, false)).await;
    s.set_hear_with_room(true, -100);
    until(&s, "at the floor", |now| *now == on(350, true)).await;
    s.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_listener_hears_the_stage_as_late_as_its_buffer_and_nudge_ask() {
    let (room, ticket) = host().await;
    let host = Session::start(room, Output::None).await.unwrap();
    let (plain, plain_wav, t0) = recorded(guest(&ticket, "plain").await, "plain").await;
    let (smooth, smooth_wav, t1) = recorded(guest(&ticket, "smooth").await, "smooth").await;
    let (later, later_wav, t2) = recorded(guest(&ticket, "later").await, "later").await;
    let (floor, floor_wav, t3) = recorded(guest(&ticket, "floor").await, "floor").await;
    smooth.set_buffer(Buffer::Smooth);
    later.set_hear_with_room(false, 200);
    // On, but it shares nothing, so it listens like the others.
    floor.set_hear_with_room(true, -100);
    share(&host).await;
    let all = [&plain, &smooth, &later, &floor];
    let end = (settled(&all).await - t0).as_secs_f64();
    let own = own_delays(&host, &all, |o| o[1] > 300).await;

    // A new output starts the stream again, at the chosen buffer.
    let again = TempWav::new("monitor-smooth-again");
    let t4 = Instant::now();
    smooth
        .set_output(Output::Wav(again.to_path_buf()))
        .await
        .unwrap();
    // And a stream that sounds slews: 80 ms at 5 ms a second.
    plain.set_buffer(Buffer::Low);
    let moved_end = (settled(&all).await - t0).as_secs_f64();
    let moved = own_delays(&host, &all, |o| o[0] < 160).await;
    // A file still being written can have more data than its header says.
    for s in [smooth, plain, later, floor, host] {
        s.close().await;
    }

    let base = bursts(&plain_wav, t0, t0);
    let ears = [(&smooth_wav, t1), (&later_wav, t2), (&floor_wav, t3)]
        .map(|(wav, started)| apart(&bursts(wav, started, t0), &base, end));
    println!(
        "own delay (ms): balanced {}, smooth {}, nudged +200 {}, nudged -100 {}; \
         ears after balanced (ms): smooth {:.0}, +200 {:.0}, -100 {:.0}",
        own[0], own[1], own[2], own[3], ears[0], ears[1], ears[2]
    );
    let more = |i: usize| i32::from(own[i]) - i32::from(own[0]);
    for (i, want) in [(1, 150), (2, 200), (3, 0)] {
        assert!((more(i) - want).abs() <= 45, "own {own:?}");
        assert!((ears[i - 1] - f64::from(want)).abs() <= 45.0, "{ears:?}");
    }

    let base = bursts(&floor_wav, t3, t0);
    let again = apart(&bursts(&again, t4, t0), &base, moved_end);
    let low = apart(&bursts(&plain_wav, t0, t0), &base, moved_end);
    println!(
        "smooth on a new output {again:.0} ms after balanced; balanced moved to low {low:.0} ms, \
         own delay {} ms",
        moved[0]
    );
    assert!((again - 150.0).abs() <= 45.0, "{again}");
    assert!((low + 80.0).abs() <= 45.0, "{low}");
}

#[test]
fn the_nudge_counts_only_for_a_member_that_hears_the_stage() {
    let key = |member, source| StreamKey {
        member: MemberIdx(member),
        source: SourceId(source),
    };
    let (on_stage, solo) = (key(1, 0), key(2, 0));
    let seated = |k| k == on_stage;
    assert!(hears_stage(&[], seated), "nothing plays yet");
    assert!(hears_stage(&[KEY], seated), "only my own copy plays");
    assert!(hears_stage(&[on_stage], seated));
    assert!(hears_stage(&[solo, on_stage], seated));
    assert!(!hears_stage(&[solo], seated), "a stream off stage alone");
    assert!(!hears_stage(&[KEY, solo], seated));
}
