//! Peer, member, source and stream identifiers.

use std::fmt;
use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

/// iroh endpoint public key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PeerId(pub [u8; 32]);

impl fmt::Debug for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PeerId(")?;
        for b in &self.0[..4] {
            write!(f, "{b:02x}")?;
        }
        write!(f, "..)")
    }
}

/// A room's identity: random, drawn by its first host and kept through every host change. A
/// member that comes back checks it, so another room that a member of its room hosts now is never
/// taken for its own.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RoomId(pub [u8; 16]);

impl fmt::Debug for RoomId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoomId(")?;
        for b in &self.0[..4] {
            write!(f, "{b:02x}")?;
        }
        write!(f, "..)")
    }
}

/// Host-assigned compact alias for a [`PeerId`] within one room. It stays the same when the host
/// changes.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct MemberIdx(pub u8);

/// Where to reach a member if it becomes the host: its home relay when it has one, else its direct
/// addresses. Only a hint: the endpoint is authenticated by its [`PeerId`], so a wrong address
/// fails the handshake instead of reaching someone else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerAddr {
    pub relay: Option<String>,
    pub direct: Vec<SocketAddr>,
}

/// A member's source slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceId(pub u8);

impl SourceId {
    /// The slot a member publishes queue playback on.
    pub const QUEUE: SourceId = SourceId(255);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StreamKey {
    pub member: MemberIdx,
    pub source: SourceId,
}

impl StreamKey {
    /// A member never hears its own live sources. It does hear its queue source, so whoever
    /// queued a track hears it with the room's delay.
    pub fn audible_to(self, member: MemberIdx) -> bool {
        self.member != member || self.source == SourceId::QUEUE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_debug_is_short_hex_prefix() {
        let mut b = [0u8; 32];
        b[..4].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(format!("{:?}", PeerId(b)), "PeerId(deadbeef..)");
    }
}
