use super::*;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use mosh_audio::capture::AppMatch;

/// A player whose answer the test sets.
#[derive(Default)]
struct Fake {
    now: Mutex<Option<Found>>,
    /// Where the player stands, and when that was so: it runs on from there while it plays.
    timeline: Mutex<Option<(Timeline, Instant)>>,
    fail: AtomicBool,
    /// While set, a read does not answer, for at most 2 s.
    held: AtomicBool,
    reads: AtomicUsize,
    loads: AtomicUsize,
    fetches: AtomicUsize,
}

impl Fake {
    fn play(&self, title: &str, art: Option<ArtRef>) {
        *self.now.lock().unwrap() = Some(Found {
            title: title.into(),
            artist: "Ann".into(),
            art,
            paused: false,
        });
    }
    /// The player holds what it plays paused, or plays it again.
    fn pause(&self, paused: bool) {
        if let Some(f) = self.now.lock().unwrap().as_mut() {
            f.paused = paused;
        }
    }
    fn stop(&self) {
        *self.now.lock().unwrap() = None;
    }
    /// The player stands `position_ms` into a track of `length_ms` from now, at `rate`.
    fn at(&self, position_ms: u64, length_ms: u64, rate: f64) {
        let t = Timeline::new(position_ms as f64, length_ms as f64, rate).unwrap();
        *self.timeline.lock().unwrap() = Some((t, Instant::now()));
    }
    /// The player says no more where it stands.
    fn untimed(&self) {
        *self.timeline.lock().unwrap() = None;
    }
}

fn png() -> Vec<u8> {
    use image::ImageEncoder;
    let img = image::RgbImage::from_pixel(300, 300, image::Rgb([200, 30, 90]));
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&img, 300, 300, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

impl Reader for Arc<Fake> {
    fn read(&self, target: &Target) -> Result<Option<Found>, PlayingError> {
        Ok(self.now(target)?.map(|n| n.song))
    }
    fn now(&self, _: &Target) -> Result<Option<Now>, PlayingError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let start = Instant::now();
        while self.held.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(2));
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(PlayingError::Backend("no bus".into()));
        }
        let Some(song) = self.now.lock().unwrap().clone() else {
            return Ok(None);
        };
        let timeline = self.timeline.lock().unwrap().map(|(t, since)| {
            let ran = if song.paused {
                0
            } else {
                (since.elapsed().as_millis() as f64 * t.rate) as u64
            };
            Timeline {
                position_ms: (t.position_ms + ran).min(t.length_ms),
                ..t
            }
        });
        Ok(Some(Now { song, timeline }))
    }
    fn load_art(&self, art: &ArtRef) -> Result<Vec<u8>, PlayingError> {
        let before = self.loads.fetch_add(1, Ordering::SeqCst);
        match art {
            ArtRef::AppleScript(_) => Ok(png()),
            // A session that sets its thumbnail after its title has none on the first load.
            ArtRef::Smtc { .. } if before == 0 => Err(PlayingError::Backend("not yet".into())),
            ArtRef::Smtc { .. } => Ok(png()),
            _ => Err(PlayingError::Backend("missing".into())),
        }
    }
    fn fetch(&self, url: String) -> BoxFuture<Result<Vec<u8>, String>> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            match url.as_str() {
                "https://art/ok" => Ok(png()),
                "https://art/slow" => {
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    Ok(png())
                }
                _ => Err("404".into()),
            }
        })
    }
}

/// What the room heard, and whether it hears.
#[derive(Default)]
struct Room {
    heard: Mutex<Vec<(SourceId, Option<Playing>)>>,
    /// Each progress, and the song the room showed when it came.
    progress: Mutex<Vec<(Option<Progress>, Option<String>)>>,
    busy: AtomicBool,
}

impl Room {
    fn titles(&self) -> Vec<Option<String>> {
        let heard = self.heard.lock().unwrap();
        heard
            .iter()
            .map(|(_, p)| p.as_ref().map(|p| p.title.clone()))
            .collect()
    }
    fn last(&self) -> Option<Option<Playing>> {
        self.heard.lock().unwrap().last().map(|(_, p)| p.clone())
    }
    fn progress(&self) -> Vec<(Option<Progress>, Option<String>)> {
        self.progress.lock().unwrap().clone()
    }
}

