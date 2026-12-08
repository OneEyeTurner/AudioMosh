//! The stage bars. The page asks for the stage's band levels while it shows them, and a task per
//! room has the engine measure the stage only then and sends the levels as `stage://levels` about
//! 30 times a second while the stage makes a sound. The engine measures off the audio callback;
//! see `Session::stage_levels`.

use std::sync::Arc;
use std::time::Duration;

use mosh_audio::levels::BANDS;
use mosh_engine::Session;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

/// About 30 frames a second.
const EVERY: Duration = Duration::from_millis(33);

/// Whether the page shows the bars now: in a room, with the window visible and motion allowed.
pub struct Wanted(watch::Sender<bool>);

impl Default for Wanted {
    fn default() -> Self {
        Self(watch::channel(false).0)
    }
}

/// The page shows the stage bars (`on`), or hides them, is hidden itself, or reduces motion.
#[tauri::command]
pub fn set_stage_levels(on: bool, wanted: State<'_, Wanted>) {
    wanted.0.send_replace(on);
}

/// Sends the stage's levels to the page for one room, until the room's tasks are aborted.
pub fn follow(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    let wanted = app.state::<Wanted>().0.subscribe();
    spawn(run(app, session, wanted))
}

async fn run(app: AppHandle, session: Arc<Session>, mut wanted: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frames = Frames::default();
    let mut measuring = false;
    loop {
        let on = *wanted.borrow_and_update();
        if on != measuring {
            session.measure_stage(on);
            measuring = on;
            // A page that asks again shows the next frame, at rest or not, so no frame it kept
            // from before stays up.
            frames = Frames { at_rest: !on };
        }
        if !on {
            if wanted.changed().await.is_err() {
                return;
            }
            continue;
        }
        tokio::select! {
            _ = tick.tick() => {}
            r = wanted.changed() => {
                if r.is_err() {
                    return;
                }
                continue;
            }
        }
        if let Some(frame) = frames.next(session.stage_levels()) {
            let _ = app.emit("stage://levels", frame);
        }
    }
}

/// Which frames go to the page: every frame with a sound in it, then one at rest when the stage
/// falls silent, and nothing more until it sounds again. The first frame after the page asks
/// again always goes.
#[derive(Debug)]
struct Frames {
    at_rest: bool,
}

impl Default for Frames {
    fn default() -> Self {
        // The page starts the bars at rest.
        Self { at_rest: true }
    }
}

impl Frames {
    fn next(&mut self, levels: [f32; BANDS]) -> Option<[u8; BANDS]> {
        let frame = quantize(levels);
        let rest = frame == [0; BANDS];
        if rest && self.at_rest {
            return None;
        }
        self.at_rest = rest;
        Some(frame)
    }
}

/// 0 to 255 a band, bass first: as fine as a bar 56 pixels tall can show, and a short event.
fn quantize(levels: [f32; BANDS]) -> [u8; BANDS] {
    levels.map(|l| (l.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_become_bytes_and_bad_values_stay_in_range() {
        let q = quantize([0.0, 1.0, 0.5, -1.0, 2.0, f32::NAN, 0.001]);
        assert_eq!(q, [0, 255, 128, 0, 255, 0, 0]);
    }

    #[test]
    fn a_silent_stage_sends_one_frame_at_rest_and_then_nothing() {
        let mut f = Frames::default();
        assert_eq!(f.next([0.0; BANDS]), None, "the bars start at rest");
        let loud = [0.9, 0.5, 0.0, 0.0, 0.0, 0.0, 0.1];
        assert!(f.next(loud).is_some());
        assert!(f.next(loud).is_some(), "every frame with sound goes");
        assert_eq!(f.next([0.0; BANDS]), Some([0; BANDS]), "one frame at rest");
        assert_eq!(f.next([0.0; BANDS]), None);
        assert_eq!(
            f.next([0.0001; BANDS]),
            None,
            "too quiet to show is at rest"
        );
        assert!(f.next(loud).is_some(), "sound again");
    }

    #[test]
    fn a_page_that_asks_again_gets_a_frame_even_at_rest() {
        // As `run` sets it when the page asks again over a silent stage.
        let mut f = Frames { at_rest: false };
        assert_eq!(
            f.next([0.0; BANDS]),
            Some([0; BANDS]),
            "clears what the page kept"
        );
        assert_eq!(f.next([0.0; BANDS]), None);
    }
}
