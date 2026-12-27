//! The lobby's friends rail, as the webview reads it (`FriendsView` in `app/src/lib/friends.ts`).
//!
//! The rail is fed by `mosh_engine::Lobby`, which needs this device's pass and its friends list.
//! Until the app stores a pass (Sign in with Discord), there is no link to open and the view is
//! `Off`, so the lobby shows no rail.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FriendsView {
    /// Not signed in: the lobby shows no rail.
    Off,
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
}
