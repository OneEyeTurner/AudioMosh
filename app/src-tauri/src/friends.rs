//! The lobby's friends rail, as the webview reads it (`FriendsView` in `app/src/lib/friends.ts`).
//!
//! The rail is fed by `mosh_engine::Lobby`, which needs this device's pass and its friends list.
//! Until the app stores a pass (Sign in with Discord), there is no link to open and the view is
//! `Off`, so the lobby shows no rail.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FriendsView {
    /// Not signed in, or no pass: the lobby shows no rail.
    Off,
    /// The friends who answered: the rooms they are in, and those in no room.
    Friends {
        rooms: Vec<FriendRoom>,
        open: Vec<FriendSeen>,
    },
}

/// A friend who answered. The name, handle and picture are Discord's own from this device's
/// friends list, never what the peer sent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FriendSeen {
    /// Stable for lists and never shown: the friend's place in this view, not their Discord id.
    pub key: String,
    pub name: String,
    pub handle: String,
    /// A `data:` URL.
    pub picture: Option<String>,
}

/// A room at least one friend is in.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FriendRoom {
    /// The host's device key in hex: what Join dials.
    pub host: String,
    /// None when the host is not a friend who answered.
    pub host_name: Option<String>,
    pub count: u8,
    pub cap: u8,
    pub friends: Vec<FriendSeen>,
}

#[tauri::command]
pub fn friends_view() -> FriendsView {
    FriendsView::Off
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_the_shape_the_rail_reads() {
        let json = serde_json::to_value(friends_view()).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "off" }));
    }

    #[test]
    fn friends_is_the_shape_the_rail_reads() {
        let ada = FriendSeen {
            key: "f0".into(),
            name: "Ada".into(),
            handle: "ada".into(),
            picture: None,
        };
        let view = FriendsView::Friends {
            rooms: vec![FriendRoom {
                host: "ab".repeat(32),
                host_name: Some("Ada".into()),
                count: 2,
                cap: 8,
                friends: vec![ada.clone()],
            }],
            open: vec![],
        };
        let face =
            serde_json::json!({ "key": "f0", "name": "Ada", "handle": "ada", "picture": null });
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::json!({
                "kind": "friends",
                "rooms": [{ "host": "ab".repeat(32), "hostName": "Ada", "count": 2, "cap": 8, "friends": [face] }],
                "open": [],
            })
        );
    }
}
