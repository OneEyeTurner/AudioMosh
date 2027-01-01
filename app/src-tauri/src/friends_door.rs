//! Friends at the door: hands the host's gate the Discord ids of its friends while the host has
//! signed in, with whether they walk in ("Friends can walk in") or knock and wait for the host,
//! and tells the friend link when they walk in. See `docs/design/discord-friends.md`.

use std::sync::Arc;

use mosh_core::ids::PeerId;
use mosh_core::invite::FriendsDoor as Rule;
use mosh_core::pass::DiscordId;
use mosh_engine::{Room, Session};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;

use crate::discord::DiscordStore;
use crate::friends::Rail;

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

/// What the gate gets: the friends while someone is signed in, who walk in with the setting on
/// and knock with it off.
fn rule(walk_in: bool, friends: Option<&[u64]>) -> Rule {
    match friends.map(<[u64]>::to_vec) {
        Some(ids) if walk_in => Rule::WalkIn(ids),
        Some(ids) => Rule::Knock(ids),
        None => Rule::Shut,
    }
}

/// Keeps the gate's friends list right while this member hosts, in a new room or after a host
/// change, as the setting, the sign-in and the list change. A new host's gate starts with none.
pub async fn follow(app: AppHandle, session: Arc<Session>) {
    let door = app.state::<FriendsDoor>();
    let rail = app.state::<Rail>().inner().clone();
    let room = rail.next_room();
    follow_room(
        session.room(),
        door.walk_in.subscribe(),
        door.friends.subscribe(),
        move |open| rail.set_walk_in_open(room, open),
    )
    .await;
}

/// Says `false` to `walk_in_open` when the follow ends, as leaving the room ends it.
struct Told<F: FnMut(bool)>(F);

impl<F: FnMut(bool)> Drop for Told<F> {
    fn drop(&mut self) {
        (self.0)(false);
    }
}

/// `walk_in_open` hears `true` exactly while this member hosts and its gate lets friends walk in.
pub(crate) async fn follow_room(
    room: &Room,
    mut walk_in: watch::Receiver<bool>,
    mut friends: watch::Receiver<Option<Arc<[u64]>>>,
    walk_in_open: impl FnMut(bool),
) {
    let mut told = Told(walk_in_open);
    let mut gate = room.gate_watch();
    // What the gate of this hosting term holds.
    let mut handed: Option<Rule> = None;
    loop {
        let hosting = gate.borrow_and_update().hosting && room.is_host();
        if hosting {
            let on = *walk_in.borrow_and_update();
            let want = rule(on, friends.borrow_and_update().as_deref());
            if handed.as_ref() != Some(&want) && room.set_friends(want.clone()).await.is_ok() {
                handed = Some(want);
            }
        } else {
            handed = None;
        }
        // After the gate holds it, so a friend is never told it may walk in before it may.
        (told.0)(matches!(handed, Some(Rule::WalkIn(_))));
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

/// A friend walked into the room this member hosts, from a device it had never had in a room
/// it hosts. Asking over the friend link does not count. `name` is the friend's Discord name from this member's own list, never the name the
/// peer chose.
#[derive(Serialize, Clone)]
struct NewDevice {
    name: String,
}

/// The host heard that a friend walked in: notes the device in the friends list, and tells the
/// host when no room of its own has had it before.
pub fn joined(app: &AppHandle, discord: DiscordId, device: PeerId) {
    if let Some(name) = app.state::<DiscordStore>().note_device(discord, device) {
        let _ = app.emit("room://friend-new-device", NewDevice { name });
        Rail::sync(app);
    }
}

/// A guest with a checked pass came in by a link or back into the room: keeps the device if its
/// account is on the friends list, so the two can see each other from the lobby. The host hears
/// nothing of it: the new-device notice is for [`joined`] alone, and this vouches for the device.
pub fn here(app: &AppHandle, discord: DiscordId, device: PeerId) {
    // `Some` for a device new to the host's rooms, which the rail's book may not hold yet.
    if app
        .state::<DiscordStore>()
        .note_device(discord, device)
        .is_some()
    {
        Rail::sync(app);
    }
}

#[cfg(test)]
mod tests {
    use mosh_engine::{Relays, SecretKey, bind};

    use super::*;

    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);

    #[tokio::test]
    async fn walk_in_is_told_open_only_while_the_gate_holds_a_friends_list() {
        let endpoint = bind(SecretKey::generate(), Relays::Disabled).await.unwrap();
        let room = Room::host(endpoint, "host".into()).await.unwrap();
        let walk_in = watch::Sender::new(false);
        let friends = watch::Sender::new(None::<Arc<[u64]>>);
        let told = watch::Sender::new(false);
        let mut heard = told.subscribe();
        let follow = follow_room(&room, walk_in.subscribe(), friends.subscribe(), |open| {
            told.send_replace(open);
        });
        let script = async {
            let mut next = async |want: bool| {
                let heard = heard.wait_for(|open| *open == want);
                tokio::time::timeout(WAIT, heard).await.unwrap().unwrap();
            };
            // The setting alone, or the list alone, opens nothing.
            walk_in.send_replace(true);
            next(false).await;
            friends.send_replace(Some(Arc::from([1u64])));
            next(true).await;
            walk_in.send_replace(false);
            next(false).await;
            walk_in.send_replace(true);
            next(true).await;
            friends.send_replace(None);
            next(false).await;
            friends.send_replace(Some(Arc::from([1u64])));
            next(true).await;
        };
        // Ending the follow, as leaving the room does, says closed.
        tokio::select! {
            () = follow => panic!("the follow runs while the room does"),
            () = script => {}
        }
        assert!(!*told.borrow());
    }

    #[test]
    fn the_gate_gets_friends_while_someone_is_signed_in_and_the_setting_says_how_they_enter() {
        assert_eq!(rule(true, Some(&[1, 2])), Rule::WalkIn(vec![1, 2]));
        assert_eq!(rule(true, Some(&[])), Rule::WalkIn(vec![]));
        assert_eq!(rule(false, Some(&[1, 2])), Rule::Knock(vec![1, 2]));
        assert_eq!(rule(true, None), Rule::Shut);
        assert_eq!(rule(false, None), Rule::Shut);
    }
}
