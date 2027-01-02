//! The taps of the shares that run, and the mute the stage hand-off puts on them. No Core Audio call
//! of its own, so its tests run on every OS.
//!
//! A switch of a running tap can block for good, and on a CI runner whose permission question
//! nobody answered it stopped Core Audio for every process
//! (`docs/design/hear-with-room/sources.md`, section 5). So a tap is switched only once it has
//! delivered sound, with a deadline, and with the list unlocked.

use std::cell::RefCell;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{AppInfo, AppMatch};
use crate::control::mixer::{self, Listing, Mixer};
use crate::control::{ControlError, Muted};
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
    /// Whether macOS confirmed a mute in time, and no unmute since.
    muted: AtomicBool,
    /// Whether the tap may be muted: set before a mute is asked for, and cleared only once macOS
    /// confirmed an unmute. So an unmute goes out while the mute is still under way, and waits
    /// behind it on `ended`.
    asked: AtomicBool,
    /// Whether a mute of this tap, or taking one back, missed its deadline. None is asked for
    /// again, as the next could stop the Mac's sound for as long.
    missed: AtomicBool,
    /// Whether the tap is being destroyed or gone. Locked through each switch, so no switch ever
    /// reaches a tap that is gone, or another one that macOS gave its id.
    ended: Mutex<bool>,
    /// Whether macOS said that the tap delivers no more. Set by [`Tap::watch`].
    gone: AtomicBool,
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
            asked: AtomicBool::new(muted),
            missed: AtomicBool::new(false),
            ended: Mutex::new(false),
            gone: AtomicBool::new(false),
        }
    }

    /// Returns once no switch is under way, and no later one starts. It waits for a switch that
    /// hangs, so call it only under a deadline.
    pub fn end(&self) {
        *lock(&self.ended) = true;
    }

    /// Whether the share goes on. It asks Core Audio nothing. While Core Audio is stuck, a tap that
    /// mutes its apps ends: nothing else can give them their sound back. Any other goes on with what
    /// it gets, one whose mute hangs too: the thread of that mute takes it back.
    pub fn goes_on(&self, server: &Server) -> bool {
        !self.gone.load(Ordering::Relaxed)
            && !(server.stuck() && self.muted.load(Ordering::Relaxed))
    }

    /// Asks `delivers` again and again, `every` so long, until it says no twice in a row or the tap
    /// is dropped. One no may pass, as right after the device starts. It asks Core Audio, where the
    /// question may block for good, so it has a thread of its own. It is not asked while another
    /// call may hang there, and a no that came meanwhile is no answer.
    pub fn watch(
        self: &Arc<Self>,
        server: &'static Server,
        every: Duration,
        delivers: impl Fn() -> bool + Send + 'static,
    ) -> std::io::Result<()> {
        let tap = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("tap-watch".into())
            .spawn(move || {
                let mut said_no = false;
                loop {
                    std::thread::sleep(every);
                    let Some(tap) = tap.upgrade() else {
                        return;
                    };
                    let no = !server.unanswered() && !delivers() && !server.unanswered();
                    if no && said_no {
                        tap.gone.store(true, Ordering::Relaxed);
                        return;
                    }
                    said_no = no;
                }
            })?;
        Ok(())
    }

    /// macOS confirmed it.
    fn confirmed(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        self.asked.store(muted, Ordering::Relaxed);
    }

    /// Whether the hand-off leaves this tap alone from now on.
    fn refuses_mutes(&self, server: &Server) -> bool {
        self.missed.load(Ordering::Relaxed) || server.mutes_off()
    }

    /// Undoes a mute that failed or came late: macOS may have applied it even if its answer is an
    /// error, and the hand-off holds nothing it could undo. Without a yes from macOS `asked` stays,
    /// and the next mute or unmute tries again.
    fn take_back(&self, calls: &Calls<Infallible, ()>, within: Duration) {
        calls.clean_up("taking back a mute", within, || {
            if self.control.set_muted(false).is_ok() {
                self.confirmed(false);
            }
        });
    }

    fn switch(
        &self,
        server: &Server,
        calls: &Calls<Infallible, ()>,
        muted: bool,
        within: Duration,
    ) -> Result<(), TestError> {
        calls.begin("switching the mute of a shared app", within)?;
        let ended = lock(&self.ended);
        if *ended {
            return Ok(calls.end()?);
        }
        if muted {
            // An earlier one may have hung while this one waited on the lock.
            calls.check()?;
            if self.refuses_mutes(server) {
                if self.asked.load(Ordering::Relaxed) {
                    self.take_back(calls, within);
                }
                return Err(TestError::Backend(
                    "macOS did not answer an earlier mute of this app".into(),
                ));
            }
            self.asked.store(true, Ordering::Relaxed);
        }
        let switched = self.control.set_muted(muted);
        let in_time = calls.end();
        if muted && (in_time.is_err() || switched.is_err()) {
            // `muted` stays as it was, so the share goes on.
            self.take_back(calls, within);
            if calls.check().is_err() {
                self.missed.store(true, Ordering::Relaxed);
                server.mute_missed();
            }
        } else if switched.is_ok() {
            // A late unmute is still welcome.
            self.confirmed(muted);
        }
        in_time?;
        switched.map_err(|e| TestError::Backend(format!("muting the shared app: {e}")))
    }
}

