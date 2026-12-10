//! Searches YouTube with the real yt-dlp. Needs the internet and a yt-dlp on `PATH`, so it is
//! ignored by default:
//!
//! `cargo test -p mosh-engine --test search_live -- --ignored --nocapture`
//!
//! It plays no sound and writes no file. It prints how long each search took.

use std::time::{Duration, Instant};

use mosh_engine::fetch::search::{SEARCH_TIMEOUT, SearchQuery, search};
use mosh_engine::fetch::{FetchOptions, YtDlp, find_ytdlp};

const WORDS: &str = "never gonna give you up";
const RUNS: usize = 5;

#[tokio::test]
#[ignore = "searches YouTube"]
async fn the_real_ytdlp_finds_up_to_three_videos_and_how_long_it_takes() {
    let ytdlp = find_ytdlp().expect("install yt-dlp and put it on PATH to run this test");
    let opts = FetchOptions {
        ytdlp: YtDlp::At(ytdlp),
        ..FetchOptions::default()
    };
    let query = SearchQuery::parse(WORDS).unwrap();
    let mut times: Vec<Duration> = Vec::new();
    for run in 1..=RUNS {
        let started = Instant::now();
        let hits = search(&query, &opts, SEARCH_TIMEOUT).await.unwrap();
        let took = started.elapsed();
        eprintln!("search {run}: {} ms, {} hits", took.as_millis(), hits.len());
        if run == 1 {
            for h in &hits {
                eprintln!(
                    "  {} {:?} by {:?}, {:?}",
                    h.id.as_str(),
                    h.title,
                    h.channel,
                    h.length
                );
            }
        }
        assert!((1..=3).contains(&hits.len()), "{} hits", hits.len());
        times.push(took);
    }
    times.sort();
    eprintln!("median: {} ms", times[RUNS / 2].as_millis());
}