const POLL_MS: u64 = 20;

fn setup() -> (Arc<Fake>, Arc<Room>, Watcher) {
    setup_with(Duration::from_millis(POLL_MS))
}

fn setup_with(poll: Duration) -> (Arc<Fake>, Arc<Room>, Watcher) {
    let fake = Arc::new(Fake::default());
    let room = Arc::new(Room::default());
    let heard = room.clone();
    let announce: Announce = Arc::new(move |source, news| {
        if heard.busy.load(Ordering::SeqCst) {
            return Err("busy");
        }
        match news {
            News::Song(song) => heard.heard.lock().unwrap().push((source, song)),
            News::Progress(p) => {
                let showing = heard.last().flatten().map(|s| s.title);
                heard.progress.lock().unwrap().push((p, showing));
            }
        }
        Ok(())
    });
    let w = Watcher::with_poll(Arc::new(fake.clone()), announce, poll);
    (fake, room, w)
}

fn spotify() -> Target {
    Target::Apps(vec![AppMatch::Binary("spotify".into())])
}

/// Waits until `pred` holds, for at most 3 s.
async fn until(pred: impl FnMut() -> bool) {
    until_within(Duration::from_secs(3), pred).await;
}

async fn until_within(most: Duration, mut pred: impl FnMut() -> bool) {
    let start = Instant::now();
    while !pred() {
        assert!(start.elapsed() < most, "never happened");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A few polls.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(POLL_MS * 5)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_is_said_once_and_again_on_each_change() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles() == [Some("One".into())]).await;
    settle().await;
    assert_eq!(room.titles().len(), 1, "unchanged songs are not said again");
    fake.play("Two", None);
    until(|| room.titles().len() == 2).await;
    fake.stop();
    until(|| room.titles().len() == 3).await;
    assert_eq!(
        room.titles(),
        [Some("One".into()), Some("Two".into()), None]
    );
    assert!(
        room.heard
            .lock()
            .unwrap()
            .iter()
            .all(|(s, _)| *s == SourceId(1))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_and_playing_again_keep_the_song_and_its_art() {
    let (fake, room, w) = setup();
    fake.play("One", Some(ArtRef::Https("https://art/ok".into())));
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles().len() == 1).await;
    let playing = room.last().flatten().unwrap();
    assert!(!playing.paused && playing.art.is_some());
    // Paused: the same song and art, marked paused, said once.
    fake.pause(true);
    until(|| room.titles().len() == 2).await;
    let held = room.last().flatten().unwrap();
    assert_eq!(
        held,
        Playing {
            paused: true,
            ..playing.clone()
        }
    );
    settle().await;
    assert_eq!(room.titles().len(), 2, "a song held paused is said once");
    // Play: back to playing, never through a clear.
    fake.pause(false);
    until(|| room.titles().len() == 3).await;
    assert_eq!(room.last().flatten().unwrap(), playing);
    assert!(room.titles().iter().all(Option::is_some));
    assert_eq!(
        fake.fetches.load(Ordering::SeqCst),
        1,
        "art is fetched once across the flips"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_switch_off_nothing_is_read_or_shown() {
    let (fake, room, w) = setup();
    fake.play("Secret", Some(ArtRef::Https("https://art/ok".into())));
    w.track(SourceId(2), spotify(), false);
    settle().await;
    assert_eq!(fake.reads.load(Ordering::SeqCst), 0);
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 0);
    assert!(room.titles().iter().all(Option::is_none));
    assert_eq!(w.show(SourceId(2)), Some(false));
    // On: the song shows. Off: it clears at once, without waiting for a poll.
    assert!(w.set_show(SourceId(2), true));
    until(|| room.last().flatten().is_some()).await;
    assert!(w.set_show(SourceId(2), false));
    until(|| room.last() == Some(None)).await;
    let reads = fake.reads.load(Ordering::SeqCst);
    settle().await;
    assert_eq!(
        fake.reads.load(Ordering::SeqCst),
        reads,
        "off reads nothing"
    );
    assert!(!w.set_show(SourceId(9), true), "not tracked");
    assert_eq!(w.show(SourceId(9)), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_switch_off_drops_a_read_or_art_in_flight() {
    let (fake, room, w) = setup();
    let source = SourceId(3);
    fake.play("Secret", None);
    fake.held.store(true, Ordering::SeqCst);
    w.track(source, spotify(), true);
    until(|| fake.reads.load(Ordering::SeqCst) == 1).await;
    assert!(w.set_show(source, false));
    // The room clears while the player still has not answered, and never hears its answer.
    until(|| room.last() == Some(None)).await;
    fake.held.store(false, Ordering::SeqCst);
    settle().await;
    assert_eq!(room.titles(), [None]);
    assert_eq!(fake.reads.load(Ordering::SeqCst), 1, "off reads nothing");

    // On again: the dropped read has ended, so the next one runs.
    assert!(w.set_show(source, true));
    until(|| room.last().flatten().is_some_and(|p| p.title == "Secret")).await;

    // Art still on its way is dropped too, with the song it was for.
    fake.play("Slow", Some(ArtRef::Https("https://art/slow".into())));
    until(|| fake.fetches.load(Ordering::SeqCst) == 1).await;
    let started = Instant::now();
    assert!(w.set_show(source, false));
    until(|| room.last() == Some(None)).await;
    assert!(started.elapsed() < Duration::from_secs(2));
    settle().await;
    assert_eq!(room.titles(), [None, Some("Secret".into()), None]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_share_replaced_with_its_switch_off_says_nothing_more() {
    let (fake, room, w) = setup_with(Duration::from_millis(1));
    let source = SourceId(4);
    fake.play("Old", None);
    for i in 0..300u64 {
        w.track(source, spotify(), true);
        tokio::time::sleep(Duration::from_millis(i % 3)).await;
        w.track(source, spotify(), false);
        let mark = room.heard.lock().unwrap().len();
        tokio::time::sleep(Duration::from_millis(2)).await;
        let heard = room.heard.lock().unwrap();
        let late: Vec<_> = heard[mark..].iter().filter(|(_, p)| p.is_some()).collect();
        assert!(
            late.is_empty(),
            "round {i}: the old task spoke after track: {late:?}"
        );
    }
    until(|| room.last() == Some(None)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn art_is_encoded_once_per_track() {
    let (fake, room, w) = setup();
    fake.play("One", Some(ArtRef::AppleScript("com.apple.Music")));
    w.track(SourceId(1), spotify(), true);
    until(|| room.last().flatten().is_some()).await;
    let art = room.last().flatten().unwrap().art.expect("art");
    assert_eq!(playing::jpeg_size(&art.0), Some((128, 128)));
    settle().await;
    assert_eq!(
        fake.loads.load(Ordering::SeqCst),
        1,
        "kept while the track plays"
    );
    // The same reference for a new track, as Music's is: loaded again.
    fake.play("Two", Some(ArtRef::AppleScript("com.apple.Music")));
    until(|| room.titles().len() == 2).await;
    assert_eq!(fake.loads.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_art_loads_again_on_the_next_read_and_then_stays() {
    let (fake, room, w) = setup();
    let smtc = ArtRef::Smtc {
        app: "Spotify.exe".into(),
        title: "One".into(),
        artist: "Ann".into(),
    };
    fake.play("One", Some(smtc));
    w.track(SourceId(1), spotify(), true);
    // The first load finds no thumbnail yet; the next read's load does.
    until(|| room.last().flatten().is_some_and(|p| p.art.is_some())).await;
    assert_eq!(room.titles().len(), 2, "said without art, then with it");
    settle().await;
    assert_eq!(fake.loads.load(Ordering::SeqCst), 2, "twice per song");
    assert_eq!(room.titles().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn https_art_is_fetched_once_and_failing_art_is_left_out() {
    let (fake, room, w) = setup();
    fake.play("One", Some(ArtRef::Https("https://art/ok".into())));
    w.track(SourceId(1), spotify(), true);
    until(|| room.last().flatten().is_some()).await;
    assert!(room.last().flatten().unwrap().art.is_some());
    settle().await;
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    fake.play("Two", Some(ArtRef::Https("https://art/missing".into())));
    until(|| room.titles().len() == 2).await;
    let two = room.last().flatten().unwrap();
    assert_eq!((two.title.as_str(), two.art), ("Two", None));
    settle().await;
    assert_eq!(
        fake.fetches.load(Ordering::SeqCst),
        2,
        "a failure is not retried"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_read_keeps_what_shows_and_a_busy_room_hears_it_later() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles().len() == 1).await;
    fake.fail.store(true, Ordering::SeqCst);
    settle().await;
    assert_eq!(
        room.titles(),
        [Some("One".into())],
        "no clear on a failed read"
    );
    fake.fail.store(false, Ordering::SeqCst);
    room.busy.store(true, Ordering::SeqCst);
    fake.play("Two", None);
    settle().await;
    room.busy.store(false, Ordering::SeqCst);
    until(|| room.titles().len() == 2).await;
    assert_eq!(room.titles()[1].as_deref(), Some("Two"));
}

#[tokio::test(flavor = "multi_thread")]
async fn text_is_cleaned_to_the_rooms_rules() {
    let (fake, room, w) = setup();
    *fake.now.lock().unwrap() = Some(Found {
        title: format!("  A\u{202E}b\nc{}", "x".repeat(300)),
        artist: "\u{2066}Ann\u{0007}".into(),
        art: None,
        paused: false,
    });
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles().len() == 1).await;
    let p = room.last().flatten().unwrap();
    assert!(p.title.starts_with("Abc"));
    assert_eq!(p.title.chars().count(), MAX_TITLE_CHARS);
    assert_eq!(p.artist, "Ann");
    assert_eq!(playing::check(&p), Ok(()));
    // A title that cleans to nothing shows nothing.
    *fake.now.lock().unwrap() = Some(Found {
        title: "\u{202A}\n ".into(),
        artist: "Ann".into(),
        art: None,
        paused: false,
    });
    until(|| room.titles().len() == 2).await;
    assert_eq!(room.last(), Some(None));
}

#[tokio::test(flavor = "multi_thread")]
async fn invisible_text_never_reaches_the_room() {
    let (fake, room, w) = setup();
    // An artist of joiners alone is left out, and the song still shows.
    *fake.now.lock().unwrap() = Some(Found {
        title: "Song".into(),
        artist: "\u{200B}\u{200D}".into(),
        art: None,
        paused: false,
    });
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles().len() == 1).await;
    let p = room.last().flatten().unwrap();
    assert_eq!((p.title.as_str(), p.artist.as_str()), ("Song", ""));
    // A title of joiners alone shows nothing, as the room would refuse it.
    *fake.now.lock().unwrap() = Some(Found {
        title: "\u{2060}\u{200D}".into(),
        artist: "Ann".into(),
        art: None,
        paused: false,
    });
    until(|| room.titles().len() == 2).await;
    assert_eq!(room.last(), Some(None));
}

#[tokio::test(flavor = "multi_thread")]
async fn untrack_stops_reading_and_track_replaces() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    w.track(SourceId(1), spotify(), true);
    until(|| room.titles().len() == 1).await;
    w.track(SourceId(1), spotify(), false);
    until(|| room.last() == Some(None)).await;
    w.untrack(SourceId(1));
    assert_eq!(w.show(SourceId(1)), None);
    let reads = fake.reads.load(Ordering::SeqCst);
    let heard = room.titles().len();
    settle().await;
    assert_eq!(fake.reads.load(Ordering::SeqCst), reads);
    assert_eq!(room.titles().len(), heard);
}

#[test]
fn known_players_default_on() {
    assert!(known_player(&AppMatch::Binary("spotify".into())));
    assert!(!known_player(&AppMatch::Binary("firefox".into())));
}

/// `p` stands `at_ms` into `length_ms`, give or take what a few polls run on.
fn near(p: Option<Progress>, at_ms: u32, length_ms: u32, paused: bool) -> bool {
    p.is_some_and(|p| {
        p.length_ms == length_ms && p.paused == paused && (at_ms..at_ms + 1_000).contains(&p.at_ms)
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn where_a_song_stands_is_said_after_it_and_again_only_off_its_course() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    fake.at(60_000, 200_000, 1.0);
    w.track(SourceId(1), spotify(), true);
    until(|| room.progress().len() == 1).await;
    let (p, showing) = room.progress()[0].clone();
    assert!(near(p, 60_000, 200_000, false), "{p:?}");
    assert_eq!(showing.as_deref(), Some("One"), "the song goes first");
    settle().await;
    assert_eq!(
        room.progress().len(),
        1,
        "a play on its course is said once"
    );

    // A seek.
    fake.at(150_000, 200_000, 1.0);
    until(|| room.progress().len() == 2).await;
    assert!(near(room.progress()[1].0, 150_000, 200_000, false));
    // A pause stops it where it is.
    fake.pause(true);
    until(|| room.progress().len() == 3).await;
    assert!(near(room.progress()[2].0, 150_000, 200_000, true));
    settle().await;
    assert_eq!(room.progress().len(), 3, "a paused play is said once");
    // A new song that happens to stand where the old one would is said again.
    fake.play("Two", None);
    until(|| room.progress().len() == 4).await;
    assert_eq!(room.progress()[3].1.as_deref(), Some("Two"));
    // A player that stops telling its timeline clears it.
    fake.untimed();
    until(|| room.progress().len() == 5).await;
    assert_eq!(room.progress()[4], (None, Some("Two".into())));
    settle().await;
    assert_eq!(room.progress().len(), 5, "no timeline is said once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_at_another_rate_runs_on_the_rooms_clock() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    fake.at(60_000, 200_000, 2.0);
    w.track(SourceId(1), spotify(), true);
    until(|| !room.progress().is_empty()).await;
    assert!(near(room.progress()[0].0, 30_000, 100_000, false));
    settle().await;
    settle().await;
    assert_eq!(
        room.progress().len(),
        1,
        "a play at twice its speed runs on the course the room keeps"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_gone_or_hidden_takes_its_progress_with_it() {
    let (fake, room, w) = setup();
    fake.play("One", None);
    fake.at(1_000, 200_000, 1.0);
    w.track(SourceId(1), spotify(), true);
    until(|| room.progress().len() == 1).await;
    w.set_show(SourceId(1), false);
    until(|| room.progress().len() == 2).await;
    assert_eq!(room.progress()[1], (None, None));
    assert_eq!(room.last(), Some(None));
    w.set_show(SourceId(1), true);
    until(|| room.progress().len() == 3).await;
    fake.stop();
    until(|| room.progress().len() == 4).await;
    assert_eq!(room.progress()[3], (None, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_room_hears_the_song_and_then_where_it_stands_now() {
    let (fake, room, w) = setup();
    room.busy.store(true, Ordering::SeqCst);
    fake.play("One", None);
    fake.at(10_000, 200_000, 1.0);
    w.track(SourceId(1), spotify(), true);
    tokio::time::sleep(Duration::from_millis(600)).await;
    room.busy.store(false, Ordering::SeqCst);
    until(|| room.progress().len() == 1).await;
    let (p, showing) = room.progress()[0].clone();
    assert_eq!(showing.as_deref(), Some("One"));
    assert!(p.unwrap().at_ms >= 10_600, "{p:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_whose_art_is_slow_says_where_it_stands_once_the_art_is_in() {
    let (fake, room, w) = setup();
    fake.play("One", Some(ArtRef::Https("https://art/slow".into())));
    fake.at(10_000, 200_000, 1.0);
    w.track(SourceId(1), spotify(), true);
    until_within(Duration::from_secs(9), || room.progress().len() == 1).await;
    let p = room.progress()[0].0.unwrap();
    assert!(p.at_ms >= 15_900, "the 6 s the art took count: {p:?}");
}
