//! The taps of the shares that run, and the mute the stage hand-off puts on them. No Core Audio call
//! of its own, so its tests run on every OS.
//!
//! A switch of a running tap can block for good, and on a CI runner whose permission question
//! nobody answered it stopped Core Audio for every process
//! (`docs/design/hear-with-room/sources.md`, section 5). So a tap is switched only once it has
//! delivered sound, with a deadline, and with the list unlocked.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::AppMatch;
use crate::silencing::TestError;
use crate::silencing::deadline::Calls;
use crate::silencing::tap::Server;

/// The handle on one tap that macOS runs.
pub trait Switch: Send + Sync + 'static {
    fn id(&self) -> u32;
    /// May block for good.
    fn set_muted(&self, muted: bool) -> Result<(), String>;
}

pub struct Tap<C> {
    /// The matches the share was opened with.
    apps: Vec<AppMatch>,
    control: C,
    /// Set by the IO proc at the first sample that is not zero. macOS hands over zeros until it may
    /// record audio, so sound proves that the permission question is answered.
    heard: Arc<AtomicBool>,
    muted: AtomicBool,
    /// Whether the tap is being destroyed or gone. Locked through each switch, so no switch ever
    /// reaches a tap that is gone, or another one that macOS gave its id.
    ended: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<C: Switch> Tap<C> {
    pub fn new(apps: Vec<AppMatch>, control: C, heard: Arc<AtomicBool>, muted: bool) -> Tap<C> {
        Tap {
            apps,
            control,
            heard,
            muted: AtomicBool::new(muted),
            ended: Mutex::new(false),
        }
    }

    /// Returns once no switch is under way, and no later one starts. It waits for a switch that
    /// hangs, so call it only under a deadline.
    pub fn end(&self) {
        *lock(&self.ended) = true;
    }

    /// Whether the share goes on. `delivers` asks Core Audio, so it is not called while a call may
    /// hang there. Once Core Audio is stuck, a tap that still mutes its apps ends: nothing else can
    /// give them their sound back. Any other goes on with what it gets.
    pub fn goes_on(&self, server: &Server, delivers: impl FnOnce() -> bool) -> bool {
        if server.stuck() {
            return !self.muted.load(Ordering::Relaxed);
        }
        server.unanswered() || delivers()
    }

    fn set(&self, muted: bool) -> Result<(), TestError> {
        self.control
            .set_muted(muted)
            .map_err(|e| TestError::Backend(format!("muting the shared app: {e}")))?;
        self.muted.store(muted, Ordering::Relaxed);
        Ok(())
    }

    fn switch(
        &self,
        calls: &Calls<Infallible, ()>,
        muted: bool,
        within: Duration,
    ) -> Result<(), TestError> {
        calls.begin("switching the mute of a shared app", within)?;
        let ended = lock(&self.ended);
        let switched = if *ended { Ok(()) } else { self.set(muted) };
        if calls.end().is_ok() {
            return switched;
        }
        // The hand-off gave up on this mute, and macOS may have applied it even if the answer is an
        // error. A late unmute is still welcome.
        if muted && !*ended {
            calls.clean_up("taking back a late mute", within, || {
                let _ = self.set(false);
            });
        }
        Err(TestError::NotAnswering)
    }
}

/// A running tap of an app share that has delivered sound, as the stage hand-off sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTap {
    pub id: u32,
    pub apps: Vec<AppMatch>,
    pub muted: bool,
}

/// The taps of the app shares that run. A tap holds exactly the processes its share picked, so
/// muting it mutes just the shared app.
pub struct Taps<C>(Mutex<Vec<Arc<Tap<C>>>>);

impl<C: Switch> Taps<C> {
    pub const fn new() -> Taps<C> {
        Taps(Mutex::new(Vec::new()))
    }

    pub fn add(&self, tap: Arc<Tap<C>>) {
        lock(&self.0).push(tap);
    }

    pub fn remove(&self, tap: &Arc<Tap<C>>) {
        lock(&self.0).retain(|t| !Arc::ptr_eq(t, tap));
    }

    /// The taps that may be switched. A silent one is left out like a player with no stream, and
    /// the hand-off mutes it at the first check after its first sound.
    fn heard(&self) -> Vec<Arc<Tap<C>>> {
        lock(&self.0)
            .iter()
            .filter(|t| t.heard.load(Ordering::Relaxed))
            .cloned()
            .collect()
    }

