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

/// The P6 plan's commands, with no `--identity`, as a user on one machine runs them. Both
/// processes would default to the same name, which the room refuses, so each gets `--name`.
fn two_processes(relays: &str) {
    let dir = std::env::temp_dir().join(format!("mosh-live-{}-{relays}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("out.wav");

    let mut host = KillOnDrop(
        mosh(&dir)
            .args([
                "host",
                "--name",
                "host",
                "--publish",
                "tone:440",
                "--output",
                "none",
                "--relays",
                relays,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut out = BufReader::new(host.0.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let ticket = line
        .trim()
        .strip_prefix("ticket: ")
        .expect("ticket line")
        .to_owned();
    assert!(ticket.starts_with("mosh1"));

    // Through stdin, so the room secret stays out of the guest's argv.
    let (ticket_in, mut ticket_out) = std::io::pipe().unwrap();
    writeln!(ticket_out, "{ticket}").unwrap();
    drop(ticket_out);
    let guest = mosh(&dir)
        .args(["join", "-", "--name", "guest"])
        .args(["--output", &format!("wav:{}", wav.display())])
        .args(["--duration", DURATION, "--relays", relays])
        .stdin(ticket_in)
        .output()
        .unwrap();
    assert!(
        guest.status.success(),
        "{}",
        String::from_utf8_lossy(&guest.stderr)
    );
    assert!(guest.stdout.is_empty(), "guest prints nothing on stdout");

    Command::new("kill")
        .args(["-INT", &host.0.id().to_string()])
        .status()
        .unwrap();
    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    let mut host_err = String::new();
    host.0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut host_err)
        .unwrap();
    assert!(host.0.wait().unwrap().success(), "{host_err}");
    assert_eq!(rest, "", "host prints one stdout line only");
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
