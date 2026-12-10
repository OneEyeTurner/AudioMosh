//! YouTube search through `yt-dlp`, for the queue's link box.
//!
//! The words are one argument after `--`, with no shell. What yt-dlp prints is parsed here, with
//! limits, and the watch link is built from the video id: a URL in its output is never used.
//! Nothing here goes on the wire, and the words are never logged.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use mosh_core::playing::Art;
use mosh_core::wire::{MAX_LABEL_CHARS, MAX_TITLE_CHARS, clean_text};
use serde_json::Value;
use thiserror::Error;
use tokio::io::BufReader;
use tokio::sync::mpsc;

use super::tree::Tree;
use super::ytdlp::{Program, command, message, next_line, read_stderr, runtime_args, spawn};
use super::{FetchOptions, is_video_id};
use crate::playing::art;

/// A person types fewer. Longer input is refused, not cut, so the search is what was typed.
pub const MAX_QUERY_CHARS: usize = 200;
pub const MAX_HITS: usize = 3;
/// Channel names are labels.
pub const MAX_CHANNEL_CHARS: usize = MAX_LABEL_CHARS;
/// A real search took 1.3 s, the median of five on 2026-12-10 (`tests/search_live.rs`). The
/// standalone yt-dlp unpacks itself first, and a slow network takes longer.
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Stdout lines read before the search gives up on finding more hits.
const MAX_LINES: usize = 64;
/// Prefixes each hit on stdout, so a warning or a stray line never passes for one.
const HIT: &str = "audiomosh-hit ";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum QueryError {
    #[error("Type some words to search for.")]
    Empty,
    #[error("Search for at most {MAX_QUERY_CHARS} characters.")]
    TooLong,
}

/// What a member typed, cleaned. Its `Debug` never shows the words.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchQuery(String);

impl SearchQuery {
    /// Control characters and the characters `clean_text` drops are removed, runs of whitespace
    /// become one space, the ends are trimmed. A line break between two words is a space, so the
    /// words stay apart.
    pub fn parse(input: &str) -> Result<SearchQuery, QueryError> {
        let spaced: String = input
            .chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .collect();
        let cleaned = clean_text(&spaced, usize::MAX);
        let words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        match words.chars().count() {
            0 => Err(QueryError::Empty),
            n if n > MAX_QUERY_CHARS => Err(QueryError::TooLong),
            _ => Ok(SearchQuery(words)),
        }
    }
}

impl std::fmt::Debug for SearchQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SearchQuery({} chars)", self.0.chars().count())
    }
}

/// A YouTube video id, the same rule `MediaUrl::library_key` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoId(String);

impl VideoId {
    pub fn parse(s: &str) -> Option<VideoId> {
        is_video_id(s).then(|| VideoId(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    Ms(u32),
    /// Live now or not started: cannot be queued.
    Live,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub id: VideoId,
    /// Cleaned with `clean_text(_, MAX_TITLE_CHARS)`, never empty.
    pub title: String,
    /// `channel`, else `uploader`, cleaned to [`MAX_CHANNEL_CHARS`]. None when empty.
    pub channel: Option<String>,
    pub length: Length,
}

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("Search needs yt-dlp, which is not installed.")]
    NeedYtDlp,
    #[error("The search took longer than {} seconds. Try again, or paste a link.", .0.as_secs())]
    Timeout(Duration),
    #[error("yt-dlp: {0}")]
    YtDlp(String),
}

/// The fixed arguments, then `--` and the words as one argument. A query that starts with `-`
/// stays inside `ytsearch<n>:`, so yt-dlp never reads it as an option.
fn args(query: &SearchQuery, deno: Option<&Path>) -> Vec<OsString> {
    let print = format!("{HIT}%(.{{id,title,channel,uploader,duration,live_status}})j");
    let fixed = [
        "--ignore-config",
        "--no-progress",
        "--socket-timeout",
        "10",
        "--flat-playlist",
        "--simulate",
        "--print",
        &print,
    ]
    .map(OsString::from);
    fixed
        .into_iter()
        .chain(runtime_args(deno))
        .chain([
            "--".into(),
            format!("ytsearch{MAX_HITS}:{}", query.0).into(),
        ])
        .collect()
}

/// One stdout line, read leniently: yt-dlp leaves out a field it has no value for.
fn parse_hit(line: &str) -> Option<Hit> {
    let json: Value = serde_json::from_str(line.strip_prefix(HIT)?.trim()).ok()?;
    let text = |k: &str, max| {
        json.get(k)
            .and_then(Value::as_str)
            .map(|t| clean_text(t, max))
            .filter(|t| !t.is_empty())
    };
    let id = VideoId::parse(json.get("id")?.as_str()?)?;
    let title = text("title", MAX_TITLE_CHARS)?;
    let channel =
        text("channel", MAX_CHANNEL_CHARS).or_else(|| text("uploader", MAX_CHANNEL_CHARS));
    let live = matches!(
        json.get("live_status").and_then(Value::as_str),
        Some("is_live" | "is_upcoming")
    );
    let ms = json
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)
        .and_then(|s| u32::try_from((s * 1000.0) as u64).ok());
    let length = match (live, ms) {
        (true, _) => Length::Live,
        (false, Some(ms)) => Length::Ms(ms),
        (false, None) => Length::Unknown,
    };
    Some(Hit {
        id,
        title,
        channel,
        length,
    })
}

