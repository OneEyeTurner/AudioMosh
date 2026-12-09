//! A member's own alien: it hands each bubble the room shows to the screen, quips when the
//! room or its stage changes or time passes, and answers another alien's bubble now and then. The
//! rules are pure, in `mosh_core::chatter`; this loop gives them the clock, the hour, the draws
//! and the room.

use std::time::Duration;

use chrono::Timelike;
use mosh_core::chatter::scene::Scene;
use mosh_core::chatter::{Feeling, Quipper, Reply, Say};
use mosh_core::temper::Temperament;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::{Bubble, Room};

/// How often the alien looks at the room with nothing changed, for what time passing gives to say:
/// a welcome that waited, a long song, a lull.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// The hour on this member's own clock, 0 to 23.
fn local_hour() -> u8 {
    chrono::Local::now().hour() as u8
}

/// Runs member `room`'s alien until the room closes. `temper` is read at each choice, so a
/// changed setting counts at once. `roll` draws a fresh random value for each choice. `show`
/// gets every bubble the room shows, this alien's own included, in order, with the feeling the
/// room shows it in.
pub async fn run(
    room: &Room,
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
