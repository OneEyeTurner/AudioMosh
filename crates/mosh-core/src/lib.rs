//! Pure AudioMosh logic. No sockets, threads, clocks or devices: time enters as `now_ms`.
#![forbid(unsafe_code)]

pub mod avatar;
pub mod busy;
pub mod chatter;
pub mod controls;
pub mod directory;
pub mod discord;
pub mod friend;
pub mod friend_invite;
pub mod friends;
pub mod handoff;
pub mod ids;
pub mod invite;
pub mod latency;
pub mod look;
pub mod looks;
pub mod loss;
pub mod love;
pub mod mark;
pub mod migrate;
pub mod monitor;
pub mod pass;
pub mod playing;
pub mod playout;
pub mod progress;
pub mod remote;
pub mod room;
pub mod saucer;
pub mod shot;
pub mod songwatch;
pub mod temper;
pub mod turns;
pub mod wire;
