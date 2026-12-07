//! A D-Bus daemon of a test's own, for fake MPRIS players. Each daemon listens in a directory of
//! its own, so tests in one process can run side by side.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// A bus daemon of its own, listening in a temporary dir. Killed on drop.
pub struct Daemon {
    child: Child,
    pub address: String,
    dir: std::path::PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `None` where no `dbus-daemon` is installed, except on CI, which must have one.
pub fn daemon() -> Option<Daemon> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("mosh-dbus-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("bus.conf");
    std::fs::write(
        &conf,
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            dir.display()
        ),
    )
    .unwrap();
    let spawned = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", conf.display()))
        .args(["--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            assert!(
                std::env::var_os("CI").is_none(),
                "no dbus-daemon on CI: {e}"
            );
            eprintln!("skipped: no dbus-daemon ({e})");
            return None;
        }
    };
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    Some(Daemon {
        child,
        address: address.trim().to_owned(),
        dir,
    })
}

/// Runs `f` on a thread of its own and fails after 20 s: zbus waits without a timeout while it
/// connects, so a daemon that misbehaves would otherwise hang the test.
pub fn on_thread(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("timed out"),
        Err(_) => panic!("the test thread failed"),
    }
}
