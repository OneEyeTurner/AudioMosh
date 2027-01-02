//! "Test silencing on this PC" in Settings, About: the test of `mosh_audio::silencing`, run from a
//! dev build on Windows, so a friend without a toolchain can run it and send the log.
//!
//! Windows saves a player's volume, so a crash in the middle would leave the player almost silent
//! for good. What the test will change is written to [`FILE`] first, and [`SilencingTest::repair`]
//! puts it back: after each test, at the next start, and then until the player has a session.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mosh_audio::log;
use mosh_audio::silencing::{self, Lowered, Restored, TestError, Verdict};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::{spawn, spawn_blocking};
use tauri::{AppHandle, Manager, State};
use tokio::sync::Notify;

use crate::commands::{AppPick, AppState, Res, app_matches};

/// The players whose volume AudioMosh changed and did not put back yet. The design of "Hear it
/// with the room" names it, and the switch on Windows is to use it too.
pub const FILE: &str = "monitor.json";
/// The oldest go first: an app that never runs again must not grow the file.
const MAX_LEFT: usize = 32;
/// As the hand-off's repair: often in the first minute, then seldom, for an app that may never run
/// again.
const REPAIR_EVERY: Duration = Duration::from_secs(5);
const REPAIR_SLOWLY: Duration = Duration::from_secs(30);
const REPAIR_FAST_FOR: Duration = Duration::from_secs(60);

#[derive(Default, Serialize, Deserialize)]
struct File {
    lowered: Vec<Lowered>,
}

/// Whether this build offers the test: a dev build, or a debug build, on Windows.
pub fn available(app: &AppHandle) -> bool {
    cfg!(target_os = "windows")
        && (cfg!(debug_assertions) || crate::update::dev_build(&app.package_info().version))
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    left: Mutex<Vec<Lowered>>,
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
struct Running {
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
    /// Reads what an earlier run left behind. An unreadable file is set aside as `.bad`.
    fn load(path: Option<PathBuf>) -> SilencingTest {
        let left = path.as_deref().map(read).unwrap_or_default();
        SilencingTest(Arc::new(Inner {
            path,
            left: Mutex::new(left),
            ..Inner::default()
        }))
    }

    pub fn running(&self) -> bool {
        lock(&self.0.running).is_some()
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

    /// Writes down a change before it happens. False when that failed: it must not happen then.
    fn record(&self, lowered: &Lowered) -> bool {
        let mut left = lock(&self.0.left);
        left.push(lowered.clone());
        let over = left.len().saturating_sub(MAX_LEFT);
        left.drain(..over);
        let saved = self.save(&left);
        if let Err(e) = &saved {
            left.pop();
            log::note("silencing", || {
                format!("the volume could not be written down: {e}")
            });
        }
        saved.is_ok()
    }

    /// Writes the file, or removes it when nothing is left.
    fn save(&self, left: &[Lowered]) -> std::io::Result<()> {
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
    /// session now stays for a later try. Returns whether none is left.
    fn repair(&self, restore: impl Fn(&Lowered) -> Result<Restored, TestError>) -> bool {
        let tried = lock(&self.0.left).clone();
        let done: Vec<Lowered> = tried
            .into_iter()
            .filter(|l| match restore(l) {
                Ok(found) => found == Restored::Done,
                Err(e) => {
                    log::changed("silencing", "repair", || {
                        format!("a player's volume is not back yet: {e}")
                    });
                    false
                }
            })
            .collect();
        let mut left = lock(&self.0.left);
        left.retain(|l| !done.contains(l));
        if !done.is_empty()
            && let Err(e) = self.save(&left)
        {
            log::note("silencing", || format!("{FILE} could not be saved: {e}"));
        }
        left.is_empty()
    }

    /// Runs one test and puts the volume back. Blocks for its 12 seconds.
    fn run(&self, app: &[mosh_audio::capture::AppMatch], running: Running) -> Res<Outcome> {
        let _volumes = lock(&self.0.volumes);
        // First, or a player still turned down would be tested as if its user wanted it so.
        self.repair(silencing::restore);
        let ended = silencing::run(app, &mut |l| self.record(l), &running.stop);
        let back = self.repair(silencing::restore);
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
            Ok(verdict) => Ok(Outcome { verdict, says }),
            Err(_) => Err(says),
        }
    }
}

fn to_json(left: &[Lowered]) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&File {
        lowered: left.to_vec(),
    })
}

fn read(path: &Path) -> Vec<Lowered> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    match serde_json::from_slice::<File>(&bytes) {
        Ok(f) => f
            .lowered
            .into_iter()
            .filter(Lowered::is_valid)
            .take(MAX_LEFT)
            .collect(),
        Err(_) => {
            log::note("silencing", || format!("{FILE} is unreadable; set aside"));
            let _ = std::fs::rename(path, path.with_extension("bad"));
            Vec::new()
        }
    }
}

