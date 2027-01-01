//! Friends: the Discord friends this app knows, as `friends.json` keeps them.
//!
//! A friend is a Discord account on the signed-in user's Discord friends list. The app reads the
//! list from Discord (`GET /users/@me/relationships`, entries of type 1) and caches it in
//! [`FILE`], so whatever asks "is this person a friend" has an answer while Discord is out of
//! reach. Each entry may also hold the device keys seen for that person, of three kinds
//! ([`Friend::devices`], [`Friend::heard`] and [`Friend::listed`]). No key is of two kinds.
//!
//! The file is one JSON object. Ids are decimal strings, because a Discord id does not fit a
//! JSON number, and device keys are 64 lowercase hex characters:
//!
//! ```json
//! {
//!   "fetchedAtMs": 1800000000000,
//!   "friends": [
//!     { "id": "80351110224678912", "name": "Ada", "avatar": "0123456789abcdef0123456789abcdef", "devices": [], "heard": [], "listed": [], "mutedInvites": true }
//!   ]
//! }
//! ```
//!
//! `avatar` is left out when the friend has no picture, `heard` and `listed` when they hold no
//! key, and `mutedInvites` unless this user muted the friend's invites. The file is read entry by entry, so a bad entry costs only itself, and unknown fields
//! are ignored. Persisted formats only add fields (ARCHITECTURE.md, Persisted files): a new fact
//! about a friend is a new field.
//!
//! A [`FriendId`] says only what a file or Discord's list held. That a peer *is* that account is
//! said by a [`VerifiedPass`](crate::pass::VerifiedPass) alone: look a friend up with
//! [`Friends::get`], which takes the pass's [`DiscordId`].

use serde_json::{Map, Value, json};

use crate::ids::PeerId;
use crate::pass::DiscordId;

/// The file's name in the app's config folder.
pub const FILE: &str = "friends.json";
/// The most friends kept. Discord allows an account 1000.
pub const MAX_FRIENDS: usize = 1000;
/// The most device keys of one kind kept for one friend. A new one past this replaces the oldest.
pub const MAX_DEVICES: usize = 8;
/// The most device keys the friend directory lists for one friend.
pub const MAX_LISTED: usize = 4;
/// The most characters of a friend's name. Discord allows a display name 32.
pub const MAX_NAME_CHARS: usize = 32;
/// The most bytes read from the file: a full list with the longest entries takes under 1.6 MiB.
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
/// The most bytes read of Discord's answer to the friends request.
pub const MAX_RELATIONSHIPS_BYTES: usize = 4 * 1024 * 1024;
/// A friend relationship in Discord's list. Other types are blocks and pending requests.
const RELATIONSHIP_FRIEND: u64 = 1;

/// A Discord user id as a file or Discord's own list gave it: never zero. It is not proof that
/// any peer is that account.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FriendId(u64);

/// Leaves out the id, which is not for logs.
impl std::fmt::Debug for FriendId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FriendId(..)")
    }
}

impl FriendId {
    /// Reads a Discord id as Discord writes it: plain decimal digits, no sign, not zero.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok().filter(|id| *id != 0).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

/// The hash that names a Discord profile picture: 32 lowercase hex characters, with `a_` in
/// front for an animated one. Nothing else, so it is safe as a path segment of Discord's CDN.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AvatarHash(String);

impl AvatarHash {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix("a_").unwrap_or(text);
        let ok = hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        ok.then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What Discord's list says about one friend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub id: FriendId,
    /// The display name, else the username. Empty when neither reads as a name.
    pub name: String,
    pub avatar: Option<AvatarHash>,
}

/// One friend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    pub id: FriendId,
    /// The last name seen: at most [`MAX_NAME_CHARS`] characters, none a control character. May
    /// be empty.
    pub name: String,
    /// The last picture seen.
    pub avatar: Option<AvatarHash>,
    /// See [`Friend::devices`].
    devices: Vec<PeerId>,
    /// See [`Friend::heard`]. No key here is in `devices` too.
    heard: Vec<PeerId>,
    /// See [`Friend::listed`]. No key here is in `devices` or `heard` too.
    listed: Vec<PeerId>,
    /// See [`Friend::invites_muted`].
    muted_invites: bool,
}

