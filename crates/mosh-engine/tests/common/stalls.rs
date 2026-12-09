//! When this test process stopped running. A loaded CI runner can freeze a whole process for most
//! of a second (macOS, 2026-12-09), and audio recorded across such a freeze holds a gap that no
//! engine could avoid. A thread of its own wakes every 5 ms and notes each wake-up that came late;
//! the engine blocking or delaying its own work does not hold this thread up. A stall can still
//! hide a delay of the engine's when it lands inside one of the engine's waits for a fixed time,
//! so a test that passes only by discounting stalls runs again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(5);
/// A wake-up later than this is a stall. A frozen runner wakes a sleeper hundreds of ms late. A
/// running one wakes it up to tens of ms late: macOS CI coalesced timers so that 20 ms caught most
/// of every run (2026-12-09). A gap of 50 ms moves a 600 ms window's level by 8%.
const LATE: Duration = Duration::from_millis(50);

pub struct Stalls {
    seen: Arc<Mutex<Vec<(Instant, Instant)>>>,
    stop: Arc<AtomicBool>,
}

impl Stalls {
    pub fn watch() -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (seen, stop) = (seen.clone(), stop.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let due = Instant::now() + TICK;
                    thread::sleep(TICK);
                    let woke = Instant::now();
                    if woke > due + LATE {
                        seen.lock().unwrap().push((due, woke));
                    }
                }
            });
        }
        Self { seen, stop }
    }

    /// How long the process was stalled between `from` and `to`.
    pub fn within(&self, from: Instant, to: Instant) -> Duration {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|&(a, b)| b.min(to).saturating_duration_since(a.max(from)))
            .sum()
    }

    /// Sleeps until `d` has passed with this process running.
    pub async fn sleep(&self, d: Duration) {
        let from = Instant::now();
        loop {
            let ran = from
                .elapsed()
                .saturating_sub(self.within(from, Instant::now()));
            if ran >= d {
                return;
            }
            tokio::time::sleep(d - ran).await;
        }
    }
}

impl Drop for Stalls {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