/// A running tap of an app share that has delivered sound, as the stage hand-off sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveTap {
    pub id: u32,
    pub apps: Vec<AppMatch>,
    /// Whether AudioMosh muted it, or asked macOS to and has no answer yet.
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
                muted: t.muted.load(Ordering::Relaxed) || t.asked.load(Ordering::Relaxed),
            })
            .collect()
    }

    /// Whether a tap of `apps` is audible and stays so, as no mute of it is asked for any more.
    fn stays_audible(&self, server: &Server, apps: &[AppMatch]) -> bool {
        lock(&self.0)
            .iter()
            .any(|t| t.apps == apps && !t.muted.load(Ordering::Relaxed) && t.refuses_mutes(server))
    }

    /// Sets the mute of each listed tap of `apps` that still runs, each `within` its deadline. A tap
    /// that stopped took its mute with it, and a tap macOS gave its id since belongs to another
    /// share, so neither is touched.
    pub fn set_muted(
        &self,
        server: &'static Server,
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
                    .try_for_each(|(tap, muted)| tap.switch(server, calls, *muted, within))
            },
            |never: Infallible| match never {},
        )
    }
}

/// The taps as the streams of the mute rules every OS shares, one stream per tap. `pick` reads what
/// `streams` listed, and `set_mute` touches only taps of the apps `pick` was asked for.
pub struct TapMixer<C: 'static> {
    taps: &'static Taps<C>,
    server: &'static Server,
    within: Duration,
    listed: RefCell<Vec<LiveTap>>,
    apps: RefCell<Vec<AppMatch>>,
}

impl<C: Switch> TapMixer<C> {
    /// Each switch gets `within`.
    pub fn new(taps: &'static Taps<C>, server: &'static Server, within: Duration) -> TapMixer<C> {
        TapMixer {
            taps,
            server,
            within,
            listed: RefCell::default(),
            apps: RefCell::default(),
        }
    }

    /// As [`mixer::mute`]. Once this run mutes no more taps it holds nothing, also for a player
    /// that is silent now, and the person hears why.
    pub fn mute(
        &self,
        apps: &[AppMatch],
        own_pid: u32,
        record: &mut dyn FnMut(&Muted) -> bool,
    ) -> Result<Muted, ControlError> {
        let off = self.server.mutes_off();
        match mixer::mute(self, apps, own_pid, record) {
            Err(ControlError::NotAnswering) => Err(ControlError::NotAnswering),
            _ if off => Err(ControlError::MutesOff),
            muted => muted,
        }
    }

    /// As [`mixer::check`]. False too, so the hand-off lets go, while Core Audio is stuck and for a
    /// player that stays audible: no mute is kept or added then.
    pub fn check(&self, muted: &mut Muted, own_pid: u32) -> Result<bool, ControlError> {
        if self.server.stuck() || self.taps.stays_audible(self.server, &muted.apps) {
            return Ok(false);
        }
        mixer::check(self, muted, own_pid)
    }
}

