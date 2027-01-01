//! macOS: the main thread's run loop, which a command-line program must run itself.
// lib.rs gates this module too. The cfg is here as well so CI sees that a change to this file
// needs a macOS run (.github/scripts/changes.cjs).
#![cfg(target_os = "macos")]

use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use objc2::MainThreadMarker;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSDate, NSRunLoop};

/// How long the main run loop runs between looks at whether `f` is done.
const TICK: Duration = Duration::from_millis(100);

/// Runs `f` on a thread of its own while this thread, the main one, runs its run loop, and
/// returns what `f` returns. AppKit updates the apps `NSRunningApplication` lists only on the main
/// run loop, so a program whose main thread does not run it never sees a player that starts after
/// its first look. The app's main thread runs it already. Called on another thread, `f` runs
/// there. A panic in `f` goes on in the caller.
pub fn run_beside<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    if MainThreadMarker::new().is_none() {
        return f();
    }
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("mosh-main".into())
        // The main thread's size, since `f` takes its place.
        .stack_size(8 << 20)
        .spawn(move || {
            let _ = tx.send(f());
        })
        .expect("a thread for the program");
    let run_loop = NSRunLoop::currentRunLoop();
    loop {
        match rx.try_recv() {
            Ok(t) => return t,
            Err(TryRecvError::Disconnected) => match worker.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => unreachable!("the thread sends what `f` returns before it ends"),
            },
            Err(TryRecvError::Empty) => {}
        }
        let start = Instant::now();
        autoreleasepool(|_| {
            run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(TICK.as_secs_f64()))
        });
        // With nothing to wait on yet, the run loop returns at once.
        if let Some(rest) = TICK.checked_sub(start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
