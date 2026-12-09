//! Queueing a fetched URL: a local HTTP server stands in for the web, so nothing reaches the
//! internet and no audio device opens.
mod common;

use std::path::PathBuf;

use common::wavcheck::write_tone;
use common::*;
use mosh_core::room::{Intent, ModeKind, Reject, Repeat};
use mosh_core::wire::MAX_QUEUE;
use mosh_engine::fetch::{FetchOptions, MediaUrl, YtDlp, fetch};
use mosh_engine::{Output, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serves `body` as `audio/wav` at every path but `/moved.wav`, which redirects to `/song.webm`.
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
                if req.starts_with(b"GET /moved.wav") {
                    let moved = "HTTP/1.1 302 Found\r\nLocation: /song.webm\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(moved.as_bytes()).await;
                    return;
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

fn tone_bytes(name: &str, secs: f64) -> Vec<u8> {
    let path: PathBuf =
        std::env::temp_dir().join(format!("mosh-url-{name}-{}.wav", std::process::id()));
    write_tone(&path, 440.0, secs);
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    bytes
}

fn direct() -> FetchOptions {
    FetchOptions {
        ytdlp: YtDlp::Off,
        proxy: false,
        ..FetchOptions::default()
    }
}

#[tokio::test]
async fn a_fetched_link_queues_under_its_name_and_its_file_goes_with_the_entry() {
    let base = serve(tone_bytes("name", 0.5)).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    let url = MediaUrl::parse(&format!("{base}/music/My%20Track.wav?sig=s3cret")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    s.enqueue_fetched(fetched).await.unwrap();
    let st = s.room().state().borrow().clone();
    assert_eq!(st.queue.len(), 1);
    assert_eq!(st.queue[0].title, "My Track");
    assert_eq!(st.queue[0].duration_ms, Some(500));
    assert!(file.exists(), "the file waits with its entry");
    s.room().intent(Intent::RemoveQueued(st.queue[0].id));
    wait_state(s.room(), |st| st.queue.is_empty()).await;
    tokio::time::timeout(WAIT, async {
        while file.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the removed entry's file is deleted");
    s.close().await;
}

#[tokio::test]
async fn a_fetched_track_plays_in_queue_mode_and_its_file_goes_after() {
    let base = serve(tone_bytes("play", 0.3)).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let url = MediaUrl::parse(&format!("{base}/song.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    s.enqueue_fetched(fetched).await.unwrap();
    wait_state(s.room(), |st| st.queue.is_empty() && st.next_queue_id == 1).await;
    assert!(
        s.stats().packets_sent >= 14,
        "{} packets for 0.3 s",
        s.stats().packets_sent
    );
    tokio::time::timeout(WAIT, async {
        while file.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the played track's file is deleted");
    s.close().await;
}

#[tokio::test]
async fn a_download_that_is_not_audio_is_refused_and_deleted() {
    let base = serve(b"RIFF but not really audio at all".to_vec()).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    let url = MediaUrl::parse(&format!("{base}/fake.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    assert!(s.enqueue_fetched(fetched).await.is_err());
    assert!(!file.exists());
    assert!(s.room().state().borrow().queue.is_empty());
    s.close().await;
}

#[tokio::test]
async fn a_webm_that_does_not_open_is_blamed_on_the_format() {
    let base = serve(b"not a WAV and not anything else".to_vec()).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    let url = MediaUrl::parse(&format!("{base}/moved.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    let e = s.enqueue_fetched(fetched).await.unwrap_err();
    assert!(e.to_string().contains("WebM or Opus"), "{e:#}");
    assert!(!file.exists());
    s.close().await;
}

#[tokio::test]
async fn a_refusal_from_the_queue_is_not_blamed_on_the_format() {
    // A WAV that a redirect names `.webm` opens fine, so only the full queue refuses it.
    let base = serve(tone_bytes("full", 0.1)).await;
    let (host, ticket) = host().await;
    // Alone, the host's share is the whole queue.
    for n in 0..MAX_QUEUE {
        host.intent(Intent::Enqueue {
            title: format!("t{n}"),
            duration_ms: None,
        });
    }
    wait_state(&host, |st| st.queue.len() == MAX_QUEUE).await;
    let s = Session::start(guest(&ticket, "guest").await, Output::None)
        .await
        .unwrap();
    let url = MediaUrl::parse(&format!("{base}/moved.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    let e = s.enqueue_fetched(fetched).await.unwrap_err();
    assert_eq!(
        e.downcast_ref::<Reject>(),
        Some(&Reject::QueueFull),
        "{e:#}"
    );
    assert!(!file.exists());
    s.close().await;
    host.leave().await;
}

#[cfg(unix)]
#[tokio::test]
async fn ytdlps_title_and_length_win_over_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.wav"), tone_bytes("stub", 0.5)).unwrap();
    let prog = dir.path().join("yt-dlp");
    let script = format!(
        "#!/bin/sh\necho 'audiomosh-meta {{\"title\": \"Real Title\", \"duration\": 0.5, \"ext\": \"wav\"}}' >&2\ncat '{}/t.wav'\n",
        dir.path().display()
    );
    std::fs::write(&prog, script).unwrap();
    std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
    let opts = FetchOptions {
        ytdlp: YtDlp::At(prog),
        ..direct()
    };
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    let url = MediaUrl::parse("https://www.youtube.com/watch?v=abc").unwrap();
    let fetched = fetch(&url, &opts, |_| {}).await.unwrap();
    s.enqueue_fetched(fetched).await.unwrap();
    let st = s.room().state().borrow().clone();
    assert_eq!(st.queue[0].title, "Real Title");
    assert_eq!(st.queue[0].duration_ms, Some(500));
    s.close().await;
}

struct NoHold;
impl mosh_engine::TrackHold for NoHold {}

#[tokio::test]
async fn a_kept_download_outlives_its_track_and_the_session_and_a_temporary_one_does_not() {
    let base = serve(tone_bytes("kept", 0.3)).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let lib = tempfile::tempdir().unwrap();
    let url = MediaUrl::parse(&format!("{base}/kept.wav")).unwrap();
    let kept = fetch(&url, &direct(), |_| {})
        .await
        .unwrap()
        .keep_in(lib.path())
        .unwrap();
    assert_eq!(kept.extension().unwrap(), "wav");
    let url = MediaUrl::parse(&format!("{base}/temp.wav")).unwrap();
    let temp = fetch(&url, &direct(), |_| {}).await.unwrap();
    let temp_file = temp.path().to_owned();
    s.enqueue_kept(mosh_engine::KeptTrack {
        path: kept.clone(),
        title: Some("Kept".into()),
        duration_ms: None,
        hold: std::sync::Arc::new(NoHold),
        origin: None,
    })
    .await
    .unwrap();
    s.enqueue_fetched(temp).await.unwrap();
    // Both play to the end and leave the queue.
    wait_state(s.room(), |st| st.queue.is_empty() && st.next_queue_id == 2).await;
    tokio::time::timeout(WAIT, async {
        while temp_file.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the temporary download is deleted");
    assert!(kept.exists(), "the kept download stays after its track");
    s.close().await;
    assert!(kept.exists(), "and after the session");
}

/// Waits until `file` is gone.
async fn gone(file: &std::path::Path, what: &str) {
    tokio::time::timeout(WAIT, async {
        while file.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect(what);
}

/// A repeat is the same queue entry played again, so a temporary download keeps its file through
/// every play and loses it after the last.
#[tokio::test]
async fn a_temporary_download_lives_through_its_repeats_and_goes_after_the_last() {
    let base = serve(tone_bytes("repeat", 0.4)).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let url = MediaUrl::parse(&format!("{base}/repeat.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    s.enqueue_fetched(fetched).await.unwrap();
    let id = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Times(2),
    });
    // One wait for each play's end, as in queue.rs's
    // `a_track_set_to_repeat_plays_that_many_more_times`.
    for play in 1..=2 {
        wait_state(s.room(), |st| {
            st.queue
                .first()
                .is_some_and(|e| e.id == id && e.played == play)
        })
        .await;
    }
    assert!(file.exists(), "the file is still there for the last play");
    let st = wait_state(s.room(), |st| st.queue.is_empty()).await;
    assert_eq!(st.next_queue_id, 1, "the repeats were one entry");
    gone(&file, "the download is deleted after its last play").await;
    s.close().await;
}

/// A looping download keeps its file until the loop leaves the queue.
#[tokio::test]
async fn a_looping_download_keeps_its_file_until_it_is_removed() {
    let base = serve(tone_bytes("loop", 0.3)).await;
    let (room, _t) = host().await;
    let s = Session::start(room, Output::None).await.unwrap();
    s.room().intent(Intent::SetMode(ModeKind::Queue));
    let url = MediaUrl::parse(&format!("{base}/loop.wav")).unwrap();
    let fetched = fetch(&url, &direct(), |_| {}).await.unwrap();
    let file = fetched.path().to_owned();
    s.enqueue_fetched(fetched).await.unwrap();
    let id = s.room().state().borrow().queue[0].id;
    s.room().intent(Intent::SetRepeat {
        id,
        repeat: Repeat::Loop,
    });
    wait_state(s.room(), |st| {
        st.queue
            .first()
            .is_some_and(|e| e.id == id && e.played >= 2)
    })
    .await;
    assert!(file.exists(), "the file stays while the song loops");
    s.room().intent(Intent::RemoveQueued(id));
    wait_state(s.room(), |st| st.queue.is_empty()).await;
    gone(&file, "the download is deleted once the loop is removed").await;
    s.close().await;
}
