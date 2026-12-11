//! URL fetching against a local HTTP server and a stub `yt-dlp`. Nothing here reaches the
//! internet.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use mosh_engine::fetch::{Browser, FetchError, FetchOptions, MediaUrl, YtDlp, fetch};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A short 48 kHz stereo WAV, so a fetched file can be compared byte for byte.
fn wav(frames: usize) -> Vec<u8> {
    let data: Vec<u8> = (0..frames * 2)
        .flat_map(|i| ((i as i16).wrapping_mul(97)).to_le_bytes())
        .collect();
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(48_000u32.to_le_bytes());
    b.extend((48_000u32 * 4).to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}

/// What the server saw: the request target of every request.
type Seen = Arc<Mutex<Vec<String>>>;

/// Serves a few fixed routes on 127.0.0.1 and returns the base URL.
async fn server() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Seen::default();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&req)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let target = line.split(' ').nth(1).unwrap_or("").to_owned();
                log.lock().unwrap().push(target.clone());
                let path = target.split('?').next().unwrap_or("");
                let ok = |ctype: &str, body: &[u8]| {
                    let mut r = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    r.extend_from_slice(body);
                    r
                };
                let redirect = |to: &str| {
                    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .into_bytes()
                };
                let reply = match path {
                    "/tone.wav" => ok("audio/wav", &wav(4800)),
                    "/stream" => ok("audio/wav", &wav(4800)),
                    "/page" => ok("text/html; charset=utf-8", b"<html></html>"),
                    "/data.json" => ok("application/json", b"{}"),
                    "/empty.mp3" => ok("audio/mpeg", b""),
                    "/moved.wav" => redirect("/tone.wav"),
                    "/sneaky.wav" => redirect("file:///etc/passwd"),
                    "/loop.wav" => redirect("/loop.wav"),
                    "/huge.mp3" => {
                        b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 999999999999\r\n\r\n".to_vec()
                    }
                    "/endless.mp3" => {
                        let head = b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nConnection: close\r\n\r\n";
                        if sock.write_all(head).await.is_err() {
                            return;
                        }
                        let chunk = vec![0u8; 16 * 1024];
                        while sock.write_all(&chunk).await.is_ok() {}
                        return;
                    }
                    "/stall.mp3" => {
                        let head = b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 1000\r\n\r\nabc";
                        let _ = sock.write_all(head).await;
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        return;
                    }
                    _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                };
                let _ = sock.write_all(&reply).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    (base, seen)
}

fn opts() -> FetchOptions {
    FetchOptions {
        ytdlp: YtDlp::Off,
        proxy: false,
        ..FetchOptions::default()
    }
}

async fn get(url: &str, opts: &FetchOptions) -> Result<mosh_engine::fetch::Fetched, FetchError> {
    fetch(&MediaUrl::parse(url).unwrap(), opts, |_| {}).await
}

#[tokio::test]
async fn a_media_link_downloads_to_a_temp_file_that_goes_away_with_it() {
    let (base, seen) = server().await;
    let mut reports = Vec::new();
    let url = MediaUrl::parse(&format!("{base}/tone.wav?token=s3cret")).unwrap();
    let f = fetch(&url, &opts(), |p| reports.push(p.bytes))
        .await
        .unwrap();
    assert_eq!(std::fs::read(f.path()).unwrap(), wav(4800));
    assert_eq!(reports.last(), Some(&(wav(4800).len() as u64)));
    assert_eq!(
        seen.lock().unwrap()[0],
        "/tone.wav?token=s3cret",
        "the query goes to the server"
    );
    let path = f.path().to_owned();
    drop(f);
    assert!(!path.exists(), "dropping the fetch deletes the file");
}

#[tokio::test]
async fn redirects_are_followed_only_to_http() {
    let (base, _) = server().await;
    let f = get(&format!("{base}/moved.wav"), &opts()).await.unwrap();
    assert_eq!(std::fs::read(f.path()).unwrap(), wav(4800));
    let err = get(&format!("{base}/sneaky.wav"), &opts())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, FetchError::Network(m) if m.contains("not http or https")),
        "{err:?}"
    );
    let err = get(&format!("{base}/loop.wav"), &opts()).await.unwrap_err();
    assert!(
        matches!(&err, FetchError::Network(m) if m.contains("too many redirects")),
        "{err:?}"
    );
}

#[tokio::test]
async fn errors_never_show_the_query() {
    let (base, _) = server().await;
    let err = get(&format!("{base}/missing.mp3?token=s3cret"), &opts())
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::Status(404)), "{err:?}");
    let closed = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let err = get(&format!("http://{closed}/a.mp3?token=s3cret"), &opts())
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::Network(_)), "{err:?}");
    assert!(!err.to_string().contains("s3cret"), "{err}");
    assert!(!format!("{err:?}").contains("s3cret"), "{err:?}");
}

