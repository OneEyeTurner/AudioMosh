//! AudioMosh I/O. `Room` is one handle for both roles: the host runs the router, a guest talks to it.
#![forbid(unsafe_code)]

mod addr;
mod ctl;
pub mod fetch;
mod guest;
pub mod handoff;
mod host;
mod net;
mod room;
mod router;
mod session;
mod ticket;
mod wav;

pub use host::CLOSE_MOVED;
pub use iroh::Endpoint;
pub use net::{Relays, bind, load_or_create_identity};
pub use room::{AudioIn, Room, RoomEvent};
pub use router::DropStats;
pub use session::{
    Listen, NotListed, Output, Session, SessionStats, SourceInput, subscription_set,
};
pub use ticket::RoomTicket;

use std::time::Instant;

fn now_ms_since(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}
