//! Sign in with Discord, as the app keeps it: who is signed in, the two files beside the
//! identity key, and the upkeep of the token, the pass and the picture. `mosh_engine::discord`
//! talks to the servers and `mosh_core::discord` reads what they say and says when to ask again.
//!
//! The account's lock is never held across a call to a server. A call reads the account with its
//! epoch, and its answer counts only if nothing signed in or out since. So a sign-out never
//! waits for the network, and a late answer never brings an account back. New tokens are the
//! one exception: a refresh token works once, so they go to whoever still holds the one spent.

pub mod commands;
mod files;
mod pictures;
mod store;
#[cfg(test)]
mod tests;
mod view;

pub use files::Files;
pub use pictures::Pictures;
pub use store::{DiscordStore, unix_ms};
pub use view::DiscordAccount;
