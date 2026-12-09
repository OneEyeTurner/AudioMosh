//! A member's own alien: it hands each bubble the room shows to the screen, quips when the
//! room or its stage changes or time passes, and answers another alien's bubble now and then. The
//! rules are pure, in `mosh_core::chatter`; this loop gives them the clock, the hour, the draws
//! and the room.

use std::time::Duration;

use chrono::Timelike;
use mosh_audio::levels::{BANDS, Reading};
use mosh_core::chatter::ear::Heard;
use mosh_core::chatter::scene::Scene;
use mosh_core::chatter::{Feeling, Quipper, Reply, Say};
use mosh_core::temper::Temperament;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::{Bubble, Room, Session};

/// How often the alien looks at the room with nothing changed, for what time passing gives to say:
/// a welcome that waited, a long song, a lull.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// How often the alien hears the stage, for the sound cues. A cue then waits for the next look,
/// at most `LOOK_EVERY`.
const HEAR_EVERY: Duration = Duration::from_millis(250);

/// The stage as this member hears it, for the alien's sound cues.
pub trait Ears {
    /// Keeps the stage measured while `on`.
    fn listen(&self, on: bool);
    /// The stage's band levels and beat count now.
    fn reading(&self) -> Reading;
}

impl Ears for Session {
    fn listen(&self, on: bool) {
        self.hear_stage(on);
    }

    fn reading(&self) -> Reading {
        self.stage_levels()
    }
}

/// Hears nothing: an alien with no session.
pub struct Deaf;

impl Ears for Deaf {
    fn listen(&self, _: bool) {}

    fn reading(&self) -> Reading {
        Reading::default()
    }
}

/// Stops the measuring for the alien when its loop ends.
struct Listening<'a, E: Ears>(&'a E);

impl<E: Ears> Drop for Listening<'_, E> {
    fn drop(&mut self) {
        self.0.listen(false);
    }
}

/// What `reading` gives the ear: the mean of the bands, and the beat count.
fn heard(reading: &Reading) -> Heard {
    Heard {
        level: reading.bands.iter().sum::<f32>() / BANDS as f32,
        beats: reading.beats,
    }
}

/// The hour on this member's own clock, 0 to 23.
fn local_hour() -> u8 {
    chrono::Local::now().hour() as u8
}

/// Runs member `room`'s alien until the room closes. `temper` is read at each choice, so a
/// changed setting counts at once. `roll` draws a fresh random value for each choice. `show`
/// gets every bubble the room shows, this alien's own included, in order, with the feeling the
/// room shows it in. `ears` hears the stage for the sound cues, while the temperament lets this
/// alien speak.
pub async fn run(
    room: &Room,
    ears: &impl Ears,
    temper: impl Fn() -> Temperament,
    mut roll: impl FnMut() -> u32,
    mut show: impl FnMut(&Bubble),
) {
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut bubbles = room.bubbles();
    let mut state = room.state();
    let mut playing = room.playing();
    let mut quipper = Quipper::new();
    let mut scene = Scene::new(
        &state.borrow_and_update(),
        room.me(),
        &playing.borrow_and_update(),
        now(),
    );
    let mut looks = tokio::time::interval_at(start + LOOK_EVERY, LOOK_EVERY);
    let mut hears = tokio::time::interval_at(start + HEAR_EVERY, HEAR_EVERY);
    hears.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let _listening = Listening(ears);
    // The answer this alien waits to send, and when it goes.
    let mut waiting: Option<(u64, Reply)> = None;
    loop {
        let due = waiting.map_or(start + Duration::from_secs(86_400 * 365), |(at, _)| {
            start + Duration::from_millis(at)
        });
        let looked = tokio::select! {
            got = bubbles.recv() => {
                let bubble = match got {
                    Ok(bubble) => bubble,
                    // A screen that fell behind skips what it missed.
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let (t, me) = (now(), room.me());
                let said = &bubble.said;
                quipper.heard(me, said, t);
                scene.heard(t);
                show(&bubble);
                match &said.say {
                    // A new bubble ends the one a waiting answer was for, so the answer goes too.
                    Say::Typed(_) | Say::Quip(_) => {
                        waiting = quipper.answer(&temper(), me, said, t, roll());
                    }
                    // Another alien answered it first, and the host keeps one answer a bubble.
                    Say::Reply(r) if waiting.is_some_and(|(_, w)| w.to() == r.to()) => {
                        waiting = None;
                    }
                    Say::Reply(_) | Say::React(_) => {}
                }
                false
            }
            r = state.changed() => {
                if r.is_err() {
                    return;
                }
                true
            }
            r = playing.changed() => {
                if r.is_err() {
                    return;
                }
                true
            }
            () = tokio::time::sleep_until(due), if waiting.is_some() => {
                if let Some((_, reply)) = waiting.take() {
                    room.say(Say::Reply(reply), Feeling::Plain);
                }
                false
            }
            _ = looks.tick() => true,
            _ = hears.tick() => {
                let can = !temper().silent();
                ears.listen(can);
                if can {
                    scene.hear(heard(&ears.reading()), now());
                }
                false
            }
        };
        if looked {
            let cue = scene.look(
                &state.borrow_and_update(),
                room.me(),
                &playing.borrow_and_update(),
                now(),
                local_hour(),
            );
            if let Some(cue) = cue
                && let Some(quip) = quipper.cue(&temper(), cue, now(), roll())
            {
                room.say(Say::Quip(quip), Feeling::Plain);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ear_hears_the_mean_of_the_bands_and_the_beat_count() {
        let reading = Reading {
            bands: [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.7],
            beats: 9,
        };
        let h = heard(&reading);
        assert!((h.level - 0.2).abs() < 1e-6, "{}", h.level);
        assert_eq!(h.beats, 9);
        assert_eq!(heard(&Reading::default()), Heard::default());
    }
}
