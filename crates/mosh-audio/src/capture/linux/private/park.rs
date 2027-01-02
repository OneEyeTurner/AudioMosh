//! Parking against a private PipeWire with a WirePlumber of its own, which knows two null sinks
//! and no device. No sound can leave it, and the routes WirePlumber saves are in the test's own
//! directory. The rig runs the `wireplumber` on the `PATH`, 0.4 or 0.5. Without it or dbus-daemon
//! each test says so and is skipped.

use super::super::live::{assert_no_foreign_capture, tone, tone_wav};
use super::super::{Sink, snapshot};
use super::*;
use crate::capture::{Route, Silence};
use crate::playback::{Playback, PlaybackHandle};
use crate::send::Sender;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::monitor::Refusal;
use std::sync::Arc;

/// What follows [`CONF`]'s list of modules: two more that WirePlumber needs, and two sinks. `speakers` is the default.
/// `headset` has no priority, as most virtual sinks have none.
const WITH_SINKS: &str = "
        { name = libpipewire-module-spa-node-factory }
        { name = libpipewire-module-client-device }
    ]
    context.objects = [
        { factory = adapter args = {
            factory.name = support.null-audio-sink node.name = speakers
            media.class = Audio/Sink audio.position = [ FL FR ] priority.session = 1000
        } }
        { factory = adapter args = {
            factory.name = support.null-audio-sink node.name = headset
            media.class = Audio/Sink audio.position = [ FL FR ]
        } }
    ]";

/// WirePlumber 0.4 without its device monitors.
const NO_DEVICES: &str = "
    load_module(\"metadata\")
    default_access.enable()
    device_defaults.enable()
    stream_defaults.enable()
    load_script(\"intended-roles.lua\")
    load_script(\"suspend-node.lua\")";

/// The same for WirePlumber 0.5.
const NO_DEVICES_05: &str = "
    wireplumber.profiles = { main = {
        hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled
    } }";

const APP: &str = "mosh-test-park";
const HZ: f32 = 440.0;

struct Rig {
    children: Vec<Child>,
    daemon: Daemon,
}

impl Drop for Rig {
    fn drop(&mut self) {
        for c in &mut self.children {
            stop(c);
        }
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn start(program: &str, args: &[&str]) -> Child {
    Command::new(program)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("{program}: {e}"))
}

fn output(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().expect(program);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `None` in the test process, and in the child when the rig cannot run.
fn rig(test: &str) -> Option<Rig> {
    for program in ["wireplumber", "dbus-daemon"] {
        if Command::new(program).arg("--version").output().is_err() {
            eprintln!("SKIPPED {test}: {program} is not installed");
            return None;
        }
    }
    let dir = private_dir(&format!("park::{test}"))?;
    let lua = dir.join("wireplumber/main.lua.d");
    let bluetooth = dir.join("wireplumber/bluetooth.lua.d");
    let conf = dir.join("wireplumber/wireplumber.conf.d");
    for (dir, file, text) in [
        (lua, "90-enable-all.lua", NO_DEVICES),
        (bluetooth, "90-enable-all.lua", ""),
        (conf, "50-no-devices.conf", NO_DEVICES_05),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), text).unwrap();
    }
    let address = format!("--address=unix:path={}/bus", dir.display());
    let daemon = daemon(dir, &format!("{}{WITH_SINKS}", CONF.trim_end_matches(']')));
    let mut rig = Rig {
        children: vec![],
        daemon,
    };
    let bus = ["--session", "--nofork", &address];
    rig.children.push(start("dbus-daemon", &bus));
    until("dbus-daemon listens", || {
        UnixStream::connect(rig.daemon.dir.join("bus")).is_ok()
    });
    rig.children.push(start("wireplumber", &[]));
    until("speakers is the default output", || {
        default_sink().contains("\"speakers\"")
    });
    let mut sinks: Vec<_> = snapshot().unwrap().sinks.into_values().collect();
    sinks.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = sinks.iter().map(|s: &Sink| s.name.as_str()).collect();
    assert_eq!(names, ["headset", "speakers"], "the rig has other outputs");
    assert_no_foreign_capture();
    Some(rig)
}

fn default_sink() -> String {
    output("pw-metadata", &["0", "default.audio.sink"])
}

/// Plays the tone as `app` through a stream node named `node`, under one media role for all, so
/// WirePlumber files every player's route under one key.
fn play(app: &str, node: &str, hz: f32, more: &str) -> Child {
    let wav = tone_wav(node, hz);
    let props = format!(
        "{{ application.name = \"{app}\" node.name = \"{node}\" media.role = \"shared\" {more} }}"
    );
    start("pw-play", &["-P", &props, wav.to_str().unwrap()])
}

/// The outputs `node` is linked to.
fn plays_on(node: &str) -> Vec<String> {
    let links = output("pw-link", &["-l"]);
    let from = format!("{node}:output_FL");
    links
        .lines()
        .skip_while(|l| *l != from)
        .skip(1)
        .map_while(|l| l.trim_start().strip_prefix("|-> "))
        .filter_map(|l| l.strip_suffix(":playback_FL"))
        .map(str::to_owned)
        .collect()
}

fn until_on(node: &str, sink: &str) {
    until(&format!("{node} plays on {sink}"), || {
        plays_on(node).iter().any(|s| s.starts_with(sink))
    });
}

fn share() -> Capture {
    open(CaptureTarget::Apps(vec![AppMatch::Name(APP.into())])).unwrap()
}

/// A recorder on the speakers, read as its file grows.
struct Speakers {
    recorder: Child,
    file: PathBuf,
}

impl Speakers {
    fn new(rig: &Rig) -> Self {
        let file = rig.daemon.dir.join("speakers.wav");
        let recorder = start(
            "pw-record",
            &[
                "--target",
                "speakers",
                "-P",
                "{ stream.capture.sink = true node.name = recorder node.dont-reconnect = true }",
                "--format",
                "f32",
                "--rate",
                "48000",
                "--channels",
                "1",
                file.to_str().unwrap(),
            ],
        );
        let speakers = Speakers { recorder, file };
        until("the recorder runs", || speakers.len() > 48_000);
        speakers
    }

    fn len(&self) -> u64 {
        std::fs::metadata(&self.file).map_or(0, |m| m.len())
    }

    /// The samples recorded since the file had `len` bytes.
    fn since(&self, len: u64) -> Vec<f32> {
        // The header and every sample are whole words.
        let bytes = std::fs::read(&self.file).unwrap();
        bytes[len as usize & !3..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }

    /// The next second.
    fn listen(&self) -> Vec<f32> {
        let len = self.len();
        std::thread::sleep(Duration::from_secs(1));
        self.since(len)
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        stop(&mut self.recorder);
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, x| x.abs().max(m))
}

fn db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-9).log10()
}

/// The left channel of what the capture delivers over `time`, from now on.
fn hear(cap: &mut Capture, time: Duration) -> Vec<f32> {
    cap.read(&mut Vec::new());
    let mut all = vec![];
    let end = Instant::now() + time;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
        cap.read(&mut all);
    }
    all.into_iter().step_by(2).collect()
}

/// What a move cost the capture over the second after it: the longest silence, and how much audio
/// never came, both in ms. The second is known to a buffer or two (21 ms each).
fn cost(cap: &mut Capture, change: impl FnOnce(&Capture)) -> (f32, f32) {
    cap.read(&mut Vec::new());
    let start = Instant::now();
    change(cap);
    let mut all = vec![];
    while start.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(5));
        cap.read(&mut all);
    }
    let elapsed = start.elapsed().as_secs_f32() * 1000.0;
    let frames: Vec<f32> = all.iter().step_by(2).copied().collect();
    let silences = frames.split(|x| x.abs() > 1e-3).map(<[f32]>::len);
    (
        silences.max().unwrap_or(0) as f32 / 48.0,
        elapsed - frames.len() as f32 / 48.0,
    )
}

