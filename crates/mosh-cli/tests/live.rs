//! `mosh` as a process. In the ignored tests two processes share a tone: run them with
//! `cargo test -p mosh-cli -- --ignored --nocapture`. Nothing is audible: the host outputs to
//! `none` and the guest writes a WAV.
#[path = "../../mosh-engine/tests/common/wavcheck.rs"]
mod wavcheck;

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

const MOSH: &str = env!("CARGO_BIN_EXE_mosh");
const DURATION: &str = "30";
const TRACK_SECS: f64 = 3.0;

/// `mosh` with its config dir, and so its default identity files, inside `dir`.
fn mosh(dir: &Path) -> Command {
    let mut c = Command::new(MOSH);
    for var in ["XDG_CONFIG_HOME", "HOME", "APPDATA"] {
        c.env(var, dir);
    }
    c
}

/// Kills the process on drop, so a failed assertion never leaves a `mosh` running.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Host {
    proc: KillOnDrop,
    stdout: BufReader<std::process::ChildStdout>,
    ticket: String,
}

fn start_host(dir: &Path, relays: &str, extra: &[&str]) -> Host {
    let mut proc = KillOnDrop(
        mosh(dir)
            .args(["host", "--name", "host", "--output", "none"])
            .args(["--relays", relays])
            .args(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdout = BufReader::new(proc.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let ticket = line
        .trim()
        .strip_prefix("ticket: ")
        .expect("ticket line")
        .to_owned();
    assert!(ticket.starts_with("mosh2"));
    Host {
        proc,
        stdout,
        ticket,
    }
}

/// The ticket goes through stdin, so the invite stays out of the guest's argv.
fn run_guest(
    dir: &Path,
    host: &Host,
    relays: &str,
    wav: &Path,
    secs: &str,
) -> std::process::Output {
    let (ticket_in, mut ticket_out) = std::io::pipe().unwrap();
    writeln!(ticket_out, "{}", host.ticket).unwrap();
    drop(ticket_out);
    let guest = mosh(dir)
        .args(["join", "-", "--name", "guest"])
        .args(["--output", &format!("wav:{}", wav.display())])
        .args(["--duration", secs, "--relays", relays])
        .stdin(ticket_in)
        .output()
        .unwrap();
    assert!(
        guest.status.success(),
        "{}",
        String::from_utf8_lossy(&guest.stderr)
    );
    assert!(guest.stdout.is_empty(), "guest prints nothing on stdout");
    guest
}

fn stop_host(mut host: Host) -> String {
    Command::new("kill")
        .args(["-INT", &host.proc.0.id().to_string()])
        .status()
        .unwrap();
    let mut rest = String::new();
    host.stdout.read_to_string(&mut rest).unwrap();
    let mut err = String::new();
    host.proc
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(host.proc.0.wait().unwrap().success(), "{err}");
    assert_eq!(rest, "", "host prints one stdout line only");
    err
}

/// The P6 plan's commands, with no `--identity`, as a user on one machine runs them.
fn two_processes(relays: &str) {
    let dir = std::env::temp_dir().join(format!("mosh-live-{}-{relays}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("out.wav");
    let host = start_host(&dir, relays, &["--publish", "tone:440"]);
    let guest = run_guest(&dir, &host, relays, &wav, DURATION);
    let ticket = host.ticket.clone();
    let host_err = stop_host(host);
    for log in [
        &host_err,
        &String::from_utf8_lossy(&guest.stderr).into_owned(),
    ] {
        assert!(
            !log.contains(&ticket) && !log.contains("mosh2"),
            "ticket in logs"
        );
    }
    check(&wav, &String::from_utf8_lossy(&guest.stderr));
    std::fs::remove_dir_all(dir).unwrap();
}

fn check(wav: &Path, guest_log: &str) {
    let w = wavcheck::read(wav);
    let first = w.first_sound(0.01).expect("the WAV holds no sound");
    let hz = w.frequency(first + 4800);
    let gap = w.longest_zero_run_ms(first);
    println!(
        "wav {:.1} s, first sound at {:.0} ms, {hz:.3} Hz, longest zero run {gap:.1} ms\n{guest_log}",
        w.samples.len() as f64 / 96_000.0,
        first as f64 / 48.0,
    );
    assert!((hz - 440.0).abs() < 1.0, "frequency {hz}");
    assert!(gap <= 40.0, "zero run {gap} ms");
}

#[test]
#[ignore = "30 s, spawns two processes"]
fn tone_crosses_two_processes_without_relays() {
    two_processes("disabled");
}

#[test]
#[ignore = "30 s, needs the internet and the n0 relays"]
fn tone_crosses_two_processes_through_the_relays() {
    two_processes("default");
}

#[test]
fn too_many_sources_is_an_argument_error() {
    let dir = std::env::temp_dir().join(format!("mosh-cap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut host = mosh(&dir);
    host.args([
        "host",
        "--output",
        "none",
        "--relays",
        "disabled",
        "--duration",
        "1",
    ]);
    for _ in 0..=mosh_core::wire::MAX_SOURCES_PER_MEMBER {
        host.args(["--publish", "tone:440"]);
    }
    let out = host.output().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(out.status.code(), Some(2), "a usage error");
    assert!(out.stdout.is_empty(), "no room was opened");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--publish"));
}

/// The P11 plan's live commands, as a user on one machine runs them.
#[test]
#[ignore = "12 s, spawns two processes"]
fn queued_files_play_in_order() {
    let dir = std::env::temp_dir().join(format!("mosh-queue-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    wavcheck::write_tone(&a, 440.0, TRACK_SECS);
    wavcheck::write_tone(&b, 660.0, TRACK_SECS);
    let host = start_host(
        &dir,
        "disabled",
        &[
            "--mode",
            "queue",
            "--queue",
            a.to_str().unwrap(),
            "--queue",
            b.to_str().unwrap(),
        ],
    );
    let wav = dir.join("out.wav");
    let guest = run_guest(&dir, &host, "disabled", &wav, "10");
    stop_host(host);
    let w = wavcheck::read(&wav);
    let first = w.first_sound(0.01).expect("the WAV holds no sound");
    let at = |secs: f64| first + (secs * wavcheck::RATE) as usize;
    let seg = |from: f64, to: f64| wavcheck::Wav {
        samples: w.samples[at(from) * 2..at(to) * 2].to_vec(),
    };
    let edge = 0.5;
    let one = seg(edge, TRACK_SECS - edge);
    let two = seg(TRACK_SECS + edge, 2.0 * TRACK_SECS - edge);
    let (hz1, hz2) = (one.frequency(0), two.frequency(0));
    let gap = w.longest_zero_run_ms(first);
    println!(
        "first sound at {:.0} ms, first track {hz1:.2} Hz, second {hz2:.2} Hz, longest zero run {gap:.1} ms\n{}",
        first as f64 / 48.0,
        String::from_utf8_lossy(&guest.stderr)
    );
    assert!((hz1 - 440.0).abs() < 1.0, "first track {hz1} Hz");
    assert!((hz2 - 660.0).abs() < 1.0, "second track {hz2} Hz");
    assert!(
        one.amplitude_at(660.0) < 0.02 && two.amplitude_at(440.0) < 0.02,
        "tones overlap"
    );
    assert!(
        w.samples[at(2.0 * TRACK_SECS + 1.0) * 2..]
            .iter()
            .all(|s| s.abs() < 0.001),
        "sound after both files ended"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "15 s, spawns three processes"]
fn round_robin_follows_the_song() {
    let dir = std::env::temp_dir().join(format!("mosh-turns-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let host = start_host(&dir, "disabled", &["--turns", "in-turn"]);
    let mut guests = Vec::new();
    for (name, hz) in [("ann", 440.0), ("bo", 660.0)] {
        let track = dir.join(format!("{name}.wav"));
        wavcheck::write_tone(&track, hz, TRACK_SECS);
        let (ticket_in, mut ticket_out) = std::io::pipe().unwrap();
        writeln!(ticket_out, "{}", host.ticket).unwrap();
        drop(ticket_out);
        guests.push(KillOnDrop(
            mosh(&dir.join(name))
                .args(["join", "-", "--name", name, "--output", "none"])
                .args(["--queue", track.to_str().unwrap()])
                .args(["--duration", "11", "--relays", "disabled"])
                .stdin(ticket_in)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        ));
    }
    for g in &mut guests {
        assert!(g.0.wait().unwrap().success());
    }
    let log = stop_host(host);
    let mut stages: Vec<&str> = Vec::new();
    for line in log.lines() {
        let Some((_, stage)) = line.rsplit_once(", stage ") else {
            continue;
        };
        if stage != "none" && stages.last() != Some(&stage) {
            stages.push(stage);
        }
    }
    println!("{log}");
    assert_eq!(stages.len(), 2, "{stages:?}");
    assert!(stages.iter().all(|s| s.ends_with(":255")), "{stages:?}");
    assert_ne!(stages[0], stages[1], "{stages:?}");
    assert!(
        log.contains("RoundRobin"),
        "the host never played round robin"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

fn lines_of(child: &mut Child) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    rx
}

fn wait_for(rx: &std::sync::mpsc::Receiver<String>, needle: &str) -> String {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut seen = Vec::new();
    while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(line) if line.contains(needle) => return line,
            Ok(line) => seen.push(line),
            Err(_) => break,
        }
    }
    panic!("no line with {needle:?} in 10 s. Saw:\n{}", seen.join("\n"));
}

#[test]
#[ignore = "6 s, spawns two processes"]
fn a_multi_room_takes_seats_and_levels_from_the_command_line() {
    let dir = std::env::temp_dir().join(format!("mosh-multi-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut host = start_host(
        &dir,
        "disabled",
        &["--mode", "multi", "--publish", "tone:440"],
    );
    let host_log = lines_of(&mut host.proc.0);
    wait_for(&host_log, "mode Multi, stage host:0@100%");
    let mut guest = KillOnDrop(
        mosh(&dir)
            .args(["join", "-", "--name", "guest", "--output", "none"])
            .args(["--relays", "disabled", "--duration", "20"])
            .args(["--publish", "tone:660", "--keys-from-stdin"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let log = lines_of(&mut guest.0);
    let mut stdin = guest.0.stdin.take().unwrap();
    writeln!(stdin, "{}", host.ticket).unwrap();
    let joined = wait_for(&log, "joined as member ");
    let me: u8 = joined
        .trim_start_matches("joined as member ")
        .split(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let both = "stage host:0@100%,guest:0@100%".to_owned();
    if !joined.contains(&both) {
        wait_for(&log, &both);
    }
    let mut say = |line: String| writeln!(stdin, "{line}").unwrap();
    say(format!("seat-level {me} 0 40"));
    wait_for(&log, "guest:0@40%");
    say("seat-level 0 0 10".into());
    wait_for(
        &log,
        "host refused: only its owner or the host may change that",
    );
    say("leave-stage".into());
    wait_for(&log, "mode Multi, stage host:0@100%");
    say("join-stage".into());
    wait_for(&log, &both);
    say("stage-level 150".into());
    wait_for(&log, "stage level 150%");
    say("seat-level 99 0 5".into());
    wait_for(&log, "host refused: that stream has no seat on stage");
    drop(stdin);
    drop(guest);
    drop(host);
    std::fs::remove_dir_all(dir).unwrap();
}