/// Runs yt-dlp once and returns at most [`MAX_HITS`] hits, in yt-dlp's order. No download.
/// Dropping the future ends yt-dlp and every process it started. `limit` is [`SEARCH_TIMEOUT`]
/// in the app.
pub async fn search(
    query: &SearchQuery,
    opts: &FetchOptions,
    limit: Duration,
) -> Result<Vec<Hit>, SearchError> {
    tokio::time::timeout(limit, run(query, opts))
        .await
        .map_err(|_| SearchError::Timeout(limit))?
}

async fn run(query: &SearchQuery, opts: &FetchOptions) -> Result<Vec<Hit>, SearchError> {
    let program = Program::choose(opts).await.ok_or(SearchError::NeedYtDlp)?;
    let mut cmd = command(&program, args(query, program.deno()));
    let mut child = spawn(&mut cmd)
        .await
        .map_err(|e| SearchError::YtDlp(format!("cannot start it: {e}")))?;
    // Declared after `child`, so on every return it ends the tree before `child` is dropped.
    let tree = Tree::new(child.id());
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(SearchError::YtDlp("no output pipes".into()));
    };
    // Nothing reads metadata here: the receiver is gone, so `read_stderr` only keeps its errors.
    let (meta_tx, _) = mpsc::channel(1);
    let stderr_task = tokio::spawn(read_stderr(stderr, meta_tx));
    let mut out = BufReader::new(stdout);
    let mut hits = Vec::new();
    let mut lines = 0;
    while let Some((line, ended)) = next_line(&mut out).await {
        lines += 1;
        // The page keys a row by its id, so an id seen before is no new hit.
        if let Some(hit) = parse_hit(&line)
            && hits.iter().all(|h: &Hit| h.id != hit.id)
        {
            hits.push(hit);
        }
        if hits.len() >= MAX_HITS || lines >= MAX_LINES {
            // The tree ends with this function, and the pipes with it.
            stderr_task.abort();
            return Ok(hits);
        }
        if ended {
            break;
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|e| SearchError::YtDlp(e.to_string()))?;
    tree.exited();
    let (error, warning) = stderr_task.await.unwrap_or_default();
    if hits.is_empty() && !status.success() {
        let with_deno = program.deno().is_some();
        let why = message(error, warning, status.code(), with_deno);
        return Err(SearchError::YtDlp(why));
    }
    Ok(hits)
}

fn thumbnail_url(id: &VideoId) -> String {
    format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", id.0)
}

