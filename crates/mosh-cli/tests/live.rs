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

/// A running `mosh host` and the ticket it printed.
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
    assert!(ticket.starts_with("mosh1"));
    Host {
        proc,
        stdout,
        ticket,
    }
}

/// A guest that records the room to `wav` for `secs`. The ticket goes through stdin, so the room
/// secret stays out of the guest's argv.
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

/// Stops the host with Ctrl-C and returns its stderr. It printed one stdout line only.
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
            !log.contains(&ticket) && !log.contains("mosh1"),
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

/// The P11 plan's commands: the host queues a 440 Hz and a 660 Hz file, the guest records both.
#[test]
#[ignore = "12 s, spawns two processes"]
fn queued_files_play_in_order() {
    let dir = std::env::temp_dir().join(format!("mosh-queue-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    wavcheck::write_tone(&a, 440.0, 3.0);
    wavcheck::write_tone(&b, 660.0, 3.0);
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
    // Cut at the track length from the first sound, away from the edges, and measure each half.
    let seg = |from: f64, to: f64| wavcheck::Wav {
        samples: w.samples
            [(first + (from * 48_000.0) as usize) * 2..(first + (to * 48_000.0) as usize) * 2]
            .to_vec(),
    };
    let (one, two) = (seg(0.5, 2.5), seg(3.5, 5.5));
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
    let end = first + 6 * 48_000;
    assert!(
        w.samples[(end + 48_000) * 2..]
            .iter()
            .all(|s| s.abs() < 0.001),
        "sound after both files ended"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