/// Asks for a silence or a restore and waits for the answer.
fn silence(cap: &Capture, on: bool) -> Result<(), Refusal> {
    cap.set_silenced(on);
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        match cap.silence() {
            Silence::Pending => assert!(Instant::now() < end, "no answer"),
            Silence::On(_) if on => return Ok(()),
            Silence::Off(None) if !on => return Ok(()),
            Silence::Off(Some(why)) => return Err(why),
            other => panic!("asked for {on}, got {other:?}"),
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn refused(result: Result<(), Refusal>) -> String {
    result.expect_err("not refused").to_string()
}

/// The level of the tone at the speakers and in the capture, in dB, over the same second.
fn levels(speakers: &Speakers, cap: &mut Capture) -> (f32, f32) {
    std::thread::sleep(Duration::from_millis(500));
    let len = speakers.len();
    let heard = hear(cap, Duration::from_secs(1));
    (db(tone(&speakers.since(len), HZ)), db(tone(&heard, HZ)))
}

#[test]
#[ignore]
fn silences_the_speakers_and_keeps_the_capture() {
    let Some(mut rig) = rig("silences_the_speakers_and_keeps_the_capture") else {
        return;
    };
    let speakers = Speakers::new(&rig);
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let mut cap = share();
    let (dry, full) = levels(&speakers, &mut cap);
    for round in 0..2 {
        let on = cost(&mut cap, |cap| silence(cap, true).unwrap());
        silence(&cap, true).unwrap();
        let len = speakers.len();
        let (_, parked) = levels(&speakers, &mut cap);
        let left = peak(&speakers.since(len));
        let Silence::On(streams) = cap.silence() else {
            panic!("not silenced");
        };
        assert_eq!(streams.len(), 1, "{streams:?}");
        let off = cost(&mut cap, |cap| silence(cap, false).unwrap());
        silence(&cap, false).unwrap();
        until_on("player", "speakers");
        let (back, heard) = levels(&speakers, &mut cap);
        println!(
            "round {round}: speakers {dry:.1} dB, parked peak {left}, restored {back:.1} dB; \
             capture {full:.2} dB, parked {parked:.2} dB, restored {heard:.2} dB; capture lost \
             (silent, missing ms) {on:.0?} on, {off:.0?} off"
        );
        assert!(dry > -7.0 && (back - dry).abs() < 1.0);
        assert_eq!(left, 0.0, "the player still sounds at the speakers");
        assert!((parked - full).abs() < 1.0 && (heard - full).abs() < 1.0);
    }
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    drop(cap);
    until_on("player", "speakers");
    let back = db(tone(&speakers.listen(), HZ));
    println!("capture dropped while parked: speakers {back:.1} dB");
    assert!((back - dry).abs() < 1.0);
    assert!(!output("pw-cli", &["ls", "Node"]).contains("audiomosh-park"));
}

#[test]
#[ignore]
fn a_new_stream_starts_silent_and_another_app_of_its_role_stays_audible() {
    let Some(mut rig) = rig("a_new_stream_starts_silent_and_another_app_of_its_role_stays_audible")
    else {
        return;
    };
    let speakers = Speakers::new(&rig);
    rig.children.push(play(APP, "first", HZ, ""));
    until_on("first", "speakers");
    let mut cap = share();
    silence(&cap, true).unwrap();
    until_on("first", "audiomosh-park");
    std::thread::sleep(Duration::from_millis(500));
    let len = speakers.len();
    let songs = [("second", 500.0), ("third", 600.0), ("fourth", 700.0)];
    for (song, hz) in songs {
        rig.children.push(play(APP, song, hz, ""));
        until_on(song, "audiomosh-park");
    }
    std::thread::sleep(Duration::from_secs(1));
    let dry = peak(&speakers.since(len));
    let heard = hear(&mut cap, Duration::from_secs(1));
    let heard = songs.map(|(_, hz)| db(tone(&heard, hz)));
    rig.children
        .push(play("mosh-test-other", "other", 660.0, ""));
    until_on("other", "speakers");
    std::thread::sleep(Duration::from_millis(500));
    let other = db(tone(&speakers.listen(), 660.0));
    println!(
        "three new streams: peak {dry} at the speakers, {heard:.1?} dB in the capture; \
         another app of the same role: {other:.1} dB at the speakers"
    );
    assert_eq!(dry, 0.0, "a new stream sounded at the speakers");
    assert!(heard.iter().all(|h| *h > -7.0));
    assert!(other > -7.0);
}

/// The user sent the player to the headset with a desktop mixer. WirePlumber then remembers that
/// for the player's next streams, and parking must not make it forget.
#[test]
#[ignore]
fn a_stream_the_user_routed_goes_back_there() {
    let Some(mut rig) = rig("a_stream_the_user_routed_goes_back_there") else {
        return;
    };
    let mut first = play(APP, "first", HZ, "");
    until_on("first", "speakers");
    let g = snapshot().unwrap();
    let node = g.apps()[0].node.to_string();
    let headset = g.sinks.values().find(|s| s.name == "headset").unwrap();
    let serial = headset.serial.clone().unwrap();
    // As pipewire-pulse writes it for a desktop mixer.
    output("pw-metadata", &[&node, "target.object", &serial, "Spa:Id"]);
    until_on("first", "headset");
    let cap = share();
    let again = |cap: &Capture, next: &str, what: &str, last: &mut Child| {
        silence(cap, true).unwrap();
        until_on(what, "audiomosh-park");
        // A song that starts while parked.
        *last = {
            let new = play(APP, next, HZ, "");
            until_on(next, "audiomosh-park");
            stop(last);
            new
        };
        std::thread::sleep(Duration::from_millis(500));
        silence(cap, false).unwrap();
        until_on(next, "headset");
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(plays_on(next), ["headset"]);
    };
    again(&cap, "second", "first", &mut first);
    again(&cap, "third", "second", &mut first);
    drop(cap);
    // AudioMosh crashes: the player's next song still starts on the headset.
    let mut holder = holder();
    until_on("third", "audiomosh-park");
    std::thread::sleep(Duration::from_millis(500));
    stop(&mut holder);
    until("the killed capture's sink is gone", || {
        !plays_on("third").iter().any(|s| s.starts_with("audiomosh"))
    });
    until("another output plays it", || !plays_on("third").is_empty());
    println!(
        "killed while parked: third plays on {:?}",
        plays_on("third")
    );
    stop(&mut first);
    rig.children.push(play(APP, "fourth", HZ, ""));
    until_on("fourth", "headset");
    println!("every stream came back to the headset, and the next one starts there");
}

const HOLDS: &str = "MOSH_TEST_HOLDS_PARK";
const KILLED: &str = "a_killed_capture_gives_the_player_back";

/// Another process that silences the player until it is killed.
fn holder() -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(only(&format!("park::{KILLED}")))
        .env(HOLDS, "1")
        .spawn()
        .unwrap()
}

#[test]
#[ignore]
fn a_killed_capture_gives_the_player_back() {
    if std::env::var_os(HOLDS).is_some() {
        let cap = share();
        silence(&cap, true).unwrap();
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    let Some(mut rig) = rig(KILLED) else {
        return;
    };
    let speakers = Speakers::new(&rig);
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let mut holder = holder();
    until_on("player", "audiomosh-park");
    std::thread::sleep(Duration::from_millis(500));
    let silent = peak(&speakers.listen());
    let len = speakers.len();
    let killed = Instant::now();
    stop(&mut holder); // SIGKILL
    while peak(&speakers.since(len)) < 0.1 {
        assert!(killed.elapsed() < Duration::from_secs(2), "still silent");
        std::thread::sleep(Duration::from_millis(5));
    }
    let after = killed.elapsed();
    println!("parked peak {silent}; killed, and heard at the speakers after {after:?}");
    assert_eq!(silent, 0.0);
}

#[test]
#[ignore]
fn the_park_sink_is_not_the_default_when_the_default_goes_away() {
    let Some(mut rig) = rig("the_park_sink_is_not_the_default_when_the_default_goes_away") else {
        return;
    };
    rig.children.push(play(APP, "player", HZ, ""));
    rig.children
        .push(play("mosh-test-other", "other", 660.0, ""));
    until_on("player", "speakers");
    until_on("other", "speakers");
    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    output("pw-cli", &["destroy", "speakers"]);
    until_on("other", "headset");
    std::thread::sleep(Duration::from_secs(1));
    let now = default_sink();
    println!("speakers removed: {}", now.trim());
    assert!(now.contains("\"headset\""));
    assert!(!output("pw-metadata", &["0", "default.audio.source"]).contains("audiomosh-park"));
    silence(&cap, false).unwrap();
    until_on("player", "headset");
}

/// A node with the name of Discord's, which captures nothing.
fn discord_node() -> Child {
    let mut owner = Command::new("pw-cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    writeln!(
        owner.stdin.as_mut().unwrap(),
        "create-node adapter {{ factory.name=support.null-audio-sink node.name=discord_capture \
         media.class=Stream/Input/Audio audio.position=[FL FR] }}"
    )
    .unwrap();
    until("the Discord node exists", || node_exists("discord_capture"));
    owner
}

#[test]
#[ignore]
fn a_discord_share_or_a_fixed_stream_refuses_parking_and_ends_it() {
    let Some(mut rig) = rig("a_discord_share_or_a_fixed_stream_refuses_parking_and_ends_it") else {
        return;
    };
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let mut discord = discord_node();
    let everything = open(CaptureTarget::EverythingExcept(vec![])).unwrap();
    assert!(refused(silence(&everything, true)).contains("share of apps"));
    drop(everything);
    let cap = share();
    let why = refused(silence(&cap, true));
    println!("Discord first: {why}");
    assert!(why.contains("Discord"));
    assert!(cap.discord_share());
    // A restore clears the reason and not the share.
    silence(&cap, false).unwrap();
    assert!(cap.discord_share());
    assert_eq!(plays_on("player"), ["speakers"]);

    stop(&mut discord);
    until("the capture sees the Discord share end", || {
        !cap.discord_share()
    });
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    let mut discord = discord_node();
    until_on("player", "speakers");
    println!("Discord second: {:?}", cap.silence());
    assert!(matches!(
        cap.silence(),
        Silence::Off(Some(Refusal::DiscordShare))
    ));
    assert!(cap.discord_share());
    stop(&mut discord);
    let stopped = Instant::now();
    until("the capture sees the Discord share end", || {
        !cap.discord_share()
    });
    println!("its end showed after {:.0?}", stopped.elapsed());

    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    rig.children
        .push(play(APP, "fixed", HZ, "node.dont-reconnect = true"));
    until_on("player", "speakers");
    let why = refused(silence(&cap, true));
    println!("a stream that cannot move: {why}");
    assert!(why.contains("cannot be moved"));
}

fn ms(t: Instant) -> f32 {
    t.elapsed().as_secs_f32() * 1e3
}

/// Far over what the scheduler may hold a thread back, and far under the 2 s that a call waiting
/// for a hung server would take.
const AT_ONCE: f32 = 500.0;

/// The calls return at once. What they cost is measured to the answer.
#[test]
#[ignore]
fn a_request_returns_at_once_and_a_server_that_hangs_is_reported() {
    let Some(mut rig) = rig("a_request_returns_at_once_and_a_server_that_hangs_is_reported") else {
        return;
    };
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let cap = share();
    let ask = |on| {
        let t = Instant::now();
        cap.set_silenced(on);
        let call = ms(t);
        while cap.silence() == Silence::Pending {
            assert!(ms(t) < 4_000.0, "never answered");
            std::thread::sleep(Duration::from_micros(100));
        }
        (call, ms(t))
    };
    for (on, sink) in [(true, "audiomosh-park"), (false, "speakers")] {
        let (mut calls, mut answers) = (vec![], vec![]);
        for _ in 0..12 {
            let (call, answer) = ask(on);
            until_on("player", sink);
            calls.push(call);
            answers.push(answer);
            silence(&cap, !on).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        }
        calls.sort_by(f32::total_cmp);
        answers.sort_by(f32::total_cmp);
        println!("silence {on}: the call {calls:.3?} ms, the answer after {answers:.2?} ms");
        assert!(calls[11] < AT_ONCE);
        silence(&cap, !on).unwrap();
    }

    // A silence the server does not answer is off for good, also once the server goes on.
    silence(&cap, false).unwrap();
    until_on("player", "speakers");
    let server = rig.daemon.child.id().to_string();
    let signal = |s: &str| drop(output("kill", &[s, &server]));
    signal("-STOP");
    let (call, answer) = ask(true);
    println!(
        "hung: silence {call:.3} ms, {:?} after {answer:.0} ms",
        cap.silence()
    );
    assert!(call < AT_ONCE && answer > 1_900.0);
    assert!(
        matches!(cap.silence(), Silence::Off(Some(why)) if why.to_string().contains("in time"))
    );
    signal("-CONT");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(plays_on("player"), ["speakers"]);

    // A restore it does not answer is stuck, and can be asked for again.
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    signal("-STOP");
    let (call, answer) = ask(false);
    println!(
        "hung: restore {call:.3} ms, {:?} after {answer:.0} ms",
        cap.silence()
    );
    assert!(call < AT_ONCE && answer > 1_900.0);
    assert_eq!(cap.silence(), Silence::Stuck);
    signal("-CONT");
    silence(&cap, false).unwrap();
    until_on("player", "speakers");

    // A restore asked for before the silence is answered wins.
    cap.set_silenced(true);
    silence(&cap, false).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(plays_on("player"), ["speakers"]);
    silence(&cap, true).unwrap();
    let t = Instant::now();
    drop(cap);
    println!("dropped while silenced in {:.0} ms", ms(t));
}

/// A player on the test's bus that counts how often it is told to pause. The bus says it is this
/// process, and WirePlumber takes the streams of a process's children for its own.
struct Pauses(Arc<AtomicU32>);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Pauses {
    fn pause(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

/// Registers the fake player on the rig's bus, for as long as the connection lives.
fn fake_player() -> (zbus::blocking::Connection, Arc<AtomicU32>) {
    let pauses = Arc::new(AtomicU32::new(0));
    let player = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("org.mpris.MediaPlayer2.mosh_test")
        .unwrap()
        .serve_at("/org/mpris/MediaPlayer2", Pauses(pauses.clone()))
        .unwrap()
        .build()
        .unwrap();
    (player, pauses)
}

/// Destroys the speakers under `node`, which plays on them. WirePlumber 0.5.11 and later must then
/// pause the fake player: without that, a count of 0 before it says nothing.
fn assert_a_pause_shows(node: &str, pauses: &AtomicU32) {
    assert_eq!(plays_on(node), ["speakers"]);
    pauses.store(0, Ordering::Relaxed);
    output("pw-cli", &["destroy", "speakers"]);
    until_on(node, "headset");
    let all = output("wireplumber", &["--version"]);
    let version = all.split_once("Linked with libwireplumber ").expect(&all).1;
    let version: Vec<u32> = version
        .trim()
        .split('.')
        .map(|n| n.parse().unwrap())
        .collect();
    if version >= vec![0, 5, 11] {
        until("the harness sees a pause", || {
            pauses.load(Ordering::Relaxed) > 0
        });
        println!("control: {version:?} paused the player when the speakers went away");
    } else {
        println!("PROVES NOTHING ABOUT PAUSES: WirePlumber {version:?} never pauses a player");
    }
}

/// WirePlumber 0.5.11 and later pause a media player when a sink it still plays to goes away
/// (`linking.pause-playback`). The park sink goes away at every restore.
#[test]
#[ignore]
fn a_restore_never_pauses_the_player() {
    let Some(mut rig) = rig("a_restore_never_pauses_the_player") else {
        return;
    };
    let (_player, pauses) = fake_player();
    for node in ["player", "second"] {
        rig.children.push(play(APP, node, HZ, ""));
        until_on(node, "speakers");
    }
    let settle = || {
        until_on("player", "speakers");
        until_on("second", "speakers");
        std::thread::sleep(Duration::from_millis(500));
        pauses.swap(0, Ordering::Relaxed)
    };
    let mut told = vec![];
    for _ in 0..3 {
        let cap = share();
        silence(&cap, true).unwrap();
        until_on("second", "audiomosh-park");
        silence(&cap, false).unwrap();
        told.push(("switched off", settle()));
        silence(&cap, true).unwrap();
        until_on("second", "audiomosh-park");
        drop(cap);
        told.push(("capture dropped", settle()));
    }
    // The server hangs as the restore goes out, for longer than the sink waits for its streams.
    let server = rig.daemon.child.id().to_string();
    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    until_on("second", "audiomosh-park");
    output("kill", &["-STOP", &server]);
    cap.set_silenced(false);
    std::thread::sleep(Duration::from_secs(3));
    output("kill", &["-CONT", &server]);
    told.push(("restored by a server that hung", settle()));
    until("the sink is gone", || {
        !output("pw-cli", &["ls", "Node"]).contains("audiomosh-park")
    });
    told.push(("its sink went", settle()));
    drop(cap);
    // A crash leaves nobody to move the streams first, so there the player may pause.
    let mut holder = holder();
    until_on("second", "audiomosh-park");
    stop(&mut holder);
    let crash = settle();
    println!("pauses: {told:?}; {crash} after a SIGKILL");
    assert!(told.iter().all(|(_, n)| *n == 0), "{told:?}");
    assert_a_pause_shows("player", &pauses);
}

/// The capture loses its node while the player is silenced, and the share's thread asks for the
/// silence again before the capture's loop has ended.
#[test]
#[ignore]
fn a_capture_that_ends_by_itself_gives_the_player_back_for_good() {
    let Some(mut rig) = rig("a_capture_that_ends_by_itself_gives_the_player_back_for_good") else {
        return;
    };
    let (_player, pauses) = fake_player();
    let speakers = Speakers::new(&rig);
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let node = snapshot().unwrap().apps()[0].node;
    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    std::thread::sleep(Duration::from_millis(500));
    let own = format!("audiomosh-capture-{}-0", std::process::id());
    output("pw-cli", &["destroy", &own]);
    let (mut asked, mut answers) = (0, vec![]);
    let end = Instant::now() + Duration::from_secs(5);
    while cap.is_running() {
        assert!(Instant::now() < end, "the capture never ends");
        let now = cap.silence();
        if matches!(now, Silence::Off(_)) {
            cap.set_silenced(true);
            asked += 1;
        }
        if answers.last() != Some(&now) {
            answers.push(now);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(cap);
    std::thread::sleep(Duration::from_millis(500));
    let (route, on) = (value("target.object", node), plays_on("player"));
    let paused = pauses.load(Ordering::Relaxed);
    let heard = db(tone(&speakers.listen(), HZ));
    println!(
        "asked {asked} times while the capture ended, answers {answers:?}; the player is on {on:?} \
         at {heard:.1} dB, target.object {route:?}, {paused} pause(s)"
    );
    assert!(asked > 0, "the loop ended before a request could reach it");
    assert!(route.is_none_or(|r| !r.starts_with("audiomosh-park")));
    assert_eq!(on, ["speakers"]);
    assert!(heard > -7.0);
    assert_eq!(paused, 0);
    for now in &answers {
        let stopped = matches!(now, Silence::Off(Some(why)) if why.to_string().contains("stopped"));
        assert!(
            stopped || matches!(now, Silence::On(_) | Silence::Pending),
            "{now:?}"
        );
    }
    drop(speakers);
    assert_a_pause_shows("player", &pauses);
}

/// The metadata that parks the player dies with WirePlumber. Nothing links the player again until
/// a WirePlumber starts, parked or not, so this asks only that AudioMosh gives up its hold.
#[test]
#[ignore]
fn a_lost_session_manager_ends_parking() {
    let Some(mut rig) = rig("a_lost_session_manager_ends_parking") else {
        return;
    };
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    stop(&mut rig.children[1]);
    until("parking ends", || {
        matches!(cap.silence(), Silence::Off(Some(_)))
    });
    println!("without WirePlumber: {:?}", cap.silence());
    assert!(refused(silence(&cap, true)).contains("session manager"));
    assert!(!output("pw-cli", &["ls", "Node"]).contains("audiomosh-park"));
}

/// pipewire-pulse tells a new client the name of the output its stream was first linked to, and
/// the client gives up when that is no `Audio/Sink`.
#[test]
#[ignore]
fn a_pulse_player_that_starts_while_parked_plays() {
    let Some(mut rig) = rig("a_pulse_player_that_starts_while_parked_plays") else {
        return;
    };
    let wav = tone_wav("pulse", HZ);
    rig.children.push(start("pipewire-pulse", &[]));
    until("pipewire-pulse answers", || {
        output("pactl", &["info"]).contains("Default Sink: speakers")
    });
    let mut cap = share();
    silence(&cap, true).unwrap();
    let name = format!("--client-name={APP}");
    for _ in 0..3 {
        let mut player = start("paplay", &[&name, wav.to_str().unwrap()]);
        until_on(APP, "audiomosh-park");
        let heard = db(tone(&hear(&mut cap, Duration::from_secs(2))[48_000..], HZ));
        println!("paplay started while parked: capture {heard:.2} dB");
        assert!(player.try_wait().unwrap().is_none(), "the player gave up");
        assert!(heard > -7.0);
        stop(&mut player);
    }
}

fn value(key: &str, node: u32) -> Option<String> {
    let all = output("pw-metadata", &[&node.to_string(), key]);
    Some(all.split_once("value:'")?.1.split_once('\'')?.0.to_owned())
}

/// Moves a pulse stream until `done`. Now and then pactl reports success and the metadata shows no
/// write at all, so this asks again.
fn mixer_moves(input: &str, to: &str, mut done: impl FnMut() -> bool) {
    let mut asked = None;
    until(&format!("the move to {to} is seen"), || {
        if asked.is_none_or(|at: Instant| at.elapsed() > Duration::from_secs(1)) {
            output("pactl", &["move-sink-input", input, to]);
            asked = Some(Instant::now());
        }
        done()
    });
}

/// Each move with a desktop mixer, which writes `target.node` and then `target.object`, counts
/// once and becomes the route. The move that ends silencing stands.
#[test]
#[ignore]
fn a_user_who_keeps_moving_a_parked_player_wins() {
    let Some(mut rig) = rig("a_user_who_keeps_moving_a_parked_player_wins") else {
        return;
    };
    rig.children.push(start("pipewire-pulse", &[]));
    until("pipewire-pulse answers", || {
        output("pactl", &["info"]).contains("Default Sink: speakers")
    });
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let g = snapshot().unwrap();
    let node = g.apps()[0].node;
    let headset = g.sinks.values().find(|s| s.name == "headset").unwrap();
    let headset = headset.serial.clone().unwrap();
    let inputs = output("pactl", &["list", "short", "sink-inputs"]);
    let input = inputs.split_whitespace().next().unwrap();
    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    for i in 0..8 {
        // The default output goes by -1.
        let (to, target) = [("headset", headset.as_str()), ("speakers", "-1")][i % 2];
        let mut route = Route::default();
        mixer_moves(input, to, || {
            let Silence::On(streams) = cap.silence() else {
                panic!("move {i} ended silencing: {:?}", cap.silence());
            };
            route = streams[0].route.clone();
            route.object.as_ref().is_some_and(|o| o.value == target)
        });
        // Long enough for the echoes of AudioMosh's own writes.
        std::thread::sleep(Duration::from_millis(300));
        let Silence::On(streams) = cap.silence() else {
            panic!("move {i} ended silencing: {:?}", cap.silence());
        };
        println!("move {i} to {to}: {route:?}");
        assert_eq!(streams[0].route, route, "an echo became the route");
        let kind = route.node.unwrap().kind;
        assert_eq!(kind.as_deref(), Some("Spa:Id"), "not the mixer's write");
        until_on("player", "audiomosh-park");
    }
    mixer_moves(input, "headset", || {
        matches!(cap.silence(), Silence::Off(Some(_)))
    });
    std::thread::sleep(Duration::from_millis(500));
    let object = value("target.object", node);
    println!(
        "the last move: {:?}, target.object {object:?}, plays on {:?}",
        cap.silence(),
        plays_on("player")
    );
    assert_eq!(object, Some(headset));
    assert_eq!(plays_on("player"), ["headset"]);
}

/// A killed AudioMosh leaves its park sink's name on the streams it held. That is no route to
/// give back, and no later park sink has that name, so the streams stay where they are.
#[test]
#[ignore]
fn what_a_killed_capture_left_behind_is_no_route() {
    let Some(mut rig) = rig("what_a_killed_capture_left_behind_is_no_route") else {
        return;
    };
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let node = snapshot().unwrap().apps()[0].node;
    let mut holder = holder();
    until_on("player", "audiomosh-park");
    stop(&mut holder);
    until_on("player", "speakers");
    let left = value("target.object", node).unwrap();
    assert!(left.starts_with("audiomosh-park-"), "{left}");

    // Another app, left behind by a process that had this one's pid.
    rig.children
        .push(play("mosh-test-other", "other", 660.0, ""));
    until_on("other", "speakers");
    let apps = snapshot().unwrap().apps();
    let other = apps.iter().find(|a| a.node != node).unwrap().node;
    let reused = format!("audiomosh-park-{}-0", std::process::id());
    let other = other.to_string();
    output(
        "pw-metadata",
        &[&other, "target.object", &reused, "Spa:String"],
    );

    let cap = share();
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(plays_on("other"), ["speakers"], "another app was silenced");
    println!("parked after a crash: {:?}", cap.silence());
    silence(&cap, false).unwrap();
    until_on("player", "speakers");
    std::thread::sleep(Duration::from_millis(500));
    let object = value("target.object", node);
    println!("left behind: {left}; after the next capture: {object:?}");
    assert_eq!(object, None);
}

const COPY: StreamKey = StreamKey {
    member: MemberIdx(u8::MAX),
    source: SourceId(0),
};

/// What a share's thread does with its capture for `time`: encodes it, and plays the packets back
/// while `copy` is on. Returns the left channel of the capture.
fn relay(
    cap: &mut Capture,
    sender: &mut Sender,
    out: &PlaybackHandle,
    copy: bool,
    time: Duration,
) -> Vec<f32> {
    let (mut all, mut read) = (vec![], vec![]);
    let end = Instant::now() + time;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        cap.read(&mut read);
        sender.push(&read, |seq, p| {
            if copy {
                out.push_packet(COPY, seq, p.to_vec());
            }
        });
        all.extend(read.drain(..).step_by(2));
    }
    all
}

/// When `hz` starts in `samples`, in ms.
fn onset(samples: &[f32], hz: f32) -> f32 {
    let blocks = samples.as_chunks::<480>().0;
    let found = blocks.iter().position(|b| tone(b, hz) > 0.2);
    found.expect("the song never started") as f32 * 10.0
}

/// Hear it with the room, without the session: the player is parked and its own packets play back
/// 320 ms late. The speakers carry that copy alone, and the capture never hears it.
#[test]
#[ignore]
fn the_speakers_carry_only_the_delayed_copy() {
    let Some(mut rig) = rig("the_speakers_carry_only_the_delayed_copy") else {
        return;
    };
    let speakers = Speakers::new(&rig);
    rig.children.push(play(APP, "player", HZ, ""));
    until_on("player", "speakers");
    let mut cap = share();
    let (_playback, out) = Playback::start(Some("alsa:pipewire")).unwrap();
    out.subscribe(&[COPY]);
    out.set_target(COPY, 48 * 320);
    let mut sender = Sender::new(0);
    let second = Duration::from_secs(1);
    relay(&mut cap, &mut sender, &out, true, second);
    silence(&cap, true).unwrap();
    until_on("player", "audiomosh-park");
    relay(&mut cap, &mut sender, &out, true, second);

    let len = speakers.len();
    let heard = relay(&mut cap, &mut sender, &out, true, second);
    let (ears, capture) = (speakers.since(len), db(tone(&heard, HZ)));
    // Drift correction plays the copy up to 0.5% off pitch, which one long window reads as quieter.
    let blocks = ears.as_chunks::<2_400>().0;
    let copy = db(blocks.iter().map(|b| tone(b, HZ)).sum::<f32>() / blocks.len() as f32);

    // The next song, in the capture and at the speakers, on one clock.
    let len = speakers.len();
    rig.children.push(play(APP, "next", 700.0, ""));
    let heard = relay(&mut cap, &mut sender, &out, true, 2 * second);
    let (sent, played) = (onset(&heard, 700.0), onset(&speakers.since(len), 700.0));
    until_on("next", "audiomosh-park");

    // Without the copy nothing is left at the speakers, so the player added nothing above.
    relay(&mut cap, &mut sender, &out, false, second);
    let len = speakers.len();
    let heard = relay(&mut cap, &mut sender, &out, false, second);
    let left = peak(&speakers.since(len));
    let alone = db(tone(&heard, HZ));
    println!(
        "copy {copy:.1} dB at the speakers, {:.0} ms after the capture (output {:.0} ms); copy off: \
         peak {left}; capture {capture:.2} dB with the copy, {alone:.2} dB without",
        played - sent,
        out.output_ms(),
    );
    assert!(copy > -7.0);
    assert!((300.0..500.0).contains(&(played - sent)));
    assert_eq!(left, 0.0, "the player sounds at the speakers");
    assert!((capture - alone).abs() < 0.5, "the capture hears the copy");
}