    pub fn list(&self) -> Vec<LiveTap> {
        self.heard()
            .iter()
            .map(|t| LiveTap {
                id: t.control.id(),
                apps: t.apps.clone(),
                muted: t.muted.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// Sets the mute of each listed tap of `apps` that still runs, each `within` its deadline. A tap
    /// that stopped took its mute with it, and a tap macOS gave its id since belongs to another
    /// share, so neither is touched.
    pub fn set_muted(
        &self,
        server: &Server,
        within: Duration,
        apps: &[AppMatch],
        changes: &[(u32, bool)],
    ) -> Result<(), TestError> {
        let taps = self.heard();
        let changes: Vec<(Arc<Tap<C>>, bool)> = changes
            .iter()
            .filter_map(|&(id, muted)| {
                let tap = taps.iter().find(|t| t.control.id() == id && t.apps == apps);
                Some((Arc::clone(tap?), muted))
            })
            .collect();
        if changes.is_empty() {
            return Ok(());
        }
        server.bounded(
            move |calls| {
                changes
                    .iter()
                    .try_for_each(|(tap, muted)| tap.switch(calls, *muted, within))
            },
            |never: Infallible| match never {},
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(60);

    /// A tap of a fake macOS. Each switch is told to `says`, and waits for `hang` if there is one.
    struct Fake {
        id: u32,
        says: Sender<bool>,
        hang: Option<Mutex<Receiver<()>>>,
    }

    impl Switch for Fake {
        fn id(&self) -> u32 {
            self.id
        }
        fn set_muted(&self, muted: bool) -> Result<(), String> {
            let _ = self.says.send(muted);
            if let Some(hang) = &self.hang {
                let _ = lock(hang).recv();
            }
            Ok(())
        }
    }

    fn apps() -> Vec<AppMatch> {
        vec![AppMatch::Name("Spotify".into())]
    }

    fn tap(id: u32, heard: bool, hang: Option<Receiver<()>>) -> (Arc<Tap<Fake>>, Receiver<bool>) {
        let (says, said) = channel();
        let hang = hang.map(Mutex::new);
        let fake = Fake { id, says, hang };
        let heard = Arc::new(AtomicBool::new(heard));
        (Arc::new(Tap::new(apps(), fake, heard, false)), said)
    }

    fn live(taps: &[&Arc<Tap<Fake>>]) -> Arc<Taps<Fake>> {
        let list = Arc::new(Taps::new());
        taps.iter().for_each(|t| list.add(Arc::clone(t)));
        list
    }

    #[test]
    fn a_tap_is_muted_only_once_it_has_delivered_sound() {
        let server = Server::new();
        let (tap, said) = tap(7, false, None);
        let taps = live(&[&tap]);
        assert!(taps.list().is_empty());
        taps.set_muted(&server, LONG, &apps(), &[(7, true)])
            .unwrap();
        assert!(said.try_recv().is_err(), "switched without the permission");

        tap.heard.store(true, Ordering::Relaxed);
        let muted = || taps.list().iter().map(|t| t.muted).collect::<Vec<_>>();
        assert_eq!(muted(), [false]);
        for mute in [true, false] {
            taps.set_muted(&server, LONG, &apps(), &[(7, mute)])
                .unwrap();
            assert_eq!(said.try_recv(), Ok(mute));
            assert_eq!(muted(), [mute]);
        }
    }

    #[test]
    fn a_tap_of_another_share_or_one_that_left_the_list_is_never_switched() {
        let server = Server::new();
        let (tap, said) = tap(7, true, None);
        let taps = live(&[&tap]);
        let other = [AppMatch::Name("Music".into())];
        taps.set_muted(&server, LONG, &other, &[(7, true)]).unwrap();
        taps.set_muted(&server, LONG, &apps(), &[(8, true)])
            .unwrap();
        taps.remove(&tap);
        taps.set_muted(&server, LONG, &apps(), &[(7, true)])
            .unwrap();
        assert!(said.try_recv().is_err());
    }

    #[test]
    fn the_list_is_open_while_a_switch_waits_for_macos() {
        let server = Server::new();
        let (release, hang) = channel();
        let (tap_7, said) = tap(7, true, Some(hang));
        let taps = live(&[&tap_7]);
        std::thread::scope(|s| {
            s.spawn(|| taps.set_muted(&server, LONG, &apps(), &[(7, true)]));
            assert_eq!(said.recv_timeout(LONG), Ok(true));
            let (new, _) = tap(8, true, None);
            taps.add(Arc::clone(&new));
            assert_eq!(taps.list().len(), 2);
            taps.remove(&new);
            assert!(
                tap_7.goes_on(&server, || panic!("this call could hang")),
                "a share goes on meanwhile"
            );
            drop(release);
        });
        assert!(taps.list()[0].muted);
    }

    #[test]
    fn a_mute_that_misses_its_deadline_is_given_up_and_taken_back() {
        let server = Server::new();
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        let taps = live(&[&tap]);
        let started = Instant::now();
        let mute = || taps.set_muted(&server, SHORT, &apps(), &[(7, true)]);
        assert!(matches!(mute(), Err(TestError::NotAnswering)));
        assert!(started.elapsed() < LONG / 2);
        assert_eq!(said.recv_timeout(LONG), Ok(true));
        assert!(server.stuck());
        assert!(tap.goes_on(&server, || panic!("this call could hang")));

        assert!(matches!(mute(), Err(TestError::NotAnswering)));
        assert!(said.try_recv().is_err(), "a second call went out");

        drop(release);
        assert_eq!(said.recv_timeout(LONG), Ok(false), "the late mute stays");
    }

    /// The player is silent when its unmute hangs, so its share ends, and the end destroys the tap
    /// as soon as macOS answers, never under the switch.
    #[test]
    fn an_unmute_that_misses_its_deadline_ends_the_share() {
        let server = Server::new();
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        tap.muted.store(true, Ordering::Relaxed);
        let taps = live(&[&tap]);
        let unmuted = taps.set_muted(&server, SHORT, &apps(), &[(7, false)]);
        assert!(matches!(unmuted, Err(TestError::NotAnswering)));
        assert_eq!(said.recv_timeout(LONG), Ok(false));
        assert!(!tap.goes_on(&server, || panic!("this call could hang")));

        taps.remove(&tap);
        let (say, destroyed) = channel();
        let ending = Arc::clone(&tap);
        server.let_go("ending a share's tap", LONG, move || {
            ending.end();
            let _ = say.send(());
        });
        assert!(destroyed.recv_timeout(SHORT).is_err(), "under the switch");
        drop(release);
        assert_eq!(destroyed.recv_timeout(LONG), Ok(()));
    }
}
