//! The stage visuals. The page asks for the stage's band levels and beat count while it shows them,
//! and a task per room has the engine measure the stage only then and sends them as
//! `stage://levels` about 30 times a second while the stage makes a sound. In a Multi room it also
//! sends every seat's bands as `stage://seats`, `[member, source, b0..b6]` per seat, first seat
//! first, under the same rules. The engine measures off the audio callback; see
//! `Session::stage_levels` and `Session::seat_levels`.

use std::sync::Arc;
use std::time::Duration;

use mosh_audio::levels::{BANDS, Reading};
use mosh_core::ids::StreamKey;
use mosh_core::room::Mode;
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
    let mut seat_frames = SeatFrames::default();
    let mut measuring = false;
    loop {
        let on = *wanted.borrow_and_update();
        if on != measuring {
            session.measure_stage(on);
            measuring = on;
            // A page that asks again shows the next frame, at rest or not, so no frame it kept
            // from before stays up.
            frames = Frames { at_rest: !on };
            seat_frames = SeatFrames { at_rest: !on };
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
        if session.room().state().borrow().mode == Mode::Multi {
            if let Some(frame) = seat_frames.next(&session.seat_levels()) {
                let _ = app.emit("stage://seats", frame);
            }
        } else {
            // The first frame in Multi goes whatever the last one was.
            seat_frames.at_rest = false;
        }
    }
}

/// Which frames go to the page: every frame with a sound in it, then one at rest when the stage
/// falls silent, and nothing more until it sounds again. The first frame after the page asks
/// again always goes. A frame is the seven bands as bytes and the beat count as the eighth, which
/// rides along in every frame sent and never decides whether one goes.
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
    fn next(&mut self, reading: Reading) -> Option<[u8; BANDS + 1]> {
        let bands = quantize(reading.bands);
        let rest = bands == [0; BANDS];
        if rest && self.at_rest {
            return None;
        }
        self.at_rest = rest;
        let mut frame = [reading.beats; BANDS + 1];
        frame[..BANDS].copy_from_slice(&bands);
        Some(frame)
    }
}

/// Which `stage://seats` frames go to the page, by the rules of [`Frames`]: every frame in which
/// any seat has a band above 0, then one at rest when all fall silent or the stage empties (a
/// frame of no seats at all), and nothing more until one sounds again.
#[derive(Debug)]
struct SeatFrames {
    at_rest: bool,
}

impl Default for SeatFrames {
    fn default() -> Self {
        // The page starts the bars at rest.
        Self { at_rest: true }
    }
}

