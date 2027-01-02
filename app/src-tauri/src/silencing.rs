//! "Test silencing on this PC" in Settings, About: the test of `mosh_audio::silencing`, run from a
//! dev build, so a friend without a toolchain can run it and send the log. On a Mac it mutes the
//! player instead of turning it down ([`tap`]). This file holds what both share, and the rest of
//! the Windows test.
//!
//! Windows saves a player's volume, so a crash in the middle would leave the player almost silent
//! for good. What the test will change is written to [`FILE`] first, and [`SilencingTest::repair`]
//! puts it back: after each test, at the next start, and then until the player has a session.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mosh_audio::capture::AppMatch;
use mosh_audio::log;
use mosh_audio::silencing::tap::{Heard, Way};
use mosh_audio::silencing::{self, Lowered, Restored, TestError, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::async_runtime::{spawn, spawn_blocking};
use tauri::{AppHandle, Manager, State};
use tokio::sync::Notify;

use crate::commands::{AppPick, AppState, Joining, Res, app_matches, outside_room};
use crate::recent::now_ms;

pub mod tap;
use tap::{CameBack, TapTest};

/// The players whose volume AudioMosh changed and did not put back yet. The design of "Hear it
/// with the room" names it, and the switch on Windows is to use it too.
pub const FILE: &str = "monitor.json";
/// The oldest go first: an app that never runs again must not grow the file.
const MAX_LEFT: usize = 32;
/// The most bytes read from the file. 32 entries with the longest session identifier, every byte
/// of it escaped, take about 800 KiB.
const MAX_FILE: u64 = 1024 * 1024;
/// How long an entry waits for its player to have a session, in ms: 30 days. A player that never
/// runs again must not keep the repair going for good, and a PC can stay off for a holiday.
const MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// As the hand-off's repair: often in the first minute, then seldom, for an app that may never run
/// again.
const REPAIR_EVERY: Duration = Duration::from_secs(5);
const REPAIR_SLOWLY: Duration = Duration::from_secs(30);
const REPAIR_FAST_FOR: Duration = Duration::from_secs(60);

/// The file as it is written. [`read`] takes its entries one by one.
#[derive(Serialize)]
struct File<'a> {
    lowered: &'a [Entry],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    lowered: Lowered,
    /// When it was written, in ms since 1970. An entry without it counts from the first start that
    /// reads it, which writes that time down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<u64>,
}

impl Entry {
    /// Also true for a time that far ahead, from a clock that was wrong.
    fn expired(&self, now: u64) -> bool {
        self.at.is_some_and(|at| now.abs_diff(at) > MAX_AGE_MS)
    }
}

/// Which test Settings offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Offer {
    Windows,
    Macos,
    /// The button is there and says what macOS it needs.
    MacosTooOld,
}

/// The test this build offers: on a dev build, or a debug build, on Windows or macOS.
pub fn offer(app: &AppHandle) -> Option<Offer> {
    if !(cfg!(debug_assertions) || crate::update::dev_build(&app.package_info().version)) {
        None
    } else if cfg!(target_os = "windows") {
        Some(Offer::Windows)
    } else if !cfg!(target_os = "macos") {
        None
    } else if silencing::tap::supported() {
        Some(Offer::Macos)
    } else {
        Some(Offer::MacosTooOld)
    }
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    left: Mutex<Vec<Entry>>,
    /// The stop flag of the test that runs.
    running: Mutex<Option<Arc<AtomicBool>>>,
    /// Held while a test or a repair sets volumes, so neither undoes the other.
    volumes: Mutex<()>,
    changed: Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Default)]
pub struct SilencingTest(Arc<Inner>);

/// The one test that runs. Dropping it lets the next one start.
pub(crate) struct Running {
    test: SilencingTest,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        *lock(&self.test.0.running) = None;
        // Whatever the test left behind is the repair's now.
        self.test.0.changed.notify_one();
    }
}

