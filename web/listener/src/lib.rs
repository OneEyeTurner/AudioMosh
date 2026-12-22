//! The web page's guest: a member that only listens. It joins with a ticket through iroh's
//! browser build, which reaches a host only through a relay, hands each audio datagram to the
//! page, and follows the room when the host changes, as the app's guest does. It never hosts.
//!
//! Everything but the JavaScript API (`page`) also builds natively, where its tests run.

// Natively nothing calls what `page` calls.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod end;
mod event;
#[cfg(target_arch = "wasm32")]
mod page;
mod relay;
mod session;

#[allow(dead_code)]
#[path = "../../../crates/mosh-engine/src/ticket.rs"]
mod ticket;

#[cfg(target_arch = "wasm32")]
pub use page::Listener;