impl<C: Switch> Mixer for TapMixer<C> {
    /// No user can mute a tap. One that a mute finds muted has a late or a failed mute of ours.
    const ONLY_OURS: bool = true;

    fn streams(&self) -> Listing {
        let taps = self.taps.list();
        let streams = taps
            .iter()
            .map(|t| {
                let info = AppInfo {
                    node: t.id,
                    name: String::new(),
                    node_name: String::new(),
                    binary: None,
                    pid: None,
                };
                (info, t.muted)
            })
            .collect();
        *self.listed.borrow_mut() = taps;
        Listing {
            streams,
            unread: None,
        }
    }

    fn set_mute(&self, changes: &[(u32, bool)]) -> Result<(), ControlError> {
        self.taps
            .set_muted(self.server, self.within, &self.apps.borrow(), changes)
            .map_err(|e| match e {
                TestError::NotAnswering => ControlError::NotAnswering,
                e => ControlError::Backend(e.to_string()),
            })
    }

    /// A share's tap, found by the matches the share was opened with: the hand-off's target is
    /// made from the same capture target.
    fn pick(&self, _: &[AppInfo], apps: &[AppMatch], _: &[u32], _: u32) -> Vec<u32> {
        *self.apps.borrow_mut() = apps.to_vec();
        self.listed
            .borrow()
            .iter()
            .filter(|t| t.apps == apps)
            .map(|t| t.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Unmuted;
    use std::collections::VecDeque;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(60);

    fn server() -> &'static Server {
        Server::fake(|| false)
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + LONG;
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A tap of a fake macOS. Each switch is told to `says`, and waits for a message from `hang` if
    /// there is one. It then fails if the next of `refuses` says so.
    struct Fake {
        id: u32,
        says: Sender<bool>,
        refuses: Mutex<VecDeque<bool>>,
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
            match lock(&self.refuses).pop_front() {
                Some(true) => Err("refused".into()),
                _ => Ok(()),
            }
        }
    }

    fn apps() -> Vec<AppMatch> {
        vec![AppMatch::Name("Spotify".into())]
    }

    fn tap(id: u32, heard: bool, hang: Option<Receiver<()>>) -> (Arc<Tap<Fake>>, Receiver<bool>) {
        let (says, said) = channel();
        let hang = hang.map(Mutex::new);
        let fake = Fake {
            id,
            says,
            refuses: Mutex::default(),
            hang,
        };
        let heard = Arc::new(AtomicBool::new(heard));
        (Arc::new(Tap::new(apps(), fake, heard, false)), said)
    }

    fn live(taps: &[&Arc<Tap<Fake>>]) -> Arc<Taps<Fake>> {
        let list = Arc::new(Taps::new());
        taps.iter().for_each(|t| list.add(Arc::clone(t)));
        list
    }

    fn mixer_of(server: &'static Server, taps: &[&Arc<Tap<Fake>>]) -> TapMixer<Fake> {
        let list = Box::leak(Box::new(Taps::new()));
        taps.iter().for_each(|t| list.add(Arc::clone(t)));
        TapMixer::new(list, server, LONG)
    }

    /// A mute held while the player was silent.
    fn held() -> Muted {
        Muted {
            apps: apps(),
            ours: vec![],
            theirs: vec![],
        }
    }

    /// Has the one mute of `tap` miss its deadline, then lets macOS answer everything again.
    fn miss(server: &'static Server, tap: &Arc<Tap<Fake>>, release: Sender<()>) {
        let muted = live(&[tap]).set_muted(server, SHORT, &apps(), &[(tap.control.id(), true)]);
        assert!(matches!(muted, Err(TestError::NotAnswering)));
        drop(release);
        wait_until("macOS answers again", || !server.stuck());
    }

    #[test]
    fn a_tap_is_muted_only_once_it_has_delivered_sound() {
        let server = server();
        let (tap, said) = tap(7, false, None);
        let taps = live(&[&tap]);
        assert!(taps.list().is_empty());
        taps.set_muted(server, LONG, &apps(), &[(7, true)]).unwrap();
        assert!(said.try_recv().is_err(), "switched without the permission");

        tap.heard.store(true, Ordering::Relaxed);
        let muted = || taps.list().iter().map(|t| t.muted).collect::<Vec<_>>();
        assert_eq!(muted(), [false]);
        for mute in [true, false] {
            taps.set_muted(server, LONG, &apps(), &[(7, mute)]).unwrap();
            assert_eq!(said.try_recv(), Ok(mute));
            assert_eq!(muted(), [mute]);
        }
    }

    #[test]
    fn a_tap_of_another_share_or_one_that_left_the_list_is_never_switched() {
        let server = server();
        let (tap, said) = tap(7, true, None);
        let taps = live(&[&tap]);
        let other = [AppMatch::Name("Music".into())];
        taps.set_muted(server, LONG, &other, &[(7, true)]).unwrap();
        taps.set_muted(server, LONG, &apps(), &[(8, true)]).unwrap();
        taps.remove(&tap);
        taps.set_muted(server, LONG, &apps(), &[(7, true)]).unwrap();
        assert!(said.try_recv().is_err());
    }

    #[test]
    fn the_list_is_open_while_a_switch_waits_for_macos() {
        let server = server();
        let (release, hang) = channel();
        let (tap_7, said) = tap(7, true, Some(hang));
        let taps = live(&[&tap_7]);
        std::thread::scope(|s| {
            s.spawn(|| taps.set_muted(server, LONG, &apps(), &[(7, true)]));
            assert_eq!(said.recv_timeout(LONG), Ok(true));
            let (new, _) = tap(8, true, None);
            taps.add(Arc::clone(&new));
            assert_eq!(taps.list().len(), 2);
            taps.remove(&new);
            assert!(tap_7.goes_on(server), "a share goes on meanwhile");
            drop(release);
        });
        assert!(taps.list()[0].muted);
    }

    /// The stage comes back while a mute is under way, after the hand-off stopped waiting for it and
    /// before its deadline.
    #[test]
    fn an_unmute_waits_behind_a_mute_that_is_still_under_way() {
        let server = server();
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        let taps: &'static _ = Box::leak(Box::new(Taps::new()));
        taps.add(Arc::clone(&tap));
        let mixer = || TapMixer::new(taps, server, LONG);
        // Held while the player was silent, so the check is what mutes it.
        let held = held();
        let mut checked = held.clone();
        let check = std::thread::spawn(move || mixer::check(&mixer(), &mut checked, 0));
        assert_eq!(said.recv_timeout(LONG), Ok(true));

        let unmute = std::thread::spawn(move || mixer::unmute(&mixer(), &held, 0));
        wait_until("the unmute waits or is through", || {
            server.inside() == 2 || unmute.is_finished()
        });
        let _ = release.send(());
        let _ = release.send(());
        assert!(check.join().unwrap().unwrap());
        assert_eq!(unmute.join().unwrap().unwrap(), Unmuted::Whole(1));
        assert_eq!(
            said.try_recv(),
            Ok(false),
            "the mute stays, and nobody holds it"
        );
        assert!(!taps.list()[0].muted);

        drop(release);
        let again = mixer::mute(&mixer(), &apps(), 0, &mut |_| true).unwrap();
        assert_eq!((again.ours, again.theirs), (vec![7], vec![]));
    }

    #[test]
    fn a_mute_that_fails_is_taken_back_at_once() {
        let (tap, said) = tap(7, true, None);
        lock(&tap.control.refuses).push_back(true);
        let mixer = mixer_of(server(), &[&tap]);
        assert!(mixer.mute(&apps(), 0, &mut |_| true).is_err());
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [true, false]);
        assert!(!mixer.taps.list()[0].muted);
        // Nothing hung, so the next one may go out.
        let muted = mixer.mute(&apps(), 0, &mut |_| true).unwrap();
        assert_eq!(muted.ours, [7]);
    }