/// The video's thumbnail as room-format art, encoded again by AudioMosh. `None` on any failure.
pub async fn thumbnail(id: &VideoId) -> Option<Art> {
    let bytes = art::fetch(&thumbnail_url(id)).await.ok()?;
    tokio::task::spawn_blocking(move || art::encode(&bytes))
        .await
        .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::MediaUrl;

    fn hit(json: &str) -> Option<Hit> {
        parse_hit(&format!("{HIT}{json}"))
    }

    fn strings(a: Vec<OsString>) -> Vec<String> {
        a.into_iter().map(|s| s.into_string().unwrap()).collect()
    }

    fn query(s: &str) -> SearchQuery {
        SearchQuery::parse(s).unwrap()
    }

    #[test]
    fn a_hit_is_read_from_its_line() {
        let h = hit(
            r#"{"id": "dQw4w9WgXcQ", "title": "Never Gonna Give You Up", "channel": "Rick Astley", "uploader": "Other", "duration": 214}"#,
        )
        .unwrap();
        assert_eq!(h.id.as_str(), "dQw4w9WgXcQ");
        assert_eq!(h.title, "Never Gonna Give You Up");
        assert_eq!(h.channel.as_deref(), Some("Rick Astley"));
        assert_eq!(h.length, Length::Ms(214_000));
    }

    #[test]
    fn the_channel_falls_back_to_the_uploader_and_may_be_missing() {
        let h = hit(r#"{"id": "dQw4w9WgXcQ", "title": "T", "channel": " ", "uploader": "Up"}"#);
        assert_eq!(h.unwrap().channel.as_deref(), Some("Up"));
        let h = hit(r#"{"id": "dQw4w9WgXcQ", "title": "T"}"#).unwrap();
        assert_eq!((h.channel, h.length), (None, Length::Unknown));
    }

    #[test]
    fn text_is_cleaned_and_cut() {
        let long = "é".repeat(300);
        let h = hit(&format!(
            r#"{{"id": "dQw4w9WgXcQ", "title": "{long}", "channel": "{long}"}}"#
        ))
        .unwrap();
        assert_eq!(h.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(h.channel.unwrap().chars().count(), MAX_CHANNEL_CHARS);
        let h = hit(r#"{"id": "dQw4w9WgXcQ", "title": "So\u202e\u0007ng"}"#).unwrap();
        assert_eq!(h.title, "Song");
        assert_eq!(
            hit(r#"{"id": "dQw4w9WgXcQ", "title": "\u2028 \u0007"}"#),
            None
        );
        assert_eq!(hit(r#"{"id": "dQw4w9WgXcQ"}"#), None);
    }

    #[test]
    fn a_bad_id_or_a_bad_line_is_no_hit() {
        for id in ["short", "dQw4w9WgXcQx", "dQw4w9WgX/Q", "dQw4w9WgX Q", ""] {
            assert_eq!(
                hit(&format!(r#"{{"id": "{id}", "title": "T"}}"#)),
                None,
                "{id}"
            );
        }
        assert_eq!(hit(r#"{"id": 12345678901, "title": "T"}"#), None);
        assert_eq!(hit("not json"), None);
        assert_eq!(hit("[1, 2]"), None);
        assert_eq!(hit("null"), None);
        let no_marker = r#"{"id": "dQw4w9WgXcQ", "title": "T"}"#;
        assert_eq!(parse_hit(no_marker), None);
        assert_eq!(parse_hit(&format!("WARNING: {HIT}{no_marker}")), None);
    }

    #[test]
    fn a_url_in_the_output_is_never_used() {
        let h = hit(
            r#"{"id": "dQw4w9WgXcQ", "title": "T", "url": "https://evil.test/x", "webpage_url": "https://evil.test/y"}"#,
        )
        .unwrap();
        assert_eq!(
            h.id.watch_url(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(hit(r#"{"id": "https://evil.test/", "title": "T"}"#), None);
    }

    #[test]
    fn length_is_live_or_a_duration_that_fits() {
        let len = |extra: &str| {
            hit(&format!(
                r#"{{"id": "dQw4w9WgXcQ", "title": "T", {extra}}}"#
            ))
            .unwrap()
            .length
        };
        assert_eq!(len(r#""live_status": "is_live""#), Length::Live);
        assert_eq!(len(r#""live_status": "is_upcoming""#), Length::Live);
        assert_eq!(
            len(r#""live_status": "is_live", "duration": 60"#),
            Length::Live,
            "live wins over a duration"
        );
        assert_eq!(
            len(r#""live_status": "not_live", "duration": 61.5"#),
            Length::Ms(61_500)
        );
        assert_eq!(len(r#""duration": 0"#), Length::Unknown);
        assert_eq!(len(r#""duration": -5"#), Length::Unknown);
        assert_eq!(len(r#""duration": "214""#), Length::Unknown);
        assert_eq!(len(r#""duration": 1e300"#), Length::Unknown);
        assert_eq!(
            len(r#""duration": 5000000"#),
            Length::Unknown,
            "too long for u32 ms"
        );
    }

    #[test]
    fn words_are_cleaned_and_limited() {
        assert_eq!(
            query("  never \t gonna\n\ngive\r\nyou up ").0,
            "never gonna give you up"
        );
        assert_eq!(query("a\u{0}b\u{7}c\u{202e}d").0, "abcd");
        assert_eq!(query("a\u{0} b").0, "a b");
        assert_eq!(SearchQuery::parse(""), Err(QueryError::Empty));
        assert_eq!(
            SearchQuery::parse(" \n\t\u{0}\u{202e} "),
            Err(QueryError::Empty)
        );
        assert!(SearchQuery::parse(&"é".repeat(MAX_QUERY_CHARS)).is_ok());
        assert_eq!(
            SearchQuery::parse(&"é".repeat(MAX_QUERY_CHARS + 1)),
            Err(QueryError::TooLong)
        );
        let padded = format!("{}x{}", " ".repeat(500), " ".repeat(500));
        assert_eq!(query(&padded).0, "x", "length counts what is searched");
    }

    #[test]
    fn debug_never_shows_the_words() {
        let q = query("my secret words");
        let shown = format!("{q:?} {:?}", Some(&q));
        assert!(
            !shown.contains("secret") && shown.contains("15 chars"),
            "{shown}"
        );
    }

    #[test]
    fn the_words_are_one_argument_after_the_fixed_ones() {
        for words in [
            "never gonna",
            "-x; touch pwned $(touch pwned2)",
            "--exec rm -rf ~",
            "--",
        ] {
            let a = strings(args(&query(words), None));
            assert_eq!(a.iter().filter(|s| *s == "--").count(), 1, "{words}");
            let n = a.len();
            assert_eq!(a[n - 2], "--");
            assert_eq!(a[n - 1], format!("ytsearch3:{words}"));
        }
        let a = strings(args(&query("x"), None));
        for flag in [
            "--ignore-config",
            "--flat-playlist",
            "--simulate",
            "--no-progress",
        ] {
            assert!(a.iter().any(|s| s == flag), "{flag}");
        }
        assert!(!a.iter().any(|s| s == "-o" || s == "--no-simulate"));
        let p = a.iter().position(|s| s == "--print").unwrap();
        assert!(
            a[p + 1].starts_with("audiomosh-hit %(.{id,title,"),
            "{}",
            a[p + 1]
        );
        assert!(!a.iter().any(|s| s.contains("js-runtimes")));
    }

    #[test]
    fn only_the_managed_copy_gets_the_deno_arguments() {
        let deno = Path::new("/tools/deno");
        let a = strings(args(&query("x"), Some(deno)));
        let r = a.iter().position(|s| s == "--no-js-runtimes").unwrap();
        assert_eq!(a[r + 1], "--js-runtimes");
        assert_eq!(a[r + 2], "deno:/tools/deno");
        assert_eq!(a.len(), strings(args(&query("x"), None)).len() + 3);
        assert_eq!(a[a.len() - 2..], ["--", "ytsearch3:x"]);
    }

    #[test]
    fn the_thumbnail_comes_from_youtubes_image_host_by_id() {
        let id = VideoId::parse("dQw4w9WgXcQ").unwrap();
        assert_eq!(
            thumbnail_url(&id),
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/mqdefault.jpg"
        );
    }

    #[test]
    fn a_watch_link_is_one_the_queue_accepts() {
        let id = VideoId::parse("dQw4w9WgXcQ").unwrap();
        let url = MediaUrl::parse(&id.watch_url()).unwrap();
        assert_eq!(url.library_key(), "youtube:dQw4w9WgXcQ");
        assert_eq!(VideoId::parse("not an id"), None);
    }
}
