//! Friends can walk in: hands the host's gate the Discord ids of its friends while the setting
//! is on and the host has signed in, and nothing otherwise. See `docs/design/discord-friends.md`.

use std::sync::Arc;

use mosh_core::ids::PeerId;
use mosh_core::pass::DiscordId;
use mosh_engine::{Room, Session};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;

use crate::discord::DiscordStore;

/// What decides who walks in, kept for the whole run of the app: the setting, and the friends
/// list of the signed-in account.
#[derive(Default)]
pub struct FriendsDoor {
    /// "Friends can walk in" in Settings.
    walk_in: watch::Sender<bool>,
    /// The Discord ids on the friends list. `None` while nobody is signed in.
    friends: watch::Sender<Option<Arc<[u64]>>>,
    /// Held from reading the account's list to handing it over, so an older reading never
    /// lands after a newer one.
    syncing: std::sync::Mutex<()>,
}

impl FriendsDoor {
    pub fn set_walk_in(&self, on: bool) {
        self.walk_in
            .send_if_modified(|v| std::mem::replace(v, on) != on);
    }

    /// The friends list changed, or the account signed in (`Some`) or out (`None`).
    fn set_friends(&self, friends: Option<Vec<u64>>) {
        let friends: Option<Arc<[u64]>> = friends.map(Into::into);
        self.friends.send_if_modified(|v| {
            let changed = *v != friends;
            *v = friends;
            changed
        });
    }
}

/// What the gate gets: the friends while the setting is on and someone is signed in.
fn walk_in_list(walk_in: bool, friends: Option<&[u64]>) -> Option<Vec<u64>> {
    friends.filter(|_| walk_in).map(<[u64]>::to_vec)
}

/// Keeps the gate's friends list right while this member hosts, in a new room or after a host
/// change, as the setting, the sign-in and the list change. A new host's gate starts with none.
pub async fn follow(app: AppHandle, session: Arc<Session>) {
    let door = app.state::<FriendsDoor>();
    follow_room(
        session.room(),
        door.walk_in.subscribe(),
        door.friends.subscribe(),
    )
    .await;
}

async fn follow_room(
    room: &Room,
    mut walk_in: watch::Receiver<bool>,
    mut friends: watch::Receiver<Option<Arc<[u64]>>>,
) {
    let mut gate = room.gate_watch();
    // What the gate of this hosting term holds.
    let mut handed: Option<Option<Vec<u64>>> = None;
    loop {
        let hosting = gate.borrow_and_update().hosting && room.is_host();
        if hosting {
            let on = *walk_in.borrow_and_update();
            let want = walk_in_list(on, friends.borrow_and_update().as_deref());
            if handed.as_ref() != Some(&want) && room.set_friends(want.clone()).await.is_ok() {
                handed = Some(want);
            }
        } else {
            handed = None;
        }
        let changed = tokio::select! {
            r = gate.changed() => r,
            r = walk_in.changed() => r,
            r = friends.changed() => r,
        };
        if changed.is_err() {
            return;
        }
    }
}

/// Reads the signed-in account's friends list into the door. Call it at start and whenever the
/// account or its list may have changed. A list Discord withholds reads as signed out, and an
/// empty one lets nobody walk in.
pub fn sync(app: &AppHandle) {
    let (Some(door), Some(store)) = (
        app.try_state::<FriendsDoor>(),
        app.try_state::<DiscordStore>(),
    ) else {
        return;
    };
    let _one = door.syncing.lock().unwrap_or_else(|e| e.into_inner());
    let friends = store.friends();
    door.set_friends(friends.map(|list| list.iter().map(|friend| friend.id.get()).collect()));
}

/// A friend walked into the room this member hosts, from a device its friends list had never
/// seen. `name` is the friend's Discord name from this member's own list, never the name the
/// peer chose.
#[derive(Serialize, Clone)]
struct NewDevice {
    name: String,
}

/// The host heard that a friend walked in: notes the device in the friends list, and tells the
/// host when it is new.
pub fn joined(app: &AppHandle, discord: DiscordId, device: PeerId) {
    if let Some(name) = app.state::<DiscordStore>().note_device(discord, device) {
        let _ = app.emit("room://friend-new-device", NewDevice { name });
    }
}

/// A guest with a checked pass came in by a link or back into the room: keeps the device if its
/// account is on the friends list, so the two can see each other from the lobby. The host hears
/// nothing of it: the new-device notice is for [`joined`] alone.
pub fn here(app: &AppHandle, discord: DiscordId, device: PeerId) {
    app.state::<DiscordStore>().note_device(discord, device);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_gets_friends_only_with_the_setting_on_and_someone_signed_in() {
        assert_eq!(walk_in_list(true, Some(&[1, 2])), Some(vec![1, 2]));
        assert_eq!(walk_in_list(true, Some(&[])), Some(vec![]));
        assert_eq!(walk_in_list(false, Some(&[1, 2])), None);
        assert_eq!(walk_in_list(true, None), None);
        assert_eq!(walk_in_list(false, None), None);
    }
}