impl SeatFrames {
    /// One `[member, source, b0..b6]` per seat, first seat first.
    fn next(&mut self, seats: &[(StreamKey, [f32; BANDS])]) -> Option<Vec<[u8; BANDS + 2]>> {
        let frame: Vec<_> = seats
            .iter()
            .map(|(key, bands)| {
                let mut seat = [key.member.0; BANDS + 2];
                seat[1] = key.source.0;
                seat[2..].copy_from_slice(&quantize(*bands));
                seat
            })
            .collect();
        let rest = frame.iter().all(|seat| seat[2..] == [0; BANDS]);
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
    use mosh_core::ids::{MemberIdx, SourceId};

    #[test]
    fn levels_become_bytes_and_bad_values_stay_in_range() {
        let q = quantize([0.0, 1.0, 0.5, -1.0, 2.0, f32::NAN, 0.001]);
        assert_eq!(q, [0, 255, 128, 0, 255, 0, 0]);
    }

    fn reading(bands: [f32; BANDS], beats: u8) -> Reading {
        Reading { bands, beats }
    }

    #[test]
    fn a_silent_stage_sends_one_frame_at_rest_and_then_nothing() {
        let mut f = Frames::default();
        let silent = Reading::default();
        assert_eq!(f.next(silent), None, "the bars start at rest");
        let loud = reading([0.9, 0.5, 0.0, 0.0, 0.0, 0.0, 0.1], 0);
        assert!(f.next(loud).is_some());
        assert!(f.next(loud).is_some(), "every frame with sound goes");
        assert_eq!(f.next(silent), Some([0; BANDS + 1]), "one frame at rest");
        assert_eq!(f.next(silent), None);
        assert_eq!(
            f.next(reading([0.0001; BANDS], 0)),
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
            f.next(Reading::default()),
            Some([0; BANDS + 1]),
            "clears what the page kept"
        );
        assert_eq!(f.next(Reading::default()), None);
    }

    #[test]
    fn the_beat_count_is_the_eighth_byte_of_every_frame_sent() {
        let mut f = Frames::default();
        let loud = [0.9, 0.5, 0.0, 0.0, 0.0, 0.0, 0.1];
        assert_eq!(
            f.next(reading(loud, 7)),
            Some([230, 128, 0, 0, 0, 0, 26, 7])
        );
        assert_eq!(f.next(reading(loud, 255)).map(|b| b[BANDS]), Some(255));
        assert_eq!(
            f.next(reading(loud, 0)).map(|b| b[BANDS]),
            Some(0),
            "wrapped"
        );
        // The frame at rest keeps the count, so the page never sees it jump back.
        assert_eq!(
            f.next(reading([0.0; BANDS], 9)),
            Some([0, 0, 0, 0, 0, 0, 0, 9])
        );
    }

    fn seat(member: u8, source: u8, bands: [f32; BANDS]) -> (StreamKey, [f32; BANDS]) {
        let key = StreamKey {
            member: MemberIdx(member),
            source: SourceId(source),
        };
        (key, bands)
    }

    #[test]
    fn a_seat_frame_lists_each_seat_with_its_member_source_and_bands_first_seat_first() {
        let mut f = SeatFrames::default();
        let loud = [0.9, 0.5, 0.0, 0.0, 0.0, 0.0, 0.1];
        // Only the second seat sounds: the frame still lists both.
        assert_eq!(
            f.next(&[seat(3, 1, [0.0; BANDS]), seat(7, 255, loud)]),
            Some(vec![
                [3, 1, 0, 0, 0, 0, 0, 0, 0],
                [7, 255, 230, 128, 0, 0, 0, 0, 26]
            ])
        );
    }

    #[test]
    fn silent_seats_send_one_frame_at_rest_and_then_nothing() {
        let mut f = SeatFrames::default();
        let (loud, quiet) = ([0.9; BANDS], [0.0; BANDS]);
        assert_eq!(f.next(&[seat(1, 1, quiet)]), None, "the bars start at rest");
        assert!(f.next(&[seat(1, 1, quiet), seat(2, 1, loud)]).is_some());
        assert!(f.next(&[seat(1, 1, loud), seat(2, 1, quiet)]).is_some());
        assert_eq!(
            f.next(&[seat(1, 1, quiet), seat(2, 1, quiet)]),
            Some(vec![
                [1, 1, 0, 0, 0, 0, 0, 0, 0],
                [2, 1, 0, 0, 0, 0, 0, 0, 0]
            ]),
            "one frame at rest"
        );
        assert_eq!(f.next(&[seat(1, 1, quiet), seat(2, 1, quiet)]), None);
        assert_eq!(f.next(&[seat(1, 1, [0.0001; BANDS])]), None, "too quiet");
        assert!(f.next(&[seat(2, 1, loud)]).is_some(), "sound again");
    }

    #[test]
    fn an_emptied_stage_sends_one_empty_frame_and_a_page_that_asks_again_gets_a_frame() {
        let mut f = SeatFrames::default();
        assert!(f.next(&[seat(1, 1, [0.9; BANDS])]).is_some());
        assert_eq!(f.next(&[]), Some(vec![]), "the stage emptied");
        assert_eq!(f.next(&[]), None);
        // As `run` sets it when the page asks again over a silent stage.
        let mut f = SeatFrames { at_rest: false };
        assert_eq!(f.next(&[]), Some(vec![]));
    }

    #[test]
    fn a_changing_beat_count_alone_does_not_wake_a_page_at_rest() {
        let mut f = Frames::default();
        assert_eq!(f.next(reading([0.0; BANDS], 3)), None);
        assert_eq!(f.next(reading([0.0; BANDS], 4)), None);
    }
}
