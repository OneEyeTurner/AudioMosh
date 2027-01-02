//! AudioMosh I/O. `Room` is one handle for both roles: the host runs the router, a guest talks to it.
#![forbid(unsafe_code)]

mod addr;
pub mod chatter;
mod ctl;
pub mod discord;
pub mod discord_picture;
#[cfg(test)]
mod downgrade;
pub mod fetch;
mod friend;
mod guest;
pub mod handoff;
mod host;
#[cfg(test)]
mod invite_tests;
mod looks;
mod net;
pub mod playing;
mod room;
mod router;
mod search;
mod session;
mod ticket;
pub mod tools;
mod wav;

pub use friend::{FriendBook, FriendLink, Lobby, POLL_EVERY, test_pass};
pub use guest::{runs_another_version, turned_away};
pub use host::GateView;
pub use iroh::{Endpoint, SecretKey};
pub use looks::LooksTable;
pub use mosh_core::wire::{CLOSE_LEFT, CLOSE_MOVED, CLOSE_ROOM_ENDED};
pub use net::{IDENTITY_FILE, Relays, bind, load_or_create_identity};
pub use room::{
    AtWork, AudioIn, Bubble, Contact, Delays, Handover, HostLink, HostPath, Press, Presses,
    Progresses, RejoinError, Room, RoomEvent, Timed, TransferError,
};
pub use router::DropStats;
pub use session::{
    Heard, KeptTrack, Listen, NUDGE_MS, NetworkNow, NotListed, Output, QueuedDownload, Session,
    SessionStats, SourceInput, TrackHold, subscription_set,
};
pub use ticket::{
    DEV_SCHEME, InviteParseError, JOIN_PAGE, MAX_JOIN_CODE_CHARS, MAX_TICKET_CHARS, RoomTicket,
    SCHEME, parse_invite, parse_join_code,
};

use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn process_start() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// The clock round robin's turns run on, on the host and on a guest alike: milliseconds of this
/// process's monotonic time, counted from above the longest a turn can have run
/// ([`mosh_core::turns::MAX_RAN_MS`]). A turn that has run for hours, landed from a host's message
/// or restarted by a new host, then never counts below zero. A turn's time left is its deadline
/// minus this.
pub fn turns_clock_ms() -> u64 {
    u64::from(mosh_core::turns::MAX_RAN_MS) + process_start().elapsed().as_millis() as u64
}

fn instant_at(ms: u64) -> Instant {
    let since_start = ms.saturating_sub(u64::from(mosh_core::turns::MAX_RAN_MS));
    process_start() + Duration::from_millis(since_start)
}