#[tokio::test]
async fn the_size_cap_holds_with_and_without_a_declared_length() {
    let (base, _) = server().await;
    let err = get(&format!("{base}/huge.mp3"), &opts()).await.unwrap_err();
    assert!(matches!(err, FetchError::TooLarge), "{err:?}");
    let small = FetchOptions {
        max_bytes: 256 * 1024,
        ..opts()
    };
    let err = get(&format!("{base}/endless.mp3"), &small)
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::TooLarge), "{err:?}");
    let err = get(&format!("{base}/empty.mp3"), &opts())
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::Empty), "{err:?}");
}

#[tokio::test]
async fn a_stalled_download_ends_at_the_deadline() {
    let (base, _) = server().await;
    let quick = FetchOptions {
        total_timeout: Duration::from_millis(500),
        ..opts()
    };
    let err = get(&format!("{base}/stall.mp3"), &quick).await.unwrap_err();
    assert!(matches!(err, FetchError::Timeout), "{err:?}");
}

#[tokio::test]
async fn without_ytdlp_a_page_link_asks_for_it_and_typed_audio_still_plays() {
    let (base, _) = server().await;
    let err = get(&format!("{base}/page"), &opts()).await.unwrap_err();
    assert!(matches!(err, FetchError::NeedYtDlp), "{err:?}");
    let err = get(&format!("{base}/data.json"), &opts())
        .await
        .unwrap_err();
    assert!(matches!(err, FetchError::NotMedia), "{err:?}");
    let f = get(&format!("{base}/stream"), &opts()).await.unwrap();
    assert_eq!(std::fs::read(f.path()).unwrap(), wav(4800));
}

#[cfg(unix)]
mod stub {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// A `yt-dlp` stand-in: a shell script in a scratch folder that also holds `tone.wav`.
    struct Stub {
        dir: tempfile::TempDir,
    }

    impl Stub {
        fn new(script: &str) -> Stub {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("tone.wav"), wav(4800)).unwrap();
            let prog = dir.path().join("yt-dlp");
            let body = format!(
                "#!/bin/sh\nD='{}'\nprintf '%s\\n' \"$@\" > \"$D/args\"\n{script}\n",
                dir.path().display()
            );
            std::fs::write(&prog, body).unwrap();
            std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
            Stub { dir }
        }

        fn opts(&self) -> FetchOptions {
            FetchOptions {
                ytdlp: YtDlp::At(self.dir.path().join("yt-dlp")),
                ..opts()
            }
        }

        fn args(&self) -> Vec<String> {
            let text = std::fs::read_to_string(self.dir.path().join("args")).unwrap();
            text.lines().map(String::from).collect()
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }
    }

    const META_OK: &str = r#"echo 'WARNING: a warning first' >&2
