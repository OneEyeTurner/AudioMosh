//! What the rail shows (`FriendsView` in `app/src/lib/friends.ts`): the friends who answered, the
//! rooms they are in and whether this app may walk into them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use mosh_core::friend::{HostTag, Seen, SeenRoom};
use mosh_core::friends::{Friend, FriendId, Friends};
use mosh_core::ids::PeerId;
use mosh_core::pass::DiscordId;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FriendsView {
    /// Not signed in, or no pass: the lobby shows no rail.
    #[default]
    Off,
    /// The friends who answered: the rooms they are in, and those in no room.
    Friends {
        rooms: Vec<FriendRoom>,
        open: Vec<FriendSeen>,
    },
}

/// A friend who answered. The name and picture are Discord's own from this device's friends list,
/// never what the peer sent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FriendSeen {
    /// Opaque, and the same for one friend until the app restarts: never their Discord id or a
    /// device key.
    pub key: String,
    pub name: String,
    /// Empty: the friends list keeps no username.
    pub handle: String,
    /// A `data:` URL.
    pub picture: Option<String>,
}

/// A room at least one friend is in.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FriendRoom {
    /// The host's tag for this device, in hex: the room's key in lists, and what Join names.
    pub key: String,
    /// None when the host is not a friend who answered.
    pub host_name: Option<String>,
    pub count: u8,
    pub cap: u8,
    /// The host is a friend who answered, and says this device may walk in.
    pub can_join: bool,
    /// This device can ask, and the host lets it in or not. Either the host is a friend who
    /// answered and does not say this device may walk in, or the host is nobody this device
    /// knows and a friend in the room gives out the host's code for its members' friends. A
    /// host on a build before friends could ask, or one that will not have this friend, closes
    /// without a word.
    pub can_ask: bool,
    pub friends: Vec<FriendSeen>,
}

/// A room at least one friend is in, as this device knows it.
struct Room {
    tag: HostTag,
    /// The host's device and account, when the host is a friend who answered. Join dials the
    /// device.
    host: Option<(PeerId, DiscordId)>,
    count: u8,
    cap: u8,
    can_join: bool,
    /// A friend in the room who holds, right now, the code its host shares for members'
    /// friends, looked for only when the host is no friend who answered.
    through: Option<Seen>,
    friends: Vec<DiscordId>,
}

/// How this device reaches the host of a room the rail shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// The host is a friend who answered: dial its device.
    Host(PeerId),
    /// The host is nobody this device knows: fetch its code from this friend, a guest there.
    Through(Seen),
}

/// Where each friend is: once each, in one room or in none. A friend with several devices is in a
/// room when any of them is, and then in one this device can walk into, if there is one. Anyone
/// off the list is left out, though the link refuses them already.
fn place(seen: &[Seen], friends: &Friends) -> (Vec<Room>, Vec<DiscordId>) {
    let seen: Vec<&Seen> = seen
        .iter()
        .filter(|s| friends.get(s.discord).is_some())
        .collect();
    let mut rooms = BTreeMap::new();
    for tag in seen.iter().filter_map(|s| s.room.map(|r| r.tag)) {
        rooms.entry(tag.0).or_insert_with(|| room_of(tag, &seen));
    }
    let mut open = Vec::new();
    let mut placed = HashSet::new();
    for discord in seen.iter().map(|s| s.discord) {
        if !placed.insert(discord) {
            continue;
        }
        let theirs = seen.iter().filter(|s| s.discord == discord);
        let best = theirs
            .filter_map(|s| s.room)
            .min_by_key(|r| (!rooms[&r.tag.0].can_join, r.tag.0));
        match best.and_then(|r| rooms.get_mut(&r.tag.0)) {
            Some(room) => room.friends.push(discord),
            None => open.push(discord),
        }
    }
    let rooms = rooms.into_values().filter(|r| !r.friends.is_empty());
    (rooms.collect(), open)
}

