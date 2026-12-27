//! Friends can walk in: hands the host's gate the Discord ids of its friends while the setting
//! is on and the host has signed in, and nothing otherwise. See `docs/design/discord-friends.md`.

use std::sync::{Arc, Mutex};

use mosh_core::ids::PeerId;
use mosh_core::pass::DiscordId;
use mosh_engine::{Room, Session};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;

/// What decides who walks in, kept for the whole run of the app: the setting, and the friends
/// list of the signed-in account.
#[derive(Default)]
pub struct FriendsDoor {
    /// "Friends can walk in" in Settings.
    walk_in: watch::Sender<bool>,
    /// The Discord ids on the friends list. `None` while nobody is signed in.
    friends: watch::Sender<Option<Arc<[u64]>>>,
    /// The friends list's own record of who walked in.
    note: Mutex<Option<Note>>,
}

/// Records that the friend with this checked Discord id walked in from this device, in the
/// friends list the app keeps. `Some` for an id on the list: the friend's Discord name as the
/// list has it, and whether the list had never seen the device.
pub type Note = Box<dyn Fn(DiscordId, PeerId) -> Option<(String, bool)> + Send + Sync>;

impl FriendsDoor {
    pub fn set_walk_in(&self, on: bool) {
        self.walk_in
            .send_if_modified(|v| std::mem::replace(v, on) != on);
    }

    /// The friends list changed, or the account signed in (`Some`, with the list's ids and its
    /// record of who walked in) or out (`None`).
    #[expect(
        dead_code,
        reason = "called by the Discord sign-in storage, which lands with #282"
    )]
    pub fn set_friends(&self, list: Option<(Vec<u64>, Note)>) {
        let (friends, note) = list.unzip();
        *self.note.lock().unwrap_or_else(|e| e.into_inner()) = note;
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

/// A friend walked into the room this member hosts, from a device its friends list had never
/// seen. `name` is the friend's Discord name from this member's own list, never the name the
/// peer chose.
#[derive(Serialize, Clone)]
struct NewDevice {
    name: String,
}

/// The host heard that a friend walked in: notes the device, and tells the host when it is new.
pub fn joined(app: &AppHandle, discord: DiscordId, device: PeerId) {
    let door = app.state::<FriendsDoor>();
    let noted = door
        .note
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|note| note(discord, device));
    if let Some((name, true)) = noted {
        let _ = app.emit("room://friend-new-device", NewDevice { name });
    }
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
