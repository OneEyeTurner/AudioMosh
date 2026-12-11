#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use mosh_engine::fetch::search::{Length, MAX_HITS, SearchError, SearchQuery, search};
use mosh_engine::fetch::{FetchOptions, YtDlp};

struct Stub {
    dir: tempfile::TempDir,
}

impl Stub {
    fn new(script: &str) -> Stub {
        let dir = tempfile::tempdir().unwrap();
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
            proxy: false,
            ..FetchOptions::default()
        }
    }

    fn args(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.path().join("args")).unwrap();
        text.lines().map(String::from).collect()
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    async fn search(
        &self,
        words: &str,
    ) -> Result<Vec<mosh_engine::fetch::search::Hit>, SearchError> {
        self.search_within(words, Duration::from_secs(10)).await
    }

    async fn search_within(
        &self,
        words: &str,
        limit: Duration,
    ) -> Result<Vec<mosh_engine::fetch::search::Hit>, SearchError> {
        search(&SearchQuery::parse(words).unwrap(), &self.opts(), limit).await
    }
}

fn hit(n: u32) -> String {
    format!(
        r#"echo 'audiomosh-hit {{"id": "vid{n:08}", "title": "Song {n}", "channel": "Band", "duration": {}}}'"#,
        100 + n
    )
}

fn hits(range: std::ops::RangeInclusive<u32>) -> String {
    range.map(hit).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn three_hits_come_back_in_order_and_the_words_are_one_argument() {
    let stub = Stub::new(&hits(1..=3));
    let words = "-x; touch pwned $(touch pwned2)";
    let found = stub.search(words).await.unwrap();
    let titles: Vec<_> = found.iter().map(|h| h.title.as_str()).collect();
    assert_eq!(titles, ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(found[0].id.as_str(), "vid00000001");
    assert_eq!(found[0].channel.as_deref(), Some("Band"));
    assert_eq!(found[0].length, Length::Ms(101_000));
    let args = stub.args();
    assert_eq!(args[args.len() - 2], "--");
    assert_eq!(args[args.len() - 1], format!("ytsearch3:{words}"));
    assert_eq!(args.iter().filter(|a| *a == "--").count(), 1);
    for name in ["pwned", "pwned2"] {
        assert!(
            !stub.path().join(name).exists(),
            "{name} in the stub's folder"
        );
        assert!(!Path::new(name).exists(), "{name} in the current folder");
    }
}

#[tokio::test]
async fn words_that_look_like_options_stay_inside_the_search() {
    let stub = Stub::new(&hit(1));
    stub.search("--exec rm -rf ~").await.unwrap();
    let args = stub.args();
    assert_eq!(args.last().unwrap(), "ytsearch3:--exec rm -rf ~");
    assert!(!args.iter().any(|a| a == "--exec"));
}

#[tokio::test]
async fn a_search_never_reads_a_browsers_cookies() {
    let stub = Stub::new(&hit(1));
    let opts = FetchOptions {
        sign_in: Some(mosh_engine::fetch::Browser::Firefox),
        ..stub.opts()
    };
    search(
        &SearchQuery::parse("songs").unwrap(),
        &opts,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    assert!(!stub.args().iter().any(|a| a.contains("cookies")));
}

#[tokio::test]
async fn a_fourth_and_fifth_hit_are_not_returned() {
    let stub = Stub::new(&hits(1..=5));
    let found = stub.search("songs").await.unwrap();
    assert_eq!(found.len(), MAX_HITS);
    assert_eq!(found[2].title, "Song 3");
}

#[tokio::test]
async fn lines_that_are_not_hits_are_skipped() {
    let stub = Stub::new(&format!(
        "echo 'WARNING: slow'\necho 'audiomosh-hit not json'\necho '{{\"id\": \"vid00000009\", \"title\": \"No marker\"}}'\n{}",
        hit(2)
    ));
    let found = stub.search("songs").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Song 2");
}

#[tokio::test]
async fn endless_hits_stop_at_three_and_ytdlp_is_ended() {
    let stub = Stub::new(
        r#"n=0
while :; do
  n=$((n + 1))
  printf 'audiomosh-hit {"id": "vid%08d", "title": "Again"}\n' "$n"
done"#,
    );
    let started = Instant::now();
    let found = stub.search("songs").await.unwrap();
    assert_eq!(found.len(), MAX_HITS);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_repeated_id_is_one_hit() {
    let stub = Stub::new(r#"exec yes 'audiomosh-hit {"id": "vid00000001", "title": "Again"}'"#);
    let started = Instant::now();
    let found = stub.search("songs").await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn endless_noise_stops_at_the_line_cap_with_no_hits() {
    let stub = Stub::new("exec yes noise");
    let started = Instant::now();
    assert!(stub.search("songs").await.unwrap().is_empty());
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn endless_output_without_a_line_break_ends_at_the_limit() {
    let stub = Stub::new("exec cat /dev/zero");
    let started = Instant::now();
    let err = stub
        .search_within("songs", Duration::from_millis(500))
        .await
        .unwrap_err();
    assert!(matches!(err, SearchError::Timeout(_)), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_silent_ytdlp_ends_at_the_limit_and_its_helper_is_stopped() {
    let stub = Stub::new(
        r#"sleep 30 &
echo $! > "$D/helper"
sleep 30"#,
    );
    let started = Instant::now();
    let err = stub
        .search_within("songs", Duration::from_millis(500))
        .await
        .unwrap_err();
    assert!(
        matches!(err, SearchError::Timeout(d) if d == Duration::from_millis(500)),
        "{err:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    let helper = std::fs::read_to_string(stub.path().join("helper")).unwrap();
    let helper = helper.trim();
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(helper) {
        assert!(
            Instant::now() < deadline,
            "yt-dlp's helper {helper} still runs"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A zombie waiting for its reaper has ended.
fn running(pid: &str) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[tokio::test]
async fn a_failure_shows_ytdlps_error_without_the_query() {
    let stub = Stub::new(
        "echo 'WARNING: first' >&2\necho 'ERROR: [youtube:search] Unable to download https://www.youtube.com/results?token=s3cret: HTTP Error 429' >&2\nexit 1",
    );
    let err = stub.search("songs").await.unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, SearchError::YtDlp(_)), "{err:?}");
    assert!(
        text.starts_with("yt-dlp: ") && text.contains("HTTP Error 429") && !text.contains("s3cret"),
        "{text}"
    );
}

#[tokio::test]
async fn a_failure_with_no_message_says_the_exit_code() {
    let stub = Stub::new("exit 3");
    let err = stub.search("songs").await.unwrap_err();
    assert_eq!(err.to_string(), "yt-dlp: it stopped with exit code 3");
}

#[tokio::test]
async fn hits_already_read_win_over_a_failing_exit() {
    let stub = Stub::new(&format!("{}\necho 'ERROR: late' >&2\nexit 1", hit(1)));
    assert_eq!(stub.search("songs").await.unwrap().len(), 1);
}

#[tokio::test]
async fn no_result_is_an_empty_list() {
    let stub = Stub::new("exit 0");
    assert!(stub.search("songs").await.unwrap().is_empty());
}

#[tokio::test]
async fn without_ytdlp_the_search_asks_for_it() {
    let opts = FetchOptions {
        ytdlp: YtDlp::Off,
        proxy: false,
        ..FetchOptions::default()
    };
    let q = SearchQuery::parse("songs").unwrap();
    let err = search(&q, &opts, Duration::from_secs(5)).await.unwrap_err();
    assert!(matches!(err, SearchError::NeedYtDlp), "{err:?}");
}
