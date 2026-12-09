//! AudioMosh I/O. `Room` is one handle for both roles: the host runs the router, a guest talks to it.
#![forbid(unsafe_code)]

mod addr;
pub mod chatter;
mod ctl;
#[cfg(test)]
mod downgrade;
pub mod fetch;
mod guest;
pub mod handoff;
mod host;
#[cfg(test)]
mod invite_tests;
mod net;
pub mod playing;
mod room;
mod router;
mod search;
mod session;
mod ticket;
pub mod tools;
mod wav;

pub use host::{CLOSE_LEFT, CLOSE_MOVED, CLOSE_ROOM_ENDED, GateView};
pub use iroh::{Endpoint, SecretKey};
pub use net::{IDENTITY_FILE, Relays, bind, load_or_create_identity};
pub use room::{AudioIn, Contact, Press, Presses, Progresses, RejoinError, Room, RoomEvent, Timed};
pub use router::DropStats;
pub use session::{
    KeptTrack, Listen, NotListed, Output, QueuedDownload, Session, SessionStats, SourceInput,
    TrackHold, subscription_set,
};
pub use ticket::{
    DEV_SCHEME, InviteParseError, JOIN_PAGE, MAX_JOIN_CODE_CHARS, MAX_TICKET_CHARS, RoomTicket,
    SCHEME, parse_invite, parse_join_code,
};

use std::sync::OnceLock;
use std::time::Instant;

fn now_ms_since(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

/// The clock a guest lands the host's round robin turns on: milliseconds of this process's
/// monotonic time, counted from above the longest a turn can have run, so that landing a turn that
/// has run for hours never counts below zero. A turn's time left, on a guest, is its deadline
/// minus this.
pub fn turns_clock_ms() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = *ORIGIN.get_or_init(Instant::now);
    u64::from(mosh_core::turns::MAX_RAN_MS) + now_ms_since(origin)
}