impl SilencingTest {
    /// Reads what an earlier run left behind.
    fn load(path: Option<PathBuf>, now: u64) -> SilencingTest {
        let mut left = path.as_deref().map(read).unwrap_or_default();
        let undated = left.iter().any(|e| e.at.is_none());
        for e in &mut left {
            e.at.get_or_insert(now);
        }
        let test = SilencingTest(Arc::new(Inner {
            path,
            left: Mutex::new(left),
            ..Inner::default()
        }));
        if undated {
            test.save_or_note(&lock(&test.0.left));
        }
        test
    }

    pub fn running(&self) -> bool {
        lock(&self.0.running).is_some()
    }

    /// Refuses a room or a share while a test runs, because friends would hear it or the end of
    /// AudioMosh would cut them off. Refuses them too once macOS's audio system stopped answering:
    /// both would only wait for it until their deadlines.
    pub fn check_done(&self) -> Res<()> {
        may_open_audio(self.running(), silencing::tap::stuck())
    }

    fn begin(&self) -> Res<Running> {
        let mut running = lock(&self.0.running);
        if running.is_some() {
            return Err("The test is running already.".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        *running = Some(stop.clone());
        Ok(Running {
            test: self.clone(),
            stop,
        })
    }

    /// Stops the test that runs, if any, and returns once the player has its volume back.
    pub async fn stop(&self) {
        if let Some(stop) = &*lock(&self.0.running) {
            stop.store(true, Ordering::Relaxed);
        }
        while self.running() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Writes down a change before it happens. False when that failed, or when the next start would
    /// not read it: the change must not happen then.
    fn record(&self, lowered: &Lowered, now: u64) -> bool {
        if !lowered.is_valid() {
            log::note("silencing", || {
                "the volume is not one the file can hold".into()
            });
            return false;
        }
        let mut left = lock(&self.0.left);
        let mut next = left.clone();
        next.push(Entry {
            lowered: lowered.clone(),
            at: Some(now),
        });
        keep_newest(&mut next);
        let saved = self.save_or_note(&next);
        if saved {
            *left = next;
        }
        saved
    }

    fn save_or_note(&self, left: &[Entry]) -> bool {
        let saved = self.save(left);
        if let Err(e) = &saved {
            log::note("silencing", || format!("{FILE} could not be saved: {e}"));
        }
        saved.is_ok()
    }

    /// Writes the file, or removes it when nothing is left.
    fn save(&self, left: &[Entry]) -> std::io::Result<()> {
        let path = self.0.path.as_deref();
        let path = path.ok_or_else(|| std::io::Error::other("no config folder"))?;
        if left.is_empty() {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        crate::files::write_atomic(path, &to_json(left)?)
    }

    /// Puts back every volume still written down, and forgets those that are back. An app with no
    /// session now stays for a later try, until its entry expires. An expired one still gets this
    /// try, so a PC that was off for long is repaired too. Returns whether none is left.
    fn repair(&self, now: u64, restore: impl Fn(&Lowered) -> Result<Restored, TestError>) -> bool {
        let tried = lock(&self.0.left).clone();
        let done: Vec<Entry> = tried
            .into_iter()
            .filter(|entry| {
                let back = match restore(&entry.lowered) {
                    Ok(found) => found == Restored::Done,
                    Err(e) => {
                        log::changed("silencing", "repair", || {
                            format!("a player's volume is not back yet: {e}")
                        });
                        false
                    }
                };
                back || entry.expired(now)
            })
            .collect();
        let mut left = lock(&self.0.left);
        left.retain(|e| !done.contains(e));
        if !done.is_empty() {
            self.save_or_note(&left);
        }
        left.is_empty()
    }

    /// Runs one test and puts the volume back. Blocks for its 12 seconds.
    fn run(&self, app: &[AppMatch], running: Running) -> Res<Outcome> {
        let _volumes = lock(&self.0.volumes);
        // First, or a player still turned down would be tested as if its user wanted it so.
        self.repair(now_ms(), silencing::restore);
        let ended = silencing::run(app, &mut |l| self.record(l, now_ms()), &running.stop);
        let back = self.repair(now_ms(), silencing::restore);
        log::note("silencing", || match &ended {
            Ok(v) => format!("verdict {v:?}. {}", v.says()),
            Err(e) => format!("no verdict: {e}"),
        });
        let mut says = match &ended {
            Ok(v) => v.says().to_owned(),
            Err(e) => e.to_string(),
        };
        if !back {
            says.push_str(
                " A player's volume may still be low. AudioMosh puts it back once that player plays again.",
            );
        }
        match ended {
            Ok(verdict) => Ok(Outcome::Done {
                verdict: verdict.into(),
                says,
                second_way: false,
            }),
            Err(_) => Err(says),
        }
    }
}

fn to_json(left: &[Entry]) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&File { lowered: left })
}

fn keep_newest(left: &mut Vec<Entry>) {
    left.drain(..left.len().saturating_sub(MAX_LEFT));
}

/// The newest [`MAX_LEFT`] entries of the file that read and are valid, so one bad entry costs only
/// itself. It stays in the file until the next write. A file that is no JSON object or is over
/// [`MAX_FILE`] is set aside as `.bad`.
fn read(path: &Path) -> Vec<Entry> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let opened = std::fs::File::open(path);
    if opened
        .and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .is_err()
    {
        return Vec::new();
    }
    let file = (bytes.len() as u64 <= MAX_FILE)
        .then(|| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
        .flatten();
    let Some(mut file) = file else {
        log::note("silencing", || format!("{FILE} is unreadable; set aside"));
        let _ = std::fs::rename(path, path.with_extension("bad"));
        return Vec::new();
    };
    let Some(Value::Array(held)) = file.remove("lowered") else {
        return Vec::new();
    };
    let count = held.len();
    let mut left: Vec<Entry> = held
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .filter(|e: &Entry| e.lowered.is_valid())
        .collect();
    if left.len() < count {
        log::note("silencing", || {
            format!(
                "{} of {count} entries in {FILE} do not read",
                count - left.len()
            )
        });
    }
    keep_newest(&mut left);
    left
}

fn may_open_audio(running: bool, stuck: bool) -> Res<()> {
    if stuck {
        Err(silencing::tap::NOT_ANSWERING.into())
    } else if running {
        Err("Wait until the silencing test in Settings is done.".into())
    } else {
        Ok(())
    }
}

/// Opens the files and puts back what a crash left behind: a volume for as long as the app runs, a
/// tap once. Both happen on threads of their own, so the app starts whatever they meet.
pub fn setup(app: &AppHandle) {
    let path = crate::files::beside_identity(app.path().app_config_dir(), tap::FILE);
    let taps = TapTest::load(path);
    app.manage(taps.clone());
    if cfg!(target_os = "macos") {
        let asks = offer(app).is_some();
        spawn_blocking(move || taps.remove_left(asks));
    }
    let path = crate::files::beside_identity(app.path().app_config_dir(), FILE);
    let test = SilencingTest::load(path, now_ms());
    app.manage(test.clone());
    if cfg!(target_os = "windows") {
        spawn(keep_repairing(test));
    }
}

async fn keep_repairing(test: SilencingTest) {
    let mut since = Instant::now();
    loop {
        let t = test.clone();
        let whole = spawn_blocking(move || {
            let _volumes = lock(&t.0.volumes);
            t.repair(now_ms(), silencing::restore)
        });
        if whole.await.unwrap_or(false) {
            test.0.changed.notified().await;
            since = Instant::now();
            continue;
        }
        let wait = if since.elapsed() < REPAIR_FAST_FOR {
            REPAIR_EVERY
        } else {
            REPAIR_SLOWLY
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = test.0.changed.notified() => since = Instant::now(),
        }
    }
}

/// The verdict of either test.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum AnyVerdict {
    Volume(Verdict),
    Tap(silencing::tap::Verdict),
}

impl From<Verdict> for AnyVerdict {
    fn from(v: Verdict) -> Self {
        AnyVerdict::Volume(v)
    }
}

impl From<silencing::tap::Verdict> for AnyVerdict {
    fn from(v: silencing::tap::Verdict) -> Self {
        AnyVerdict::Tap(v)
    }
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    Done {
        verdict: AnyVerdict,
        says: String,
        /// The player played on, and macOS has a second way to mute it that is worth a test.
        second_way: bool,
    },
    /// Only the person can say whether the player went silent. `answer_silencing_test` takes it.
    Ask,
}

/// Claims the one test for `player`, outside a room.
fn claim(
    app: &AppHandle,
    room: &AppState,
    joining: &Joining,
    test: &SilencingTest,
    player: AppPick,
) -> Res<(Vec<AppMatch>, Running)> {
    match offer(app) {
        None => return Err("This build does not offer the test.".into()),
        Some(Offer::MacosTooOld) => return Err(silencing::tap::TOO_OLD.into()),
        Some(Offer::Windows | Offer::Macos) => {}
    }
    let matches = app_matches(vec![player])?;
    // A share needs a room, and this member can enter one only once the test is marked as running.
    let running = outside_room(room, joining, || test.begin())?;
    Ok((matches, running))
}

/// Silences one playing app for a few moments and says whether that works here: on Windows by its
/// volume, in about 12 seconds, and on macOS by a mute, in about 10. Only macOS has more than one
/// `way`.
#[tauri::command]
pub async fn test_silencing(
    app: AppHandle,
    room: State<'_, AppState>,
    joining: State<'_, Joining>,
    test: State<'_, SilencingTest>,
    taps: State<'_, TapTest>,
    player: AppPick,
    way: Way,
) -> Res<Outcome> {
    let name = player.name.clone();
    let (matches, running) = claim(&app, &room, &joining, &test, player)?;
    let (test, taps) = (test.inner().clone(), taps.inner().clone());
    spawn_blocking(move || {
        if cfg!(target_os = "macos") {
            taps.run(name, &matches, way, running)
        } else {
            test.run(&matches, running)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Takes what the person heard during the macOS test and returns its verdict.
#[tauri::command]
pub fn answer_silencing_test(taps: State<'_, TapTest>, heard: Heard) -> Res<Outcome> {
    taps.heard(heard)
}

/// Mutes one playing app and kills AudioMosh while it is muted, on macOS. Resolves never, and
/// rejects when the test did not get that far.
#[tauri::command]
pub async fn crash_while_silencing(
    app: AppHandle,
    room: State<'_, AppState>,
    joining: State<'_, Joining>,
    test: State<'_, SilencingTest>,
    taps: State<'_, TapTest>,
    player: AppPick,
) -> Res<()> {
    let name = player.name.clone();
    let (matches, running) = claim(&app, &room, &joining, &test, player)?;
    let taps = taps.inner().clone();
    // Nothing enters a room while the test runs. Asked again all the same: the kill would end it.
    let alone = move || {
        let (room, joining) = (app.state::<AppState>(), app.state::<Joining>());
        outside_room(&room, &joining, || Ok(())).is_ok()
    };
    spawn_blocking(move || taps.crash(name, &matches, &alone, running))
        .await
        .map_err(|e| e.to_string())?
}

/// Takes whether the player came back by itself after AudioMosh died, and returns what to do now.
#[tauri::command]
pub fn answer_silencing_crash(taps: State<'_, TapTest>, back: CameBack) -> Res<String> {
    taps.came_back(back)
}

/// Ends the test early and returns once the player has its sound back.
#[tauri::command]
pub async fn stop_silencing_test(test: State<'_, SilencingTest>) -> Res<()> {
    test.stop().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_798_900_000_000;

    fn lowered(session: &str) -> Lowered {
        Lowered {
            session: session.into(),
            was: 0.5,
            set: vec![0.125, silencing::NEAR_SILENT],
        }
    }

    fn entry(session: &str) -> Entry {
        Entry {
            lowered: lowered(session),
            at: Some(NOW),
        }
    }

    /// A folder of its own, removed at the end.
    pub(super) struct Dir(pub(super) PathBuf);

    impl Dir {
        pub(super) fn new(name: &str) -> Dir {
            let dir = format!("mosh-silencing-{name}-{}", std::process::id());
            let dir = Dir(std::env::temp_dir().join(dir));
            let _ = std::fs::remove_dir_all(&dir.0);
            dir
        }
        fn open(&self) -> SilencingTest {
            SilencingTest::load(Some(self.0.join(FILE)), NOW)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// v0.4.0 never reads this file, so it has a fixture and no module in `last-stable`.
    #[test]
    fn the_file_is_what_the_next_release_will_read() {
        let bytes = to_json(&[entry("{0.0.0}.{a}|Spotify.exe%b{0}")]).unwrap();
        crate::files::downgrade_fixture(FILE, &bytes);
    }

    #[test]
    fn a_crash_is_undone_at_the_next_start_once_the_player_has_a_session() {
        let dir = Dir::new("crash");
        assert!(dir.open().record(&lowered("Spotify"), NOW));
        // The process ends here with the player turned down.
        let next = dir.open();
        assert!(!next.repair(NOW, |_| Ok(Restored::NoSession)));
        assert!(!next.repair(NOW, |_| Err(TestError::Unsupported)));
        assert_eq!(dir.open().0.left.lock().unwrap()[..], [entry("Spotify")]);
        assert!(next.repair(NOW, |l| {
            assert_eq!(l, &lowered("Spotify"));
            Ok(Restored::Done)
        }));
        assert!(!dir.0.join(FILE).exists());
        assert!(dir.open().repair(NOW, |_| panic!("nothing is left")));
    }

    #[test]
    fn a_player_that_is_back_is_forgotten_and_the_others_stay() {
        let dir = Dir::new("others");
        let test = dir.open();
        assert!(test.record(&lowered("Spotify"), NOW) && test.record(&lowered("Game"), NOW));
        assert!(!test.repair(NOW, |l| Ok(match l.session.as_str() {
            "Spotify" => Restored::Done,
            _ => Restored::NoSession,
        })));
        assert_eq!(dir.open().0.left.lock().unwrap()[..], [entry("Game")]);
    }

    #[test]
    fn a_volume_that_cannot_be_written_down_is_refused() {
        let dir = Dir::new("blocked");
        std::fs::create_dir_all(&dir.0).unwrap();
        // A file where the folder should be.
        std::fs::write(dir.0.join("file"), b"").unwrap();
        for path in [Some(dir.0.join("file").join(FILE)), None] {
            let test = SilencingTest::load(path, NOW);
            assert!(!test.record(&lowered("Spotify"), NOW));
            assert!(test.repair(NOW, |_| panic!("nothing was changed")));
        }
    }

    #[test]
    fn a_file_that_makes_no_sense_changes_no_volume() {
        let dir = Dir::new("bad");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE);
        std::fs::write(&path, b"not json").unwrap();
        assert!(dir.open().repair(NOW, |_| panic!("unreadable")));
        assert!(!path.exists() && path.with_extension("bad").exists());
        std::fs::write(
            &path,
            br#"{"lowered":[{"session":"x","was":7.0,"set":[0.002],"later":1}]}"#,
        )
        .unwrap();
        assert!(
            dir.open()
                .repair(NOW, |_| panic!("no session has volume 7"))
        );
    }

    /// The sessions that `file` still names after a start.
    fn sessions(dir: &Dir, file: &str) -> Vec<String> {
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join(FILE), file).unwrap();
        let left = dir.open().0.left.lock().unwrap().clone();
        left.into_iter().map(|e| e.lowered.session).collect()
    }

    #[test]
    fn an_entry_that_does_not_read_costs_only_itself() {
        let dir = Dir::new("entry");
        let file = r#"{"later":1,"lowered":[7,{"session":"no volume"},
            {"session":"Spotify","was":0.5,"set":[0.125],"at":1798900000000,"later":1},
            {"session":"no such volume","was":7.0,"set":[0.002]},
            {"session":"Game","was":1.0,"set":[0.25],"at":1798900000000}]}"#;
        assert_eq!(sessions(&dir, file), ["Spotify", "Game"]);
        let path = dir.0.join(FILE);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), file, "untouched");
        for other in ["{}", r#"{"lowered":7}"#] {
            assert!(sessions(&dir, other).is_empty());
            assert!(path.exists() && !path.with_extension("bad").exists());
        }
        assert!(sessions(&dir, "[]").is_empty());
        assert!(!path.exists() && path.with_extension("bad").exists());
    }

    #[test]
    fn a_file_over_the_cap_is_set_aside_and_a_full_one_reads() {
        let dir = Dir::new("cap");
        let longest = "\u{1}".repeat(Lowered::MAX_SESSION);
        let full = to_json(&vec![entry(&longest); MAX_LEFT]).unwrap();
        let mut full = String::from_utf8(full).unwrap();
        assert!(full.len() as u64 <= MAX_FILE, "{}", full.len());
        full.push_str(&" ".repeat(MAX_FILE as usize - full.len()));
        assert_eq!(sessions(&dir, &full).len(), MAX_LEFT);
        full.push(' ');
        assert!(sessions(&dir, &full).is_empty());
        assert!(dir.0.join(FILE).with_extension("bad").exists());
    }

    #[test]
    fn a_volume_the_next_start_would_not_read_is_refused() {
        let dir = Dir::new("long");
        let long = lowered(&"x".repeat(Lowered::MAX_SESSION + 1));
        assert!(!dir.open().record(&long, NOW) && !dir.0.join(FILE).exists());
    }

    #[test]
    fn an_entry_waits_30_days_and_gets_a_last_try() {
        let dir = Dir::new("old");
        let test = dir.open();
        assert!(test.record(&lowered("Spotify"), NOW));
        let gone = |_: &Lowered| Ok(Restored::NoSession);
        assert!(!test.repair(NOW + MAX_AGE_MS, gone));
        let tries = std::cell::Cell::new(0);
        assert!(test.repair(NOW + MAX_AGE_MS + 1, |_| {
            tries.set(tries.get() + 1);
            Ok(Restored::NoSession)
        }));
        assert_eq!(tries.get(), 1);
        assert!(!dir.0.join(FILE).exists());
    }

    #[test]
    fn an_entry_without_a_time_counts_from_the_first_start_that_reads_it() {
        let dir = Dir::new("undated");
        let file = r#"{"lowered":[{"session":"Spotify","was":0.5,"set":[0.125,0.002]}]}"#;
        assert_eq!(sessions(&dir, file), ["Spotify"]);
        let later = SilencingTest::load(Some(dir.0.join(FILE)), NOW + 5);
        assert_eq!(later.0.left.lock().unwrap()[..], [entry("Spotify")]);
    }

    #[test]
    fn a_longer_file_reads_its_newest_32() {
        let dir = Dir::new("longer");
        let all: Vec<Entry> = (0..40).map(|i| entry(&i.to_string())).collect();
        let read = sessions(&dir, &String::from_utf8(to_json(&all).unwrap()).unwrap());
        assert_eq!(read.len(), MAX_LEFT);
        assert_eq!((&*read[0], &*read[31]), ("8", "39"));
    }

    #[test]
    fn the_file_keeps_the_newest_32() {
        let dir = Dir::new("many");
        let test = dir.open();
        for i in 0..40 {
            assert!(test.record(&lowered(&i.to_string()), NOW));
        }
        let left = dir.open().0.left.lock().unwrap().clone();
        assert_eq!(left.len(), MAX_LEFT);
        assert_eq!(
            (&*left[0].lowered.session, &*left[31].lowered.session),
            ("8", "39")
        );
    }

    #[test]
    fn no_room_or_share_opens_once_macos_stopped_answering() {
        assert!(may_open_audio(false, false).is_ok());
        assert!(may_open_audio(true, false).is_err());
        for running in [false, true] {
            let refused = may_open_audio(running, true);
            assert_eq!(refused, Err(silencing::tap::NOT_ANSWERING.into()));
        }
    }

    #[tokio::test]
    async fn one_test_runs_at_a_time_and_a_stop_waits_for_its_end() {
        let test = SilencingTest::default();
        let running = test.begin().unwrap();
        assert!(test.begin().is_err() && test.running());
        assert!(test.check_done().is_err(), "no room opens now");
        let stop = running.stop.clone();
        let stopped = tokio::spawn({
            let test = test.clone();
            async move { test.stop().await }
        });
        while !stop.load(Ordering::Relaxed) {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!stopped.is_finished(), "the volume is not back yet");
        drop(running);
        stopped.await.unwrap();
        assert!(test.check_done().is_ok());
        assert!(test.begin().is_ok());
    }
}