impl Friend {
    /// The devices this person was in a room on that this app hosted: oldest first, at most
    /// [`MAX_DEVICES`], each once. A walk-in on any other device is news to the host.
    pub fn devices(&self) -> &[PeerId] {
        &self.devices
    }

    /// The devices this person only proved by asking over the friend link, under the same
    /// limits. They say where to ask, and vouch for nothing.
    pub fn heard(&self) -> &[PeerId] {
        &self.heard
    }

    /// The devices the friend directory gave in its last answer, at most [`MAX_LISTED`]. They
    /// say where to ask, and vouch for nothing.
    pub fn listed(&self) -> &[PeerId] {
        &self.listed
    }

    /// This user muted this friend's invites, so the app shows none. It goes with the friend.
    pub fn invites_muted(&self) -> bool {
        self.muted_invites
    }
}

/// The friends list: at most [`MAX_FRIENDS`], each id once, in id order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Friends {
    /// When Discord last gave the list, in ms since the Unix epoch. 0 when it never did.
    fetched_at_ms: u64,
    list: Vec<Friend>,
}

/// A name as the list keeps it: trimmed, or empty when it is too long or holds a control
/// character.
pub(crate) fn name(text: &str) -> String {
    let text = text.trim();
    let ok = text.chars().count() <= MAX_NAME_CHARS && !text.chars().any(char::is_control);
    if ok { text.to_owned() } else { String::new() }
}

fn hex(peer: &PeerId) -> String {
    peer.0.iter().map(|b| format!("{b:02x}")).collect()
}

fn peer(text: &str) -> Option<PeerId> {
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(PeerId(key))
}

/// The device keys under `field` that read, in the order given.
pub(crate) fn keys<'a>(
    entry: &'a Map<String, Value>,
    field: &str,
) -> impl Iterator<Item = PeerId> + 'a {
    let values = entry.get(field).and_then(Value::as_array);
    values
        .into_iter()
        .flatten()
        .filter_map(|k| peer(k.as_str()?))
}

/// The first `max` of `keys`, each once and none of them in a list of `taken`.
pub(crate) fn distinct(
    keys: impl IntoIterator<Item = PeerId>,
    max: usize,
    taken: &[&[PeerId]],
) -> Vec<PeerId> {
    let mut out = Vec::new();
    for key in keys {
        if out.len() < max && !out.contains(&key) && !taken.iter().any(|list| list.contains(&key)) {
            out.push(key);
        }
    }
    out
}

/// Adds `device` as the newest of `list`, in place of the oldest when the list is full.
fn push(list: &mut Vec<PeerId>, device: PeerId) {
    if list.len() == MAX_DEVICES {
        list.remove(0);
    }
    list.push(device);
}

fn object(text: &str, max: usize) -> Option<Value> {
    if text.len() > max {
        return None;
    }
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
}

fn seen(id: Option<&Value>, obj: &Map<String, Value>, names: &[&str]) -> Option<Seen> {
    let text = |k: &str| obj.get(k).and_then(Value::as_str);
    Some(Seen {
        id: FriendId::parse(id?.as_str()?)?,
        name: names
            .iter()
            .map(|k| name(text(k).unwrap_or("")))
            .find(|n| !n.is_empty())
            .unwrap_or_default(),
        avatar: text("avatar").and_then(AvatarHash::parse),
    })
}

/// Reads Discord's answer to `GET /users/@me/relationships`: the friends in it, each once, at
/// most [`MAX_FRIENDS`]. None when the text is over [`MAX_RELATIONSHIPS_BYTES`] or not a JSON
/// array. An entry that does not read is left out.
pub fn parse_relationships(text: &str) -> Option<Vec<Seen>> {
    let Value::Array(entries) = object(text, MAX_RELATIONSHIPS_BYTES)? else {
        return None;
    };
    let mut out: Vec<Seen> = entries
        .iter()
        .filter_map(|entry| {
            let entry = entry.as_object()?;
            if entry.get("type").and_then(Value::as_u64) != Some(RELATIONSHIP_FRIEND) {
                return None;
            }
            let user = entry.get("user")?.as_object()?;
            seen(user.get("id"), user, &["global_name", "username"])
        })
        .collect();
    out.sort_by_key(|s| s.id);
    out.dedup_by_key(|s| s.id);
    out.truncate(MAX_FRIENDS);
    Some(out)
}

