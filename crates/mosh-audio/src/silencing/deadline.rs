//! Runs work on a thread of its own, with a deadline for each call that could hang: the silencing
//! tests, the stage hand-off's mute of a shared app, the start and the end of a share, the lists of
//! apps and devices, and the opening and closing of the output device.
//!
//! Core Audio's server can stop answering, and a call into it then blocks with no way to cancel it.
//! So the thread that makes the calls owns every object they return, and [`run`] only listens: the
//! thread says which call it begins and how long that one may take. Past that, `run` returns and
//! leaves the thread alone. Should the call come back after all, the thread finds that nobody
//! waits, does nothing new, and drops what it holds.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::TestError;
use crate::log;

enum Told<Q> {
    Begins(&'static str, Duration),
    Ends,
    Asks(Q),
}

/// Why [`run`] has no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// This call did not come back within this time. Its thread still waits for it.
    Late(&'static str, Duration),
    /// The thread panicked or never started.
    Died,
}

/// Nobody waits for this thread any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left;

impl From<Left> for TestError {
    fn from(_: Left) -> Self {
        TestError::NotAnswering
    }
}

/// The test's side: it says what it does, and asks what only the caller may answer.
pub struct Calls<Q, A> {
    tell: Sender<Told<Q>>,
    answers: Receiver<A>,
    left: Arc<AtomicBool>,
    now: Cell<Option<(&'static str, Instant)>>,
}

impl<Q, A> Calls<Q, A> {
    /// An error once nobody waits for this thread any more.
    pub fn check(&self) -> Result<(), Left> {
        if self.left.load(Ordering::Acquire) {
            Err(Left)
        } else {
            Ok(())
        }
    }

    /// From here on the test may take `within`, until [`Calls::end`] or the next `begin`.
    pub fn begin(&self, what: &'static str, within: Duration) -> Result<(), Left> {
        self.now.set(Some((what, Instant::now())));
        let _ = self.tell.send(Told::Begins(what, within));
        self.check()
    }

    pub fn end(&self) -> Result<(), Left> {
        let now = self.now.take();
        let _ = self.tell.send(Told::Ends);
        let waited = self.check();
        if let (Err(Left), Some((what, since))) = (waited, now) {
            log::note("silencing", || {
                let secs = since.elapsed().as_secs();
                format!("{what} came back after {secs} s, when nobody waited any more")
            });
        }
        waited
    }

    /// Runs `f`, one call or a few that belong together. What it returns too late is dropped here.
    pub fn call<T>(
        &self,
        what: &'static str,
        within: Duration,
        f: impl FnOnce() -> T,
    ) -> Result<T, Left> {
        self.begin(what, within)?;
        let out = f();
        self.end()?;
        Ok(out)
    }

    /// Runs `f` even when nobody waits any more, to let go of what this thread holds.
    pub fn clean_up(&self, what: &'static str, within: Duration, f: impl FnOnce()) {
        let _ = self.begin(what, within);
        f();
        let _ = self.end();
    }

