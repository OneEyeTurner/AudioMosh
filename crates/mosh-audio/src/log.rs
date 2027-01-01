//! Notes for the app's log file, which a friend can send when a share goes wrong on a computer
//! the team does not have. The app sets the sink; without one, as in `mosh`, a note is dropped and
//! its text never built.
//!
//! Never call these from an audio output or capture callback: they lock and allocate. Never note a
//! song, a room's ticket or a token.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

type Sink = Box<dyn Fn(&'static str, &str) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();
/// The last text [`changed`] wrote under each key.
static LAST: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// Past this many keys, [`changed`] forgets them all and writes each again.
const MAX_KEYS: usize = 64;

/// Sends every later note to `f`, with the area it comes from. Only the first call counts.
pub fn set_sink(f: impl Fn(&'static str, &str) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(f));
}

/// Notes `text`.
pub fn note(area: &'static str, text: impl FnOnce() -> String) {
    if let Some(sink) = SINK.get() {
        sink(area, &text());
    }
}

/// Forgets what [`changed`] wrote, so a share that starts says again what it finds, even when that
/// is what the share before it found.
pub fn fresh() {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Notes `text` when it differs from the last one under `key`, for what is read every few seconds.
pub fn changed(area: &'static str, key: &str, text: impl FnOnce() -> String) {
    let Some(sink) = SINK.get() else { return };
    let text = text();
    {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let last = last.get_or_insert_default();
        let key = format!("{area} {key}");
        if last.get(&key) == Some(&text) {
            return;
        }
        if last.len() >= MAX_KEYS && !last.contains_key(&key) {
            last.clear();
        }
        last.insert(key, text.clone());
    }
    sink(area, &text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// One test, because a process has one sink.
    #[test]
    fn a_note_is_written_each_time_and_a_polled_one_only_when_it_changes() {
        note("test", || unreachable!("no sink, so no text is built"));
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = lines.clone();
        set_sink(move |area, text| {
            if area == "test" {
                sink.lock().unwrap().push(text.to_owned());
            }
        });
        let took = || std::mem::take(&mut *lines.lock().unwrap());

        note("test", || "a".into());
        note("test", || "a".into());
        assert_eq!(took(), ["a", "a"]);

        for text in ["late", "late", "answers", "late"] {
            changed("test", "1", || text.into());
        }
        changed("test", "2", || "late".into());
        assert_eq!(took(), ["late", "answers", "late", "late"]);

        for key in 0..MAX_KEYS {
            changed("test", &format!("many {key}"), || "x".into());
        }
        took();
        changed("test", "1", || "late".into());
        assert_eq!(took(), ["late"], "a full map starts again");

        changed("test", "1", || "late".into());
        fresh();
        changed("test", "1", || "late".into());
        assert_eq!(took(), ["late"], "and so does a fresh one");
    }
}