impl Friends {
    /// Reads a friends file. None when the text is over [`MAX_FILE_BYTES`] or not a JSON object.
    /// An entry without a readable id is left out, and so is a device key that does not read.
    pub fn parse(text: &str) -> Option<Self> {
        let Value::Object(obj) = object(text, MAX_FILE_BYTES)? else {
            return None;
        };
        let mut list: Vec<Friend> = obj
            .get("friends")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| {
                let entry = entry.as_object()?;
                let Seen { id, name, avatar } = seen(entry.get("id"), entry, &["name"])?;
                let devices = distinct(keys(entry, "devices"), MAX_DEVICES, &[]);
                let heard = distinct(keys(entry, "heard"), MAX_DEVICES, &[&devices]);
                let listed = distinct(keys(entry, "listed"), MAX_LISTED, &[&devices, &heard]);
                let muted = entry.get("mutedInvites").and_then(Value::as_bool);
                Some(Friend {
                    id,
                    name,
                    avatar,
                    devices,
                    heard,
                    listed,
                    muted_invites: muted.unwrap_or(false),
                })
            })
            .collect();
        list.sort_by_key(|f| f.id);
        list.dedup_by_key(|f| f.id);
        list.truncate(MAX_FRIENDS);
        Some(Self {
            fetched_at_ms: obj.get("fetchedAtMs").and_then(Value::as_u64).unwrap_or(0),
            list,
        })
    }

    /// The file's text. [`Friends::parse`] reads it back as this list.
    pub fn to_json(&self) -> String {
        let friends: Vec<Value> = self
            .list
            .iter()
            .map(|f| {
                let mut entry = Map::new();
                entry.insert("id".into(), json!(f.id.0.to_string()));
                entry.insert("name".into(), json!(f.name));
                if let Some(avatar) = &f.avatar {
                    entry.insert("avatar".into(), json!(avatar.as_str()));
                }
                let devices: Vec<String> = f.devices.iter().map(hex).collect();
                entry.insert("devices".into(), json!(devices));
                if !f.heard.is_empty() {
                    let heard: Vec<String> = f.heard.iter().map(hex).collect();
                    entry.insert("heard".into(), json!(heard));
                }
                if !f.listed.is_empty() {
                    let listed: Vec<String> = f.listed.iter().map(hex).collect();
                    entry.insert("listed".into(), json!(listed));
                }
                if f.muted_invites {
                    entry.insert("mutedInvites".into(), json!(true));
                }
                Value::Object(entry)
            })
            .collect();
        let mut out = Map::new();
        out.insert("fetchedAtMs".into(), json!(self.fetched_at_ms));
        out.insert("friends".into(), Value::Array(friends));
        Value::Object(out).to_string()
    }

    /// The list after Discord gave `seen` at `now_ms`: exactly the people in `seen`, with their
    /// new names and pictures. Someone who was already a friend keeps their device keys and a
    /// mute, and someone no longer in Discord's list is gone with both.
    pub fn refreshed(&self, mut seen: Vec<Seen>, now_ms: u64) -> Self {
        seen.sort_by_key(|s| s.id);
        seen.dedup_by_key(|s| s.id);
        seen.truncate(MAX_FRIENDS);
        let list = seen
            .into_iter()
            .map(|seen| {
                let kept = self.by_id(seen.id);
                Friend {
                    id: seen.id,
                    // Anyone can build a `Seen`, so the name takes the rule here too.
                    name: name(&seen.name),
                    avatar: seen.avatar,
                    devices: kept.map(|f| f.devices.clone()).unwrap_or_default(),
                    heard: kept.map(|f| f.heard.clone()).unwrap_or_default(),
                    listed: kept.map(|f| f.listed.clone()).unwrap_or_default(),
                    muted_invites: kept.is_some_and(|f| f.muted_invites),
                }
            })
            .collect();
        Self {
            fetched_at_ms: now_ms,
            list,
        }
    }

    /// The friend a checked pass names, if that account is on the list.
    pub fn get(&self, discord: DiscordId) -> Option<&Friend> {
        self.by_id(FriendId(discord.get()))
    }

    fn by_id(&self, id: FriendId) -> Option<&Friend> {
        self.list
            .binary_search_by_key(&id, |f| f.id)
            .ok()
            .map(|i| &self.list[i])
    }

    fn by_pass_mut(&mut self, discord: DiscordId) -> Option<&mut Friend> {
        let id = FriendId(discord.get());
        let i = self.list.binary_search_by_key(&id, |f| f.id).ok()?;
        Some(&mut self.list[i])
    }

    /// Mutes `friend`'s invites, or shows them again. True when that changed anything.
    pub fn mute_invites(&mut self, friend: FriendId, muted: bool) -> bool {
        let Ok(at) = self.list.binary_search_by_key(&friend, |f| f.id) else {
            return false;
        };
        std::mem::replace(&mut self.list[at].muted_invites, muted) != muted
    }

    /// Takes the friend directory's `answer` in place of every friend's [`Friend::listed`]. A
    /// friend the answer leaves out is left with none, an id that is no friend's is ignored, and
    /// of two entries for one id the first stands. A key already in [`Friend::devices`] or
    /// [`Friend::heard`] is not listed too. True when any friend's list changed.
    pub fn set_listed(&mut self, answer: &[(FriendId, Vec<PeerId>)]) -> bool {
        let mut changed = false;
        for friend in &mut self.list {
            let given = answer.iter().find(|(id, _)| *id == friend.id);
            let given = given.map(|(_, keys)| keys.as_slice()).unwrap_or_default();
            let listed = distinct(
                given.iter().copied(),
                MAX_LISTED,
                &[&friend.devices, &friend.heard],
            );
            changed |= friend.listed != listed;
            friend.listed = listed;
        }
        changed
    }

    /// Remembers that the friend a checked pass names was in a room this app hosts, on
    /// `device`. True when the device is new to [`Friend::devices`], heard or listed before or
    /// not. False, and nothing changes, for one already there or an account that is not on the
    /// list.
    pub fn note_device(&mut self, discord: DiscordId, device: PeerId) -> bool {
        let Some(friend) = self.by_pass_mut(discord) else {
            return false;
        };
        if friend.devices.contains(&device) {
            return false;
        }
        friend.heard.retain(|known| *known != device);
        friend.listed.retain(|known| *known != device);
        push(&mut friend.devices, device);
        true
    }

    /// Remembers that the friend a checked pass names asked over the friend link from `device`.
    /// True when the device is new to [`Friend::devices`] and [`Friend::heard`], listed before
    /// or not. False, and nothing changes, for one in either or an account that is not on the
    /// list.
    pub fn note_heard(&mut self, discord: DiscordId, device: PeerId) -> bool {
        let Some(friend) = self.by_pass_mut(discord) else {
            return false;
        };
        if friend.devices.contains(&device) || friend.heard.contains(&device) {
            return false;
        }
        friend.listed.retain(|known| *known != device);
        push(&mut friend.heard, device);
        true
    }

    /// The friends, in id order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Friend> {
        self.list.iter()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// When Discord last gave the list. 0 when it never did.
    pub fn fetched_at_ms(&self) -> u64 {
        self.fetched_at_ms
    }
}

