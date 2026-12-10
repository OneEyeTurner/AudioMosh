//! Another launch's sweep of stale downloads must spare a download a running queue still holds.
//! The only test in its binary: it points the cache and temp folders at a scratch folder before
//! it starts a thread, so no other test reads them while they change, and the sweep never
//! reaches the real cache.
mod common;

use std::path::Path;
use std::time::{Duration, SystemTime};

use common::wavcheck::write_tone;
use common::*;
use mosh_core::room::{Intent, ModeKind, Repeat};
use mosh_engine::fetch::{FetchOptions, MediaUrl, YtDlp, fetch, sweep_stale_downloads};
use mosh_engine::{Output, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serves `body` as `audio/wav` at every path.
async fn serve(body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&body).await;
            });
        }
    });
    base
}

/// Points every folder `downloads_dir` and `temp_dir` read, on each OS, at `scratch`.
fn scratch_folders(scratch: &Path) {
    for var in [
        "XDG_CACHE_HOME",
        "HOME",
        "LOCALAPPDATA",
        "TMPDIR",
        "TMP",
        "TEMP",
    ] {
        // SAFETY: the only test in this binary sets them before it starts a thread.
        unsafe { std::env::set_var(var, scratch) };
    }
}

/// A looping temporary download stays in the queue for more than a day. Any second launch (an
/// invite link clicked while the app runs, the `mosh` CLI, a dev build) runs
/// `sweep_stale_downloads` at start, which must not delete it.
#[tokio::test]
async fn a_day_long_loop_survives_another_launchs_sweep() {
    let scratch = tempfile::tempdir().unwrap();
    scratch_folders(scratch.path());
    let wav = scratch.path().join("dayloop.wav");
    write_tone(&wav, 440.0, 0.3);
    let base = serve(std::fs::read(&wav).unwrap()).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let url = MediaUrl::parse(&format!("{base}/dayloop.wav")).unwrap();
    let direct = FetchOptions {
        ytdlp: YtDlp::Off,
        proxy: false,
        ..FetchOptions::default()
    };
    let fetched = fetch(&url, &direct, |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    assert!(
        file.starts_with(scratch.path()),
        "the download is in the scratch folder"
    );
    s.enqueue_fetched(fetched).await.unwrap();
    let id = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Loop,
    });
    // One wait for each play's end, as in queue.rs's
    // `a_track_set_to_repeat_plays_that_many_more_times`.
    for play in 1..=2 {
        wait_state(s.room(), |st| {
            st.queue
                .first()
                .is_some_and(|e| e.id == id && e.played >= play)
        })
        .await;
    }
    // A day of looping: the download's modified time is a day and a minute old.
    let day_ago = SystemTime::now() - Duration::from_secs(24 * 3600 + 60);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(day_ago)
        .unwrap();
    // What another launch runs first thing in `main`.
    sweep_stale_downloads();
    let before = s.room().state().borrow().queue[0].played;
    // Two more plays, each in its own wait.
    let mut looped = true;
    for more in 1..=2 {
        looped = looped
            && tokio::time::timeout(WAIT, async {
                loop {
                    let st = s.room().state().borrow().clone();
                    match st.queue.first() {
                        Some(e) if e.id == id && e.played >= before + more => return true,
                        Some(e) if e.id == id => {}
                        _ => return false,
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap_or(false);
    }
    assert!(
        file.exists() && looped,
        "the looping song lost its file to another launch's sweep (file exists: {}, still looping: {looped})",
        file.exists()
    );
    s.close().await;
}