echo 'audiomosh-meta {"title": "Stub Song \u202e", "duration": 3.25, "ext": "wav"}' >&2"#;

    #[tokio::test]
    async fn ytdlp_gives_the_title_length_and_media_in_one_run() {
        let stub = Stub::new(&format!("{META_OK}\ncat \"$D/tone.wav\""));
        let url = "https://www.youtube.com/watch?v=abc&list=PL1;echo pwned";
        let mut titles = Vec::new();
        let parsed = MediaUrl::parse(url).unwrap();
        let f = fetch(&parsed, &stub.opts(), |p| titles.push(p.title.clone()))
            .await
            .unwrap();
        assert_eq!(std::fs::read(f.path()).unwrap(), wav(4800));
        assert_eq!(f.title(), Some("Stub Song"));
        assert_eq!(f.duration_ms(), Some(3250));
        assert!(titles.contains(&Some("Stub Song".into())), "{titles:?}");
        let args = stub.args();
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(
            args.last().map(String::as_str),
            Some(parsed_url(url).as_str())
        );
        assert!(!stub.path().join("pwned").exists());
    }

    /// A short download can close stdout before yt-dlp writes its metadata line. The title still
    /// reaches the progress callback, once the line is read.
    #[tokio::test]
    async fn ytdlp_reports_a_title_that_comes_after_the_media() {
        let stub = Stub::new(
            r#"cat "$D/tone.wav"
exec >&-
sleep 0.2
echo 'audiomosh-meta {"title": "Late Song", "ext": "wav"}' >&2"#,
        );
        let mut seen = Vec::new();
        let f = fetch(
            &MediaUrl::parse("https://example.com/late").unwrap(),
            &stub.opts(),
            |p| seen.push((p.title.clone(), p.bytes)),
        )
        .await
        .unwrap();
        assert_eq!(f.title(), Some("Late Song"));
        let last = seen.last().cloned();
        assert_eq!(
            last,
            Some((Some("Late Song".into()), wav(4800).len() as u64)),
            "{seen:?}"
        );
    }

    fn parsed_url(s: &str) -> String {
        url::Url::parse(s).unwrap().to_string()
    }

    #[tokio::test]
    async fn a_live_stream_is_refused_and_ytdlp_is_stopped() {
        // A helper of its own, as yt-dlp starts Deno and ffmpeg, which must end with it.
        let stub = Stub::new(
            r#"sleep 30 &
echo $! > "$D/helper"
echo 'audiomosh-meta {"title": "Live", "is_live": true}' >&2
sleep 30"#,
        );
        let started = std::time::Instant::now();
        let err = get_with(&stub, "https://example.com/live")
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::Live), "{err:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        let helper = std::fs::read_to_string(stub.path().join("helper")).unwrap();
        let helper = helper.trim();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while running(helper) {
            assert!(
                std::time::Instant::now() < deadline,
                "yt-dlp's helper {helper} still runs"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Whether a process runs. A zombie waiting for its reaper has ended.
    fn running(pid: &str) -> bool {
        let out = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        let stat = stat.trim();
        !stat.is_empty() && !stat.starts_with('Z')
    }

    async fn get_with(stub: &Stub, url: &str) -> Result<mosh_engine::fetch::Fetched, FetchError> {
        fetch(&MediaUrl::parse(url).unwrap(), &stub.opts(), |_| {}).await
    }

    #[tokio::test]
    async fn a_playlist_is_refused() {
        let stub = Stub::new(
            "echo 'audiomosh-meta {\"title\": \"One\", \"playlist_index\": 1}' >&2\ncat \"$D/tone.wav\"",
        );
        let err = get_with(&stub, "https://example.com/playlist?list=x")
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::Playlist), "{err:?}");
    }

    #[tokio::test]
    async fn endless_output_stops_at_the_cap() {
        let stub = Stub::new("exec cat /dev/zero");
        let opts = FetchOptions {
            max_bytes: 1024 * 1024,
            ..stub.opts()
        };
        let err = fetch(
            &MediaUrl::parse("https://example.com/x").unwrap(),
            &opts,
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, FetchError::TooLarge), "{err:?}");
    }

    #[tokio::test]
    async fn a_failure_shows_ytdlps_error_without_the_query() {
        let stub = Stub::new(
            "echo 'ERROR: [generic] Unable to download https://example.com/v?token=s3cret: HTTP Error 403' >&2\nexit 1",
        );
        let err = get_with(&stub, "https://example.com/v?token=s3cret")
            .await
            .unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, FetchError::YtDlp(_)), "{err:?}");
        assert!(
            text.contains("HTTP Error 403") && !text.contains("s3cret"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_silent_ytdlp_ends_at_the_deadline() {
        let stub = Stub::new("exec sleep 30");
        let opts = FetchOptions {
            total_timeout: Duration::from_millis(500),
            ..stub.opts()
        };
        let err = fetch(
            &MediaUrl::parse("https://example.com/x").unwrap(),
            &opts,
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, FetchError::Timeout), "{err:?}");
    }

    #[tokio::test]
    async fn no_output_and_no_error_is_empty() {
        let stub = Stub::new("exit 0");
        let err = get_with(&stub, "https://example.com/x").await.unwrap_err();
        assert!(matches!(err, FetchError::Empty), "{err:?}");
    }

    const YT: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
    const ASKS: &str = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm your age. This video may be inappropriate for some users. Use --cookies-from-browser or --cookies for the authentication. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp  for how to manually pass cookies.";

    /// A stub for the sign-in tests. Each run writes its arguments to `run-<n>`. A run with
    /// `--cookies-from-browser` ends as `with_cookies` says, any other run as `without`.
    fn counting(without: &str, with_cookies: &str) -> Stub {
        let n = r#"n=$(ls "$D" | grep -c '^run-'); n=$((n+1)); printf '%s\n' "$@" > "$D/run-$n""#;
        Stub::new(&format!(
            "{n}\ncase \"$*\" in\n*--cookies-from-browser*)\n{with_cookies}\n;;\n*)\n{without}\n;;\nesac"
        ))
    }

    fn say(line: &str) -> String {
        format!("echo '{line}' >&2\nexit 1")
    }

    fn runs(stub: &Stub) -> Vec<Vec<String>> {
        let mut n = 1;
        let mut all = Vec::new();
        while let Ok(t) = std::fs::read_to_string(stub.path().join(format!("run-{n}"))) {
            all.push(t.lines().map(String::from).collect());
            n += 1;
        }
        all
    }

    fn cookies_of(run: &[String]) -> Vec<&str> {
        run.iter()
            .enumerate()
            .filter(|(_, a)| *a == "--cookies-from-browser")
            .map(|(i, _)| run[i + 1].as_str())
            .collect()
    }

    fn signing_in(stub: &Stub, browser: Option<Browser>) -> FetchOptions {
        FetchOptions {
            sign_in: browser,
            ..stub.opts()
        }
    }

    #[tokio::test]
    async fn a_sign_in_error_with_the_switch_off_asks_for_the_switch() {
        let stub = counting(&say(ASKS), "cat \"$D/tone.wav\"");
        let err = get_with(&stub, YT).await.unwrap_err();
        assert!(matches!(err, FetchError::NeedSignIn), "{err:?}");
        assert_eq!(
            err.to_string(),
            "YouTube asks for a sign-in for this video. Turn on Use my browser's YouTube sign-in in Settings, Library, YouTube links."
        );
        assert!(!err.to_string().contains("--cookies") && !err.to_string().contains("http"));
        assert_eq!(runs(&stub).len(), 1);
    }

    #[tokio::test]
    async fn with_the_switch_on_the_browser_is_used_on_a_second_run_only() {
        for (browser, name) in [(Browser::Firefox, "firefox"), (Browser::Chrome, "chrome")] {
            let ok = format!("{META_OK}\ncat \"$D/tone.wav\"");
            let stub = counting(&say(ASKS), &ok);
            let opts = signing_in(&stub, Some(browser));
            let f = fetch(&MediaUrl::parse(YT).unwrap(), &opts, |_| {})
                .await
                .unwrap();
            assert_eq!(std::fs::read(f.path()).unwrap(), wav(4800));
            assert_eq!(f.title(), Some("Stub Song"));
            let runs = runs(&stub);
            assert_eq!(runs.len(), 2);
            assert!(cookies_of(&runs[0]).is_empty());
            assert_eq!(cookies_of(&runs[1]), [name]);
            assert_eq!(runs[1].last().map(String::as_str), Some(YT));
        }
    }

    #[tokio::test]
    async fn a_failed_sign_in_run_gives_plain_words_and_leaks_nothing() {
        let cases = [
            (
                "ERROR: could not find firefox cookies database in /home/alice/.mozilla/firefox",
                "yt-dlp could not read Firefox's cookies.",
            ),
            (
                ASKS,
                "YouTube still asks for a sign-in. Sign in to YouTube in Firefox",
            ),
            (
                "ERROR: [youtube] dQw4w9WgXcQ: Video unavailable. This video is private",
                "YouTube did not play this video for your account in Firefox.",
            ),
        ];
        for (line, start) in cases {
            let stub = counting(&say(ASKS), &say(line));
            let opts = signing_in(&stub, Some(Browser::Firefox));
            let err = fetch(&MediaUrl::parse(YT).unwrap(), &opts, |_| {})
                .await
                .unwrap_err();
            let text = err.to_string();
            assert!(matches!(err, FetchError::SignIn(..)), "{err:?}");
            assert!(text.starts_with(start), "{text}");
            assert!(
                !text.contains("alice") && !text.contains("--cookies"),
                "{text}"
            );
            assert_eq!(runs(&stub).len(), 2, "{line}");
        }
    }

    #[tokio::test]
    async fn a_download_that_fails_after_the_sign_in_worked_does_not_blame_the_cookies() {
        let cut = format!(
            "{META_OK}\nhead -c 100 \"$D/tone.wav\"\n{}",
            say("ERROR: unable to download video data: HTTP Error 403: Forbidden")
        );
        let stub = counting(&say(ASKS), &cut);
        let opts = signing_in(&stub, Some(Browser::Firefox));
        let err = fetch(&MediaUrl::parse(YT).unwrap(), &opts, |_| {})
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Firefox's sign-in worked, but the download did not finish. Add the link again."
        );
        assert_eq!(runs(&stub).len(), 2);
    }

    #[tokio::test]
    async fn cookies_are_not_tried_for_a_link_that_is_not_youtube() {
        let stub = counting(&say(ASKS), "cat \"$D/tone.wav\"");
        let opts = signing_in(&stub, Some(Browser::Firefox));
        let err = fetch(
            &MediaUrl::parse("https://example.com/watch").unwrap(),
            &opts,
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, FetchError::YtDlp(_)), "{err:?}");
        let runs = runs(&stub);
        assert_eq!(runs.len(), 1);
        assert!(cookies_of(&runs[0]).is_empty());
    }

    #[tokio::test]
    async fn cookies_are_not_tried_when_youtube_asks_for_no_sign_in() {
        let stub = counting(
            &say("ERROR: [youtube] dQw4w9WgXcQ: Video unavailable. This video is private"),
            "cat \"$D/tone.wav\"",
        );
        let opts = signing_in(&stub, Some(Browser::Firefox));
        let err = fetch(&MediaUrl::parse(YT).unwrap(), &opts, |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::YtDlp(_)), "{err:?}");
        assert_eq!(runs(&stub).len(), 1);
    }
}
