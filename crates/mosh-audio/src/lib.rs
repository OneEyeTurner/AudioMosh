//! AudioMosh audio I/O. Everything on the wire is 48 kHz stereo, 20 ms Opus frames.

pub mod capture;
pub mod codec;
pub mod control;
pub mod effects;
pub mod file;
pub mod levels;
mod limits;
pub mod log;
pub mod loudness;
#[cfg(target_os = "macos")]
pub mod main_loop;
pub mod playback;
pub mod playing;
pub mod receive;
mod resample;
pub mod send;
pub mod silencing;
#[cfg(target_os = "windows")]
mod winrt;