/// The fixed list the downgrade fixture of [`FILE`] is written from.
#[doc(hidden)]
pub fn fixture() -> Friends {
    let seen = vec![
        Seen {
            id: FriendId(80351110224678912),
            name: "Ada".into(),
            avatar: AvatarHash::parse("a_0123456789abcdef0123456789abcdef"),
        },
        Seen {
            id: FriendId(u64::MAX),
            name: String::new(),
            avatar: None,
        },
    ];
    let mut friends = Friends::default().refreshed(seen, 1_800_000_000_000);
    friends.list[0].devices = vec![PeerId([1; 32]), PeerId([2; 32])];
    friends.list[0].heard = vec![PeerId([3; 32])];
    friends.list[0].listed = vec![PeerId([4; 32])];
    friends.list[0].muted_invites = true;
    friends
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef";

    fn seen(id: u64, name: &str) -> Seen {
        Seen {
            id: FriendId(id),
            name: name.into(),
            avatar: None,
        }
    }

    /// A pass the test service key signed for `discord`, checked, as the gate will hold it.
    fn discord(id: u64) -> DiscordId {
        crate::pass::tests::verified_for(id).discord()
    }

    #[test]
    fn the_file_reads_back_as_the_list_that_wrote_it() {
        let friends = fixture();
        let text = friends.to_json();
        assert_eq!(Friends::parse(&text), Some(friends.clone()));
        assert_eq!(
            text,
            format!(
                r#"{{"fetchedAtMs":1800000000000,"friends":[{{"avatar":"a_{HASH}","devices":["{}","{}"],"heard":["{}"],"id":"80351110224678912","listed":["{}"],"mutedInvites":true,"name":"Ada"}},{{"devices":[],"id":"18446744073709551615","name":""}}]}}"#,
                "01".repeat(32),
                "02".repeat(32),
                "03".repeat(32),
                "04".repeat(32)
            )
        );
        assert_eq!(Friends::parse("{}"), Some(Friends::default()));
    }

    #[test]
    fn a_file_that_is_no_object_or_too_large_does_not_read() {
        for text in ["", "[]", "null", "{", "7"] {
            assert_eq!(Friends::parse(text), None, "{text}");
        }
        let large = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_FILE_BYTES));
        assert_eq!(Friends::parse(&large), None);
    }

    #[test]
    fn a_bad_entry_costs_only_itself() {
        let text = format!(
            r#"{{"fetchedAtMs":"soon","later":true,"friends":[
                7, null, {{}}, {{"id":5}}, {{"id":"0"}}, {{"id":"-3"}}, {{"id":"+3"}}, {{"id":"1e3"}},
                {{"id":"18446744073709551616"}}, {{"id":" 4"}},
                {{"id":"9","name":"{long}","avatar":"../x","devices":"none"}},
                {{"id":"3","name":"  Bix\u0007 ","devices":[]}},
                {{"id":"2","name":" Cy ","avatar":"{HASH}","extra":1,
                  "devices":["{a}","{a}","zz",4,"{upper}","{b}"]}},
                {{"id":"2","name":"again"}}
            ]}}"#,
            long = "n".repeat(MAX_NAME_CHARS + 1),
            a = "0a".repeat(32),
            b = "0b".repeat(32),
            upper = "0A".repeat(32),
        );
        let friends = Friends::parse(&text).unwrap();
        assert_eq!(friends.fetched_at_ms(), 0);
        let got: Vec<_> = friends.iter().collect();
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].id.get(), got[0].name.as_str()), (2, "Cy"));
        assert_eq!(got[0].avatar.as_ref().map(AvatarHash::as_str), Some(HASH));
        assert_eq!(got[0].devices(), [PeerId([0x0a; 32]), PeerId([0x0b; 32])]);
        assert_eq!((got[1].id.get(), got[1].name.as_str()), (3, ""));
        assert_eq!(
            (got[2].id.get(), got[2].name.as_str(), &got[2].avatar),
            (9, "", &None)
        );
    }

    #[test]
    fn the_file_keeps_at_most_the_limits() {
        let devices: Vec<String> = (0..=MAX_DEVICES as u8)
            .map(|i| hex(&PeerId([i; 32])))
            .collect();
        let entries: Vec<Value> = (1..=MAX_FRIENDS as u64 + 5)
            .map(|id| {
                let heard: Vec<String> = (100..=100 + MAX_DEVICES as u8)
                    .map(|i| hex(&PeerId([i; 32])))
                    .collect();
                let listed: Vec<String> = (200..=200 + MAX_LISTED as u8)
                    .map(|i| hex(&PeerId([i; 32])))
                    .collect();
                let name = "\u{1f600}".repeat(MAX_NAME_CHARS);
                let avatar = format!("a_{HASH}");
                json!({ "id": id.to_string(), "name": name, "avatar": avatar,
                        "devices": devices, "heard": heard, "listed": listed })
            })
            .collect();
        let friends = Friends::parse(&json!({ "friends": entries }).to_string()).unwrap();
        assert_eq!(friends.len(), MAX_FRIENDS);
        assert!(friends.iter().all(|f| f.devices().len() == MAX_DEVICES));
        assert!(friends.iter().all(|f| f.heard().len() == MAX_DEVICES));
        assert!(friends.iter().all(|f| f.listed().len() == MAX_LISTED));
        assert!(friends.to_json().len() < MAX_FILE_BYTES * 4 / 5);
    }

    #[test]
    fn an_avatar_hash_is_hex_and_nothing_else() {
        assert!(AvatarHash::parse(HASH).is_some());
        assert!(AvatarHash::parse(&format!("a_{HASH}")).is_some());
        for bad in [
            "",
            "a_",
            &HASH[1..],
            &format!("{HASH}0"),
            &format!("b_{HASH}"),
            &HASH.to_uppercase(),
            &format!("../{}", &HASH[3..]),
            &format!("{}/", &HASH[1..]),
        ] {
            assert!(AvatarHash::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn discords_list_keeps_friends_only() {
        let text = format!(
            r#"[
              {{"id":"11","type":1,"nickname":"pal","since":"2020","user":{{"id":"11","username":"ada.static","global_name":"Ada","avatar":"{HASH}"}}}},
              {{"id":"12","type":1,"user":{{"id":"12","username":"bix","global_name":null,"avatar":null}}}},
              {{"id":"13","type":2,"user":{{"id":"13","username":"blocked"}}}},
              {{"id":"14","type":3,"user":{{"id":"14","username":"incoming"}}}},
              {{"id":"15","type":"1","user":{{"id":"15","username":"wrong type"}}}},
              {{"id":"16","type":1}},
              {{"id":"17","type":1,"user":{{"id":17,"username":"number id"}}}},
              {{"id":"11","type":1,"user":{{"id":"11","username":"twice"}}}},
              "x"
            ]"#
        );
        let got = parse_relationships(&text).unwrap();
        assert_eq!(
            got,
            [
                Seen {
                    id: FriendId(11),
                    name: "Ada".into(),
                    avatar: AvatarHash::parse(HASH)
                },
                seen(12, "bix"),
            ]
        );
        assert_eq!(parse_relationships("[]"), Some(vec![]));
        for bad in ["{}", "", r#"{"message":"401: Unauthorized","code":0}"#] {
            assert_eq!(parse_relationships(bad), None, "{bad}");
        }
        let large = format!(r#"["{}"]"#, "x".repeat(MAX_RELATIONSHIPS_BYTES));
        assert_eq!(parse_relationships(&large), None);
        let many: Vec<Value> = (1..=MAX_FRIENDS as u64 + 1)
            .map(|id| json!({ "type": 1, "user": { "id": id.to_string(), "username": "u" } }))
            .collect();
        assert_eq!(
            parse_relationships(&json!(many).to_string()).unwrap().len(),
            MAX_FRIENDS
        );
    }

    #[test]
    fn a_refresh_keeps_the_devices_of_those_still_friends() {
        let mut friends = Friends::default().refreshed(vec![seen(2, "Bix"), seen(1, "Ada")], 10);
        assert!(friends.note_device(discord(1), PeerId([7; 32])));
        assert!(friends.note_heard(discord(1), PeerId([8; 32])));
        let next = friends.refreshed(
            vec![seen(3, "Cy"), seen(1, "Ada Static"), seen(1, "twice")],
            20,
        );
        assert_eq!(next.fetched_at_ms(), 20);
        let got: Vec<_> = next
            .iter()
            .map(|f| (f.id.get(), f.name.as_str(), f.devices().len()))
            .collect();
        assert_eq!(got, [(1, "Ada Static", 1), (3, "Cy", 0)]);
        assert_eq!(next.get(discord(1)).unwrap().heard(), [PeerId([8; 32])]);
        assert!(next.get(discord(2)).is_none());
        assert_eq!(next.get(discord(3)).map(|f| f.name.as_str()), Some("Cy"));
    }

    #[test]
    fn a_refresh_keeps_names_by_the_rule_of_the_file() {
        let long = "n".repeat(MAX_NAME_CHARS + 1);
        let given = vec![seen(1, "  Ada "), seen(2, "a\u{7}"), seen(3, &long)];
        let friends = Friends::default().refreshed(given, 10);
        let names: Vec<_> = friends.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Ada", "", ""]);
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends));
    }

    #[test]
    fn a_mute_stays_in_the_file_and_through_a_refresh_and_goes_with_the_friend() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada"), seen(2, "Bix")], 10);
        let muted = |f: &Friends, id: u64| f.get(discord(id)).map(Friend::invites_muted);
        assert!(!friends.to_json().contains("mutedInvites"), "left out");
        assert!(friends.mute_invites(FriendId(1), true));
        assert!(!friends.mute_invites(FriendId(1), true), "muted already");
        assert!(!friends.mute_invites(FriendId(9), true), "not a friend");
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends.clone()));
        let next = friends.refreshed(vec![seen(1, "Ada"), seen(2, "Bix")], 20);
        assert_eq!(
            (muted(&next, 1), muted(&next, 2)),
            (Some(true), Some(false))
        );
        // Unfriended and back, the mute is forgotten.
        let gone = next.refreshed(vec![seen(2, "Bix")], 30);
        let back = gone.refreshed(vec![seen(1, "Ada")], 40);
        assert_eq!(muted(&back, 1), Some(false));
        let mut friends = next;
        assert!(friends.mute_invites(FriendId(1), false));
        assert_eq!(muted(&friends, 1), Some(false));
    }

    #[test]
    fn a_new_device_past_the_limit_replaces_the_oldest() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        assert!(
            !friends.note_device(discord(2), PeerId([1; 32])),
            "not a friend"
        );
        for i in 0..MAX_DEVICES as u8 {
            assert!(friends.note_device(discord(1), PeerId([i; 32])));
            assert!(
                !friends.note_device(discord(1), PeerId([i; 32])),
                "seen already"
            );
        }
        assert!(friends.note_device(discord(1), PeerId([99; 32])));
        let devices = friends.get(discord(1)).unwrap().devices();
        assert_eq!(devices.len(), MAX_DEVICES);
        assert_eq!(
            (devices[0], devices[MAX_DEVICES - 1]),
            (PeerId([1; 32]), PeerId([99; 32]))
        );
    }

    #[test]
    fn a_device_only_heard_is_still_new_when_it_comes_into_a_room() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        let (first, second) = (PeerId([1; 32]), PeerId([2; 32]));
        assert!(!friends.note_heard(discord(2), first), "not a friend");
        assert!(friends.note_heard(discord(1), first));
        assert!(!friends.note_heard(discord(1), first), "heard already");
        assert!(friends.note_heard(discord(1), second));
        let ada = friends.get(discord(1)).unwrap();
        assert_eq!(
            (ada.devices(), ada.heard()),
            (&[][..], &[first, second][..])
        );

        assert!(friends.note_device(discord(1), first), "new to the host");
        let ada = friends.get(discord(1)).unwrap();
        assert_eq!((ada.devices(), ada.heard()), (&[first][..], &[second][..]));
        assert!(!friends.note_device(discord(1), first), "seen already");
        let before = friends.clone();
        assert!(!friends.note_heard(discord(1), first), "vouched already");
        assert_eq!(friends, before);
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends));
    }

    #[test]
    fn asks_from_new_keys_push_out_no_vouched_device() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        assert!(friends.note_device(discord(1), PeerId([200; 32])));
        for i in 0..=MAX_DEVICES as u8 {
            assert!(friends.note_heard(discord(1), PeerId([i; 32])));
        }
        let ada = friends.get(discord(1)).unwrap();
        assert_eq!(ada.devices(), [PeerId([200; 32])]);
        assert_eq!(ada.heard().len(), MAX_DEVICES);
        assert_eq!(
            (ada.heard()[0], ada.heard()[MAX_DEVICES - 1]),
            (PeerId([1; 32]), PeerId([MAX_DEVICES as u8; 32]))
        );
    }

    #[test]
    fn a_heard_key_reads_by_the_rules_of_a_device_and_never_stands_in_both() {
        let [a, b] = ["0a".repeat(32), "0b".repeat(32)];
        let without = format!(r#"{{"friends":[{{"id":"1","devices":["{a}"]}}]}}"#);
        let friends = Friends::parse(&without).unwrap();
        assert_eq!(friends.get(discord(1)).unwrap().heard(), []);

        let both = format!(
            r#"{{"friends":[{{"id":"1","devices":["{a}"],"heard":["{a}","{b}","{b}","zz",4]}},
                           {{"id":"2","heard":"none"}}]}}"#
        );
        let friends = Friends::parse(&both).unwrap();
        let one = friends.get(discord(1)).unwrap();
        assert_eq!(one.devices(), [PeerId([0x0a; 32])]);
        assert_eq!(one.heard(), [PeerId([0x0b; 32])]);
        assert_eq!(friends.get(discord(2)).unwrap().heard(), []);
    }

    fn key(n: u8) -> PeerId {
        PeerId([n; 32])
    }

    /// Ada's three lists, in the order of trust.
    fn lists(friends: &Friends) -> (&[PeerId], &[PeerId], &[PeerId]) {
        let ada = friends.get(discord(1)).unwrap();
        (ada.devices(), ada.heard(), ada.listed())
    }

    #[test]
    fn an_answer_replaces_every_listed_key() {
        let mut friends =
            Friends::default().refreshed(vec![seen(1, "Ada"), seen(2, "Bix"), seen(3, "Cy")], 10);
        let answer = [
            (FriendId(1), vec![key(1), key(2)]),
            (FriendId(2), vec![key(3)]),
            (FriendId(9), vec![key(4)]),
            (FriendId(1), vec![key(5)]),
        ];
        assert!(friends.set_listed(&answer));
        let listed = |friends: &Friends| -> Vec<(u64, Vec<PeerId>)> {
            let each = friends.iter();
            each.map(|f| (f.id.get(), f.listed().to_vec())).collect()
        };
        assert_eq!(
            listed(&friends),
            [(1, vec![key(1), key(2)]), (2, vec![key(3)]), (3, vec![])]
        );
        assert!(!friends.set_listed(&answer), "nothing new");
        assert!(friends.set_listed(&[(FriendId(1), vec![key(6)])]));
        assert_eq!(
            listed(&friends),
            [(1, vec![key(6)]), (2, vec![]), (3, vec![])]
        );
        assert!(friends.set_listed(&[]));
        assert!(!friends.set_listed(&[]));
        assert_eq!(friends.len(), 3, "an answer adds and drops no friend");
    }

    #[test]
    fn a_listed_key_is_never_one_this_app_knows_already() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        friends.note_device(discord(1), key(1));
        friends.note_heard(discord(1), key(2));
        let many: Vec<PeerId> = [1, 2, 3, 3, 4, 5, 6, 7].map(key).into();
        assert!(friends.set_listed(&[(FriendId(1), many)]));
        assert_eq!(
            lists(&friends),
            (
                &[key(1)][..],
                &[key(2)][..],
                &[key(3), key(4), key(5), key(6)][..]
            ),
            "the known keys take no place under the cap"
        );

        assert!(friends.note_heard(discord(1), key(3)), "it asked");
        assert_eq!(lists(&friends).2, [key(4), key(5), key(6)]);
        assert!(!friends.note_heard(discord(1), key(3)), "heard already");
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends));
    }

    #[test]
    fn a_listed_key_is_still_new_when_it_comes_into_a_room() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        friends.set_listed(&[(FriendId(1), vec![key(1), key(2)])]);
        assert!(friends.note_device(discord(1), key(1)), "new to the host");
        assert_eq!(lists(&friends), (&[key(1)][..], &[][..], &[key(2)][..]));
        assert!(!friends.note_device(discord(1), key(1)), "seen already");
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends));
    }

    #[test]
    fn listed_keys_live_in_the_file_and_through_a_refresh() {
        let mut friends = Friends::default().refreshed(vec![seen(1, "Ada")], 10);
        assert!(!friends.to_json().contains("listed"), "left out when empty");
        friends.set_listed(&[(FriendId(1), vec![key(2), key(1)])]);
        assert_eq!(Friends::parse(&friends.to_json()), Some(friends.clone()));
        let next = friends.refreshed(vec![seen(1, "Ada")], 20);
        assert_eq!(lists(&next).2, [key(2), key(1)]);
    }

    #[test]
    fn a_listed_key_in_a_file_reads_by_the_rules_of_a_device_and_stands_in_one_list() {
        let [a, b, c, d, e, f, g] = [1, 2, 3, 4, 5, 6, 7].map(|n| hex(&key(n)));
        let text = format!(
            r#"{{"friends":[{{"id":"1","devices":["{a}"],"heard":["{b}"],"later":["{c}"],
                "listed":["{a}","{b}","{c}","{c}","zz",4,"{d}","{e}","{f}","{g}"]}},
              {{"id":"2","devices":["{a}"]}},{{"id":"3","listed":"none"}}]}}"#
        );
        let friends = Friends::parse(&text).unwrap();
        assert_eq!(
            lists(&friends),
            (
                &[key(1)][..],
                &[key(2)][..],
                &[key(3), key(4), key(5), key(6)][..]
            )
        );
        let two = friends.get(discord(2)).unwrap();
        assert_eq!((two.devices(), two.listed()), (&[key(1)][..], &[][..]));
        assert_eq!(friends.get(discord(3)).unwrap().listed(), []);
    }

    #[test]
    fn an_id_never_shows_in_debug() {
        assert_eq!(format!("{:?}", FriendId(80351110224678912)), "FriendId(..)");
    }
}
