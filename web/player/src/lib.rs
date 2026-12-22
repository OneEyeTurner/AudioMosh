//! The web listener's player. `web/www/player-worklet.js` calls the C functions below from an
//! `AudioWorkletGlobalScope`. The `AudioContext` must run at 48 kHz.

mod mix;
mod player;
mod stream;

pub use mix::{GAIN_RAMP_MS, MIX_CEILING};
pub use player::{Player, QUANTUM, STATS_LEN, Seat};
pub use stream::FRAME_LEN;

use mosh_core::wire::MAX_STAGE;

/// The player and the buffers JavaScript writes into and reads from.
pub struct Handle {
    player: Player,
    frame: [f32; FRAME_LEN],
    stage: [u32; 2 * MAX_STAGE],
    stats: [f64; STATS_LEN],
}

#[unsafe(no_mangle)]
pub extern "C" fn player_new() -> *mut Handle {
    Box::into_raw(Box::new(Handle {
        player: Player::new(),
        frame: [0.0; FRAME_LEN],
        stage: [0; 2 * MAX_STAGE],
        stats: [0.0; STATS_LEN],
    }))
}

/// # Safety
/// For this and every function below, `p` comes from [`player_new`] and no other reference to it
/// is live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_frame_ptr(p: *mut Handle) -> *mut f32 {
    unsafe { (*p).frame.as_mut_ptr() }
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_push(p: *mut Handle, key: u32, seq: u32) {
    let h = unsafe { &mut *p };
    h.player.push(key, seq, &h.frame);
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_stage_ptr(p: *mut Handle) -> *mut u32 {
    unsafe { (*p).stage.as_mut_ptr() }
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_set_stage(p: *mut Handle, n: u32) {
    let h = unsafe { &mut *p };
    let mut seats = [Seat::default(); MAX_STAGE];
    for (seat, pair) in seats.iter_mut().zip(h.stage.as_chunks::<2>().0) {
        *seat = Seat {
            key: pair[0],
            level: u8::try_from(pair[1]).unwrap_or(u8::MAX),
        };
    }
    h.player.set_stage(&seats[..(n as usize).min(MAX_STAGE)]);
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_set_volume(p: *mut Handle, v: f32) {
    unsafe { (*p).player.set_volume(v) }
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_reset(p: *mut Handle) {
    unsafe { (*p).player.reset() }
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_render(p: *mut Handle) -> *const f32 {
    unsafe { (*p).player.render().as_ptr() }
}

/// # Safety
/// See [`player_frame_ptr`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_stats(p: *mut Handle) -> *const f64 {
    let h = unsafe { &mut *p };
    h.stats = h.player.stats();
    h.stats.as_ptr()
}