/// Opens the file and puts back what a crash left behind, for as long as the app runs.
pub fn setup(app: &AppHandle) {
    let path = crate::files::beside_identity(app.path().app_config_dir(), FILE);
    let test = SilencingTest::load(path);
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
            t.repair(silencing::restore)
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

#[derive(Serialize)]
pub struct Outcome {
    verdict: Verdict,
    says: String,
}

/// Turns one playing app down and up for about 12 seconds and says whether silencing works here.
#[tauri::command]
pub async fn test_silencing(
    app: AppHandle,
    room: State<'_, AppState>,
    test: State<'_, SilencingTest>,
    player: AppPick,
) -> Res<Outcome> {
    if !available(&app) {
        return Err("This build does not offer the test.".into());
    }
    let matches = app_matches(vec![player])?;
    // Marked as running before the room is looked at: `share` looks the other way around.
    let running = test.begin()?;
    if crate::commands::in_room(&room).await {
        return Err("Leave the room first, so friends do not hear the test.".into());
    }
    let test = test.inner().clone();
    spawn_blocking(move || test.run(&matches, running))
        .await
        .map_err(|e| e.to_string())?
}

/// Ends the test early and returns once the player has its volume back.
#[tauri::command]
pub async fn stop_silencing_test(test: State<'_, SilencingTest>) -> Res<()> {
    test.stop().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lowered(session: &str) -> Lowered {
        Lowered {
            session: session.into(),
            was: 0.5,
            set: vec![0.125, silencing::NEAR_SILENT],
        }
    }

    /// A folder of its own, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = format!("mosh-silencing-{name}-{}", std::process::id());
            let dir = Dir(std::env::temp_dir().join(dir));
            let _ = std::fs::remove_dir_all(&dir.0);
            dir
        }
        fn open(&self) -> SilencingTest {
            SilencingTest::load(Some(self.0.join(FILE)))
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
        let bytes = to_json(&[lowered("{0.0.0}.{a}|Spotify.exe%b{0}")]).unwrap();
        crate::files::downgrade_fixture(FILE, &bytes);
    }

    #[test]
    fn a_crash_is_undone_at_the_next_start_once_the_player_has_a_session() {
        let dir = Dir::new("crash");
        assert!(dir.open().record(&lowered("Spotify")));
        // The process ends here with the player turned down.
        let next = dir.open();
        assert!(!next.repair(|_| Ok(Restored::NoSession)));
        assert!(!next.repair(|_| Err(TestError::Unsupported)));
        assert_eq!(dir.open().0.left.lock().unwrap()[..], [lowered("Spotify")]);
        assert!(next.repair(|l| {
            assert_eq!(l, &lowered("Spotify"));
            Ok(Restored::Done)
        }));
        assert!(!dir.0.join(FILE).exists());
        assert!(dir.open().repair(|_| panic!("nothing is left")));
    }

    #[test]
    fn a_player_that_is_back_is_forgotten_and_the_others_stay() {
        let dir = Dir::new("others");
        let test = dir.open();
        assert!(test.record(&lowered("Spotify")) && test.record(&lowered("Game")));
        assert!(!test.repair(|l| Ok(match l.session.as_str() {
            "Spotify" => Restored::Done,
            _ => Restored::NoSession,
        })));
        assert_eq!(dir.open().0.left.lock().unwrap()[..], [lowered("Game")]);
    }

    #[test]
    fn a_volume_that_cannot_be_written_down_is_refused() {
        let dir = Dir::new("blocked");
        std::fs::create_dir_all(&dir.0).unwrap();
        // A file where the folder should be.
        std::fs::write(dir.0.join("file"), b"").unwrap();
        for path in [Some(dir.0.join("file").join(FILE)), None] {
            let test = SilencingTest::load(path);
            assert!(!test.record(&lowered("Spotify")));
            assert!(test.repair(|_| panic!("nothing was changed")));
        }
    }

    #[test]
    fn a_file_that_makes_no_sense_changes_no_volume() {
        let dir = Dir::new("bad");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE);
        std::fs::write(&path, b"not json").unwrap();
        assert!(dir.open().repair(|_| panic!("unreadable")));
        assert!(!path.exists() && path.with_extension("bad").exists());
        std::fs::write(
            &path,
            br#"{"lowered":[{"session":"x","was":7.0,"set":[0.002],"later":1}]}"#,
        )
        .unwrap();
        assert!(dir.open().repair(|_| panic!("no session has volume 7")));
    }

    #[test]
    fn the_file_keeps_the_newest_32() {
        let dir = Dir::new("many");
        let test = dir.open();
        for i in 0..40 {
            assert!(test.record(&lowered(&i.to_string())));
        }
        let left = dir.open().0.left.lock().unwrap().clone();
        assert_eq!(left.len(), MAX_LEFT);
        assert_eq!((&*left[0].session, &*left[31].session), ("8", "39"));
    }

    #[tokio::test]
    async fn one_test_runs_at_a_time_and_a_stop_waits_for_its_end() {
        let test = SilencingTest::default();
        let running = test.begin().unwrap();
        assert!(test.begin().is_err() && test.running());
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
        assert!(test.begin().is_ok());
    }
}