    /// The player may be silent then, so the next mute must hold it.
    #[test]
    fn a_tap_whose_mute_failed_and_stayed_is_ours_and_is_unmuted() {
        let (tap, said) = tap(7, true, None);
        lock(&tap.control.refuses).extend([true, true]);
        let mixer = mixer_of(server(), &[&tap]);
        assert!(mixer.mute(&apps(), 0, &mut |_| true).is_err());
        assert!(mixer.taps.list()[0].muted);
        let muted = mixer.mute(&apps(), 0, &mut |_| true).unwrap();
        assert_eq!((&muted.ours[..], &muted.theirs[..]), (&[7][..], &[][..]));
        mixer::unmute(&mixer, &muted, 0).unwrap();
        let said: Vec<_> = said.try_iter().collect();
        assert_eq!(said, [true, false, true, false]);
    }

    #[test]
    fn a_late_mute_macos_did_not_take_back_is_taken_back_by_the_next_mute() {
        let server = Server::fake(|| true);
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        lock(&tap.control.refuses).extend([false, true]);
        miss(server, &tap, release);
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [true, false]);
        let mixer = mixer_of(server, &[&tap]);
        assert!(mixer.taps.list()[0].muted, "it may still be muted");

        assert!(mixer.mute(&apps(), 0, &mut |_| true).is_err());
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [false]);
        assert!(!mixer.taps.list()[0].muted);
    }

    /// The hand-off holds a mute with no stream, and its player plays and stays audible.
    #[test]
    fn a_check_lets_go_of_a_tap_that_is_not_muted_again() {
        let server = Server::fake(|| true);
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        // macOS did not take the mute back, so the unmute that follows the check has to.
        lock(&tap.control.refuses).extend([false, true]);
        miss(server, &tap, release);
        let mixer = mixer_of(server, &[&tap]);
        let mut held = held();
        said.try_iter().for_each(drop);
        assert!(!mixer.check(&mut held, 0).unwrap());
        assert!(said.try_recv().is_err());
        mixer::unmute(&mixer, &held, 0).unwrap();
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [false]);
        assert!(!mixer.check(&mut held, 0).unwrap());
    }

    #[test]
    fn after_two_missed_mutes_no_tap_is_muted_any_more() {
        let server = Server::fake(|| true);
        let (other, _) = tap(1, true, None);
        let muted_before = mixer_of(server, &[&other]);
        let mut kept = muted_before.mute(&apps(), 0, &mut |_| true).unwrap();
        let (third, said) = tap(4, true, None);
        let mixer = mixer_of(server, &[&third]);
        for id in [2, 3] {
            let muted = mixer.mute(&apps(), 0, &mut |_| true).unwrap();
            mixer::unmute(&mixer, &muted, 0).unwrap();
            let (release, hang) = channel();
            miss(server, &tap(id, true, Some(hang)).0, release);
        }
        said.try_iter().for_each(drop);

        let off = |m: &TapMixer<Fake>| m.mute(&apps(), 0, &mut |_| true);
        assert!(matches!(off(&mixer), Err(ControlError::MutesOff)));
        assert!(!mixer.check(&mut held(), 0).unwrap());
        assert!(said.try_recv().is_err(), "a third share was muted");
        third.heard.store(false, Ordering::Relaxed);
        assert!(matches!(off(&mixer), Err(ControlError::MutesOff)));
        assert!(!mixer.check(&mut held(), 0).unwrap(), "silent for now");
        // A mute that holds already is kept, and can end.
        assert!(muted_before.check(&mut kept, 0).unwrap());
        mixer::unmute(&muted_before, &kept, 0).unwrap();
        assert!(!muted_before.taps.list()[0].muted);
    }

    /// Nothing may ask Core Audio while a call hangs there, and the share goes on through that.
    #[test]
    fn a_share_ends_when_macos_says_so_and_never_waits_for_the_answer() {
        const SOON: Duration = Duration::from_millis(1);
        let server = server();
        let (tap_7, _) = tap(7, true, None);
        let (ask, asked) = channel();
        let (answer, answers) = channel();
        let answers = Mutex::new(answers);
        tap_7
            .watch(server, SOON, move || {
                let _ = ask.send(());
                lock(&answers).recv().unwrap_or(false)
            })
            .unwrap();
        asked.recv_timeout(LONG).unwrap();
        assert!(tap_7.goes_on(server), "the question hangs");

        let (release, hang) = channel::<()>();
        std::thread::scope(|s| {
            s.spawn(|| {
                server.let_go("ending another tap", LONG, move || {
                    let _ = hang.recv();
                })
            });
            wait_until("a call is under way", || server.inside() == 1);
            answer.send(false).unwrap();
            assert!(asked.recv_timeout(SHORT).is_err(), "asked meanwhile");
            assert!(tap_7.goes_on(server), "a no that came meanwhile counted");
            drop(release);
        });
        // One no alone passes, however often. Each question proves that the answer before it is in.
        for delivers in [false, true, false, true, false] {
            asked.recv_timeout(LONG).unwrap();
            answer.send(delivers).unwrap();
        }
        asked.recv_timeout(LONG).unwrap();
        assert!(tap_7.goes_on(server), "one no ended the share");
        answer.send(false).unwrap();
        wait_until("the share ends", || !tap_7.goes_on(server));
    }

    #[test]
    fn the_watch_waits_before_it_asks_and_ends_with_the_tap() {
        let (tap, _) = tap(7, true, None);
        let (ask, asked) = channel();
        let started = Instant::now();
        tap.watch(server(), SHORT, move || ask.send(()).is_ok())
            .unwrap();
        asked.recv_timeout(LONG).unwrap();
        assert!(started.elapsed() >= SHORT, "asked as soon as it started");
        drop(tap);
        let end = Instant::now() + LONG;
        while asked.recv_timeout(LONG).is_ok() {
            assert!(Instant::now() < end, "it still asks");
        }
    }

    #[test]
    fn a_mute_that_misses_its_deadline_is_given_up_and_taken_back() {
        static ANSWERS: AtomicBool = AtomicBool::new(false);
        let server = Server::fake(|| ANSWERS.load(Ordering::Relaxed));
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        let taps = live(&[&tap]);
        let started = Instant::now();
        let mute = || taps.set_muted(server, SHORT, &apps(), &[(7, true)]);
        assert!(matches!(mute(), Err(TestError::NotAnswering)));
        assert!(started.elapsed() < LONG / 2);
        assert_eq!(said.recv_timeout(LONG), Ok(true));
        assert!(server.stuck());
        assert!(tap.goes_on(server));

        assert!(matches!(mute(), Err(TestError::NotAnswering)));
        assert!(said.try_recv().is_err(), "a second call went out");

        // The late mute comes back, and its thread hangs again as it takes the mute back.
        release.send(()).unwrap();
        assert_eq!(said.recv_timeout(LONG), Ok(false), "the late mute stays");
        assert!(tap.goes_on(server), "the late mute ended the share");
        assert!(taps.list()[0].muted, "it may still be muted");

        ANSWERS.store(true, Ordering::Relaxed);
        drop(release);
        wait_until("macOS answers again", || !server.stuck());
        assert!(!taps.list()[0].muted);
        assert!(tap.goes_on(server));
        assert!(mute().is_err());
        assert!(said.try_recv().is_err(), "this tap is muted again");
        assert!(!server.stuck());
    }

    #[test]
    fn a_mute_nobody_waits_for_any_more_is_not_asked_for() {
        let server = server();
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        let taps = live(&[&tap]);
        std::thread::scope(|s| {
            s.spawn(|| taps.set_muted(server, LONG, &apps(), &[(7, true)]));
            assert_eq!(said.recv_timeout(LONG), Ok(true));
            let second = taps.set_muted(server, SHORT, &apps(), &[(7, true)]);
            assert!(matches!(second, Err(TestError::NotAnswering)));
            drop(release);
        });
        wait_until("both are through", || server.inside() == 0);
        assert!(said.try_recv().is_err(), "the late one went out");
    }

    /// The player is silent when its unmute hangs, so its share ends, and the end destroys the tap
    /// as soon as macOS answers, never under the switch.
    #[test]
    fn an_unmute_that_misses_its_deadline_ends_the_share() {
        let server = server();
        let (release, hang) = channel();
        let (tap, said) = tap(7, true, Some(hang));
        tap.muted.store(true, Ordering::Relaxed);
        let taps = live(&[&tap]);
        let unmuted = taps.set_muted(server, SHORT, &apps(), &[(7, false)]);
        assert!(matches!(unmuted, Err(TestError::NotAnswering)));
        assert_eq!(said.recv_timeout(LONG), Ok(false));
        assert!(!tap.goes_on(server));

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
