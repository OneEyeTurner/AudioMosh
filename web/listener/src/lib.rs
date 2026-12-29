#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod end;
mod event;
mod friends;
#[cfg(target_arch = "wasm32")]
mod page;
mod relay;
mod session;
mod uplink;

#[allow(dead_code)]
#[path = "../../../crates/mosh-engine/src/ticket.rs"]
mod ticket;

#[cfg(target_arch = "wasm32")]
pub use page::{Listener, Lobby};
