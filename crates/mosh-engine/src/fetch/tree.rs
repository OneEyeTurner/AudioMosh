//! Ends yt-dlp together with every process it starts.
//!
//! `kill_on_drop` stops one process. The official Windows yt-dlp is a PyInstaller build whose
//! bootloader runs the real program as a child, and yt-dlp runs Deno and ffmpeg, so a cancel
//! would leave those running until their next write to a closed pipe.

/// Ends the process tree when dropped, unless [`Tree::exited`] says it ended on its own. Drop it
/// before the `Child`, so the tree is still whole when it is ended.
pub(super) struct Tree {
    #[cfg(unix)]
    group: Option<rustix::process::Pid>,
    #[cfg(windows)]
    pid: Option<u32>,
}

impl Tree {
    /// Call before spawning, so the tree can be found again.
    pub(super) fn prepare(cmd: &mut tokio::process::Command) {
        // Its own process group, which one signal ends as a whole.
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(not(unix))]
        let _ = cmd;
    }

    pub(super) fn new(pid: Option<u32>) -> Tree {
        Tree {
            #[cfg(unix)]
            group: pid
                .and_then(|p| i32::try_from(p).ok())
                .and_then(rustix::process::Pid::from_raw),
            #[cfg(windows)]
            pid,
        }
    }

    /// The process exited and was reaped, so its children are done and its id may be reused.
    pub(super) fn exited(mut self) {
        #[cfg(unix)]
        {
            self.group = None;
        }
        #[cfg(windows)]
        {
            self.pid = None;
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.group {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            use std::os::windows::process::CommandExt;
            // taskkill finds the children by their parent, so it runs, and is waited for,
            // while yt-dlp lives. By full path, so a `taskkill.exe` elsewhere on PATH never runs.
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let taskkill = std::path::Path::new(&root)
                .join("System32")
                .join("taskkill.exe");
            let spawned = std::process::Command::new(taskkill)
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn();
            // This runs on an async thread, so a taskkill that hangs gets 2 s, not the thread.
            if let Ok(mut kill) = spawned {
                for _ in 0..40 {
                    if !matches!(kill.try_wait(), Ok(None)) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    }
}
