//! A member's own alien: it hands each bubble the room shows to the screen, quips when the
//! stage changes, and answers another alien's bubble now and then. The rules are pure, in
//! `mosh_core::chatter`; this loop gives them the clock, the draws and the room.

use std::time::Duration;

use mosh_core::chatter::{Chatter, OnAir, Quipper, Reply, Said, Say};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::Room;

/// Runs member `room`'s alien until the room closes. `level` is read at each choice, so a
/// changed setting counts at once. `roll` draws a fresh random value for each choice. `show`
/// gets every bubble the room shows, this alien's own included, in order.
pub async fn run(
    room: &Room,
    mut level: impl FnMut() -> Chatter,
    mut roll: impl FnMut() -> u32,
    mut show: impl FnMut(&Said),
) {
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut bubbles = room.bubbles();
    let mut state = room.state();
    let mut playing = room.playing();
    let mut quipper = Quipper::new();
    let mut on_air = OnAir::of(
        &state.borrow_and_update(),
        room.me(),
        &playing.borrow_and_update(),
    );
    // The answer this alien waits to send, and when it goes.
    let mut waiting: Option<(u64, Reply)> = None;
    loop {
        let due = waiting.map_or(start + Duration::from_secs(86_400 * 365), |(at, _)| {
            start + Duration::from_millis(at)
        });
        let stage_moved = tokio::select! {
            got = bubbles.recv() => {
                let said = match got {
                    Ok(said) => said,
                    // A screen that fell behind skips what it missed.
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let (t, me) = (now(), room.me());
                quipper.heard(me, &said, t);
                show(&said);
                match &said.say {
                    // A new bubble ends the one a waiting answer was for, so the answer goes too.
                    Say::Typed(_) | Say::Quip(_) => {
                        waiting = quipper.answer(level(), me, &said, t, roll());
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
                    room.say(Say::Reply(reply));
                }
                false
            }
        };
        if stage_moved {
            let next = OnAir::of(
                &state.borrow_and_update(),
                room.me(),
                &playing.borrow_and_update(),
            );
            if let Some(cue) = on_air.cue(&next)
                && let Some(quip) = quipper.cue(level(), cue, now(), roll())
            {
                room.say(Say::Quip(quip));
            }
            on_air = on_air.then(next);
        }
    }
}