fn room_of(tag: HostTag, seen: &[&Seen]) -> Room {
    let reports = || {
        seen.iter()
            .filter_map(move |s| s.room.filter(|r| r.tag == tag).map(|r| (*s, r)))
    };
    // `settle` names the host only when a friend answered that it hosts this room.
    let device = reports().find_map(|(_, r)| r.host);
    let host = reports().find(|(s, _)| Some(s.device) == device);
    // The host's own numbers, else the most any friend counted.
    let fullest = || reports().map(|(_, r)| r).max_by_key(|r| r.headcount);
    let numbers: Option<SeenRoom> = host.map(|(_, r)| r).or_else(fullest);
    Room {
        tag,
        host: host.map(|(s, _)| (s.device, s.discord)),
        count: numbers.map_or(0, |r| r.headcount),
        cap: numbers.map_or(0, |r| r.capacity),
        can_join: host.is_some_and(|(_, r)| r.walk_in),
        through: match host {
            Some(_) => None,
            None => reports().find(|(_, r)| r.gives_code).map(|(s, _)| *s),
        },
        friends: Vec::new(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A face's key: a hash of the Discord id with a salt of this run, so the page holds nothing it
/// could turn back into the id.
fn key_of(discord: u64) -> String {
    static SALT: LazyLock<[u8; 32]> = LazyLock::new(rand::random);
    let hash = Sha256::new()
        .chain_update(*SALT)
        .chain_update(discord.to_be_bytes())
        .finalize();
    hex(&hash[..8])
}

/// The key of the account a checked pass names.
pub(super) fn face_key(discord: DiscordId) -> String {
    key_of(discord.get())
}

/// The key of a friend as the list has them, answered or not: the same one [`face_key`] gives.
pub(super) fn listed_key(friend: FriendId) -> String {
    key_of(friend.get())
}

/// The key a room goes by on the rail: the tag its host has for this device.
pub(super) fn room_key(tag: HostTag) -> String {
    hex(&tag.0)
}

/// The name the list gives, or a stand-in when Discord's was unreadable.
pub(crate) fn name_of(friend: Option<&Friend>) -> String {
    let name = friend.map_or("", |f| f.name.as_str());
    match name {
        "" => "A friend".into(),
        name => name.into(),
    }
}

/// The rail for who answered. `pictures` holds the ones loaded so far.
pub fn view(
    seen: &[Seen],
    friends: &Friends,
    pictures: &HashMap<DiscordId, String>,
) -> FriendsView {
    let (rooms, open) = place(seen, friends);
    let faces = |ids: &[DiscordId]| {
        let mut faces: Vec<FriendSeen> = ids
            .iter()
            .map(|&id| FriendSeen {
                key: face_key(id),
                name: name_of(friends.get(id)),
                handle: String::new(),
                picture: pictures.get(&id).cloned(),
            })
            .collect();
        faces.sort_by_cached_key(|f| (f.name.to_lowercase(), f.key.clone()));
        faces
    };
    let mut rooms: Vec<FriendRoom> = rooms
        .iter()
        .map(|r| FriendRoom {
            key: room_key(r.tag),
            host_name: r.host.map(|(_, id)| name_of(friends.get(id))),
            count: r.count,
            cap: r.cap,
            can_join: r.can_join,
            can_ask: !r.can_join && (r.host.is_some() || r.through.is_some()),
            friends: faces(&r.friends),
        })
        .collect();
    // Named hosts first.
    rooms.sort_by_cached_key(|r| {
        let name = r.host_name.as_ref().map(|n| n.to_lowercase());
        (name.is_none(), name, r.key.clone())
    });
    FriendsView::Friends {
        rooms,
        open: faces(&open),
    }
}

/// The way to the host of the room the rail shows as `key`, if the room is still there: its
/// host when that is a friend who answers, who lets this device walk in or has it ask, and
/// else a friend in the room who gives the host's code. The page names a room and never a
/// device.
pub fn door(seen: &[Seen], friends: &Friends, key: &str) -> Option<Door> {
    let (rooms, _) = place(seen, friends);
    let room = rooms.iter().find(|r| room_key(r.tag) == key)?;
    let host = room.host.map(|(device, _)| Door::Host(device));
    host.or(room.through.map(Door::Through))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::pass::{KeyId, ServiceKey};
    use mosh_engine::{SecretKey, test_pass};

    const ADA: u64 = 11;
    const BIX: u64 = 12;
    const EVE: u64 = 66;

    /// This device, the asker in every tag.
    const ME: PeerId = PeerId([200; 32]);

    fn device(n: u8) -> PeerId {
        PeerId(*SecretKey::from_bytes(&[n; 32]).public().as_bytes())
    }

    /// The account a checked pass names, which only a checked pass can.
    fn account(discord: u64) -> DiscordId {
        let service = SecretKey::from_bytes(&[7; 32]);
        let keys = [ServiceKey {
            id: KeyId(1),
            public: *service.public().as_bytes(),
        }];
        let pass = test_pass(&service, KeyId(1), discord, ME).unwrap();
        let now = crate::discord::unix_ms();
        pass.verify(&keys, &ME, now).unwrap().discord()
    }

    fn list(friends: &[(u64, &str)]) -> Friends {
        let friends: Vec<_> = friends
            .iter()
            .map(|(id, name)| serde_json::json!({ "id": id.to_string(), "name": name }))
            .collect();
        Friends::parse(&serde_json::json!({ "friends": friends }).to_string()).unwrap()
    }

    fn idle(discord: u64, device: PeerId) -> Seen {
        Seen {
            discord: account(discord),
            device,
            room: None,
            member_invites: false,
        }
    }

    /// `who` in the room `host` hosts. `known` is what `settle` found of the host.
    fn inside(who: u64, from: PeerId, host: PeerId, known: bool, walk_in: bool) -> Seen {
        Seen {
            member_invites: false,
            room: Some(SeenRoom {
                tag: HostTag::of(host, ME),
                host: known.then_some(host),
                headcount: 2,
                capacity: 16,
                walk_in,
                gives_code: false,
            }),
            ..idle(who, from)
        }
    }

    fn shown(seen: &[Seen], friends: &Friends) -> (Vec<FriendRoom>, Vec<FriendSeen>) {
        match view(seen, friends, &HashMap::new()) {
            FriendsView::Friends { rooms, open } => (rooms, open),
            FriendsView::Off => panic!("the rail is on"),
        }
    }

    fn names(faces: &[FriendSeen]) -> Vec<&str> {
        faces.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn someone_off_the_list_is_not_shown_and_gives_no_room_a_host() {
        let friends = list(&[(ADA, "Ada")]);
        // Eve answers that it hosts the room Ada is in.
        let seen = [
            inside(ADA, device(1), device(2), true, true),
            inside(EVE, device(2), device(2), true, true),
            idle(EVE, device(3)),
        ];
        let (rooms, open) = shown(&seen, &friends);
        assert_eq!(open, []);
        assert_eq!(rooms.len(), 1);
        assert_eq!(names(&rooms[0].friends), ["Ada"]);
        assert_eq!(
            (
                rooms[0].host_name.as_deref(),
                rooms[0].can_join,
                rooms[0].can_ask
            ),
            (None, false, false)
        );
        assert_eq!(door(&seen, &friends, &rooms[0].key), None);
    }

    #[test]
    fn friends_in_one_room_share_it_and_its_host_opens_the_door() {
        let friends = list(&[(ADA, "Ada"), (BIX, "bix"), (EVE, "Cy")]);
        let seen = [
            inside(BIX, device(2), device(1), true, true),
            inside(ADA, device(1), device(1), true, true),
            idle(EVE, device(3)),
        ];
        let (rooms, open) = shown(&seen, &friends);
        assert_eq!(names(&open), ["Cy"]);
        let [room] = &rooms[..] else {
            panic!("one room: {rooms:?}");
        };
        assert_eq!(names(&room.friends), ["Ada", "bix"]);
        assert_eq!(
            (room.host_name.as_deref(), room.count, room.cap),
            (Some("Ada"), 2, 16)
        );
        assert!(room.can_join);
        assert_eq!(
            door(&seen, &friends, &room.key),
            Some(Door::Host(device(1)))
        );
        assert_eq!(door(&seen, &friends, "00"), None);
    }

    #[test]
    fn a_room_opens_only_on_the_hosts_own_word_and_a_friend_asks_a_host_who_says_no() {
        let friends = list(&[(ADA, "Ada"), (BIX, "Bix")]);
        // The host says no, though a guest's answer was read as a yes.
        let shut = [
            inside(ADA, device(1), device(1), true, false),
            inside(BIX, device(2), device(1), true, true),
        ];
        let (rooms, _) = shown(&shut, &friends);
        let room = &rooms[0];
        assert_eq!(
            (room.host_name.as_deref(), room.can_join, room.can_ask),
            (Some("Ada"), false, true)
        );
        // The door is the host's own device, where this friend asks.
        assert_eq!(
            door(&shut, &friends, &room.key),
            Some(Door::Host(device(1)))
        );
        // A host that is no friend who answered: nobody to ask, and no device to dial.
        let unknown = [inside(BIX, device(2), device(9), false, false)];
        let (rooms, _) = shown(&unknown, &friends);
        let room = &rooms[0];
        assert_eq!(
            (room.host_name.as_deref(), room.can_join, room.can_ask),
            (None, false, false)
        );
        assert_eq!(door(&unknown, &friends, &room.key), None);
        // An app that reads a member's invite holds no code by that alone.
        let reads = [Seen {
            member_invites: true,
            ..unknown[0]
        }];
        assert_eq!(door(&reads, &friends, &room.key), None);
        assert!(!shown(&reads, &friends).0[0].can_ask);
        // The same room once that friend says it holds its host's code: ask through the friend.
        let holds = unknown[0].room.map(|r| SeenRoom {
            gives_code: true,
            ..r
        });
        let gives = [Seen {
            room: holds,
            ..reads[0]
        }];
        let (rooms, _) = shown(&gives, &friends);
        let room = &rooms[0];
        assert_eq!(
            (room.host_name.as_deref(), room.can_join, room.can_ask),
            (None, false, true)
        );
        assert_eq!(
            door(&gives, &friends, &room.key),
            Some(Door::Through(gives[0]))
        );
    }

    #[test]
    fn a_friend_with_several_devices_has_one_face_in_the_room_that_opens() {
        let friends = list(&[(ADA, "Ada"), (BIX, "Bix")]);
        let seen = [
            idle(BIX, device(4)),
            inside(BIX, device(5), device(9), false, false),
            inside(BIX, device(6), device(1), true, true),
            inside(ADA, device(1), device(1), true, true),
        ];
        let (rooms, open) = shown(&seen, &friends);
        assert_eq!(open, []);
        let [room] = &rooms[..] else {
            panic!("the other room holds nobody else: {rooms:?}");
        };
        assert_eq!(names(&room.friends), ["Ada", "Bix"]);
    }

    #[test]
    fn rooms_and_faces_keep_their_order_and_a_key_says_nothing() {
        let friends = list(&[(ADA, "Zed"), (BIX, "amy"), (EVE, "")]);
        let seen = [
            inside(ADA, device(1), device(1), true, true),
            inside(BIX, device(2), device(2), true, true),
            idle(EVE, device(3)),
        ];
        let (rooms, open) = shown(&seen, &friends);
        let hosts: Vec<_> = rooms.iter().map(|r| r.host_name.as_deref()).collect();
        assert_eq!(hosts, [Some("amy"), Some("Zed")]);
        assert_eq!(names(&open), ["A friend"]);
        let mut back = seen;
        back.reverse();
        assert_eq!(shown(&back, &friends), (rooms, open.clone()));
        let key = &open[0].key;
        assert_eq!(key.len(), 16);
        assert!(!key.contains(&format!("{EVE:016x}")) && !key.contains(&hex(&device(3).0[..8])));
    }

    #[test]
    fn a_picture_shows_once_it_has_loaded() {
        let friends = list(&[(ADA, "Ada")]);
        let seen = [idle(ADA, device(1))];
        let pictures = HashMap::from([(account(ADA), "data:image/png;base64,AA==".to_owned())]);
        let FriendsView::Friends { open, .. } = view(&seen, &friends, &pictures) else {
            panic!("the rail is on");
        };
        assert_eq!(
            open[0].picture.as_deref(),
            Some("data:image/png;base64,AA==")
        );
    }

    #[test]
    fn off_is_the_shape_the_rail_reads() {
        let json = serde_json::to_value(FriendsView::Off).unwrap();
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
                key: "ab".repeat(32),
                host_name: Some("Ada".into()),
                count: 2,
                cap: 8,
                can_join: true,
                can_ask: false,
                friends: vec![ada],
            }],
            open: vec![],
        };
        let face =
            serde_json::json!({ "key": "f0", "name": "Ada", "handle": "ada", "picture": null });
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::json!({
                "kind": "friends",
                "rooms": [{ "key": "ab".repeat(32), "hostName": "Ada", "count": 2, "cap": 8,
                    "canJoin": true, "canAsk": false, "friends": [face] }],
                "open": [],
            })
        );
    }
}