    /// The caller's answer, which also proves that it still waits. No deadline runs meanwhile.
    pub fn ask(&self, question: Q) -> Result<A, Left> {
        self.check()?;
        self.now.set(None);
        self.tell.send(Told::Asks(question)).map_err(|_| Left)?;
        self.answers.recv().map_err(|_| Left)
    }
}

/// Runs `test` on a thread of its own, answers what it asks here, and returns its result, or the
/// call that missed its deadline. It never joins the thread.
pub fn run<T, Q, A>(
    test: impl FnOnce(&Calls<Q, A>) -> T + Send + 'static,
    mut answer: impl FnMut(Q) -> A,
) -> Result<T, Ended>
where
    T: Send + 'static,
    Q: Send + 'static,
    A: Send + 'static,
{
    let (tell, told) = channel();
    let (reply, answers) = channel();
    let (finish, finished) = channel();
    let left = Arc::new(AtomicBool::new(false));
    let calls = Calls {
        tell,
        answers,
        left: Arc::clone(&left),
        now: Cell::new(None),
    };
    std::thread::Builder::new()
        .name("core-audio".into())
        .spawn(move || {
            let _ = finish.send(test(&calls));
        })
        .map_err(|_| Ended::Died)?;

    let mut now: Option<(&'static str, Duration, Instant)> = None;
    loop {
        let next = match now {
            Some((_, within, since)) => told.recv_timeout(within.saturating_sub(since.elapsed())),
            None => told.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match (next, now) {
            (Ok(Told::Begins(what, within)), _) => now = Some((what, within, Instant::now())),
            (Ok(Told::Ends), _) => now = None,
            (Ok(Told::Asks(question)), _) => {
                now = None;
                let _ = reply.send(answer(question));
            }
            (Err(RecvTimeoutError::Timeout), Some((what, within, _))) => {
                // A call that comes back right now may pass its check first. The thread then
                // makes one more call before it finds out, and `ask` still refuses it.
                left.store(true, Ordering::Release);
                return Err(Ended::Late(what, within));
            }
            // The thread is through with `calls`: its result is here, unless it panicked.
            (Err(_), _) => return finished.recv().map_err(|_| Ended::Died),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(60);

    /// A call into Core Audio that does not answer until the test lets it.
    fn stuck() -> (Sender<()>, impl FnOnce() + Send + 'static) {
        let (release, released) = mpsc::channel::<()>();
        (release, move || {
            let _ = released.recv();
        })
    }

    #[test]
    fn a_call_that_never_returns_ends_the_test_at_its_deadline() {
        let (_hold, hang) = stuck();
        let started = Instant::now();
        let ended = run(
            move |calls: &Calls<(), ()>| calls.call("switching the tap", SHORT, hang),
            |()| (),
        );
        assert_eq!(ended, Err(Ended::Late("switching the tap", SHORT)));
        assert!(started.elapsed() >= SHORT);
        assert!(started.elapsed() < LONG / 2, "{:?}", started.elapsed());
    }

    #[test]
    fn a_test_whose_calls_answer_returns_its_result_and_its_questions() {
        let mut asked = Vec::new();
        let ended = run(
            |calls: &Calls<u32, bool>| {
                let two = calls.call("adding", LONG, || 1 + 1)?;
                Ok::<_, Left>((two, calls.ask(7)?, calls.ask(8)?))
            },
            |q| {
                asked.push(q);
                q == 7
            },
        );
        assert_eq!(ended, Ok(Ok((2, true, false))));
        assert_eq!(asked, [7, 8]);
    }

    /// The person may take long over a question, and the test works between two calls.
    #[test]
    fn only_a_call_has_a_deadline() {
        let ended = run(
            |calls: &Calls<(), ()>| {
                calls.call("quick", SHORT, || ())?;
                std::thread::sleep(SHORT * 3);
                calls.begin("building", SHORT)?;
                calls.ask(())?;
                calls.begin("waiting for the permission", LONG)?;
                std::thread::sleep(SHORT * 3);
                calls.end()
            },
            |()| std::thread::sleep(SHORT * 3),
        );
        assert_eq!(ended, Ok(Ok(())));
    }

    #[test]
    fn a_test_that_wakes_up_late_does_nothing_new_and_lets_go_of_what_it_holds() {
        let (release, hang) = stuck();
        let (say, said) = mpsc::channel();
        let ended = run(
            move |calls: &Calls<(), ()>| {
                let late = calls.call("switching the tap", SHORT, hang);
                let _ = say.send(("late", late.is_err()));
                let next = calls.call("the next call", LONG, || say.send(("next ran", true)));
                let _ = say.send(("next refused", next.is_err()));
                // What the crash test asks right before it kills AudioMosh.
                let _ = say.send(("question refused", calls.ask(()).is_err()));
                calls.clean_up("destroying the tap", LONG, || {
                    let _ = say.send(("let go", true));
                });
            },
            |()| panic!("nobody may be asked any more"),
        );
        assert!(matches!(ended, Err(Ended::Late(..))));
        release.send(()).unwrap();
        for what in ["late", "next refused", "question refused", "let go"] {
            assert_eq!(said.recv_timeout(LONG), Ok((what, true)));
        }
    }

    #[test]
    fn a_test_that_panics_is_no_result() {
        let ended = run(|_: &Calls<(), ()>| panic!("the test fails"), |()| ());
        assert_eq!(ended, Err::<(), _>(Ended::Died));
    }
}
