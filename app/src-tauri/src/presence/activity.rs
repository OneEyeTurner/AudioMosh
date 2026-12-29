//! What AudioMosh shows on a Discord profile, decided from the room alone. No I/O and no clock:
//! the caller passes the time the member joined and the random party id.
//!
//! The payload holds fixed text, numbers and a party id that is random per room session. No
//! ticket, room secret, peer id, name, source label or track title has a field to go into. A
//! member that lets people on Discord join adds one more string: the join code of the host's
//! ask-first invite, which carries no address (`RoomTicket::join_code`).

use std::fmt;

use mosh_core::ids::MemberIdx;
use mosh_core::room::{Mode, RoomState};
use mosh_core::wire::MAX_MEMBERS;
use serde::Serialize;

pub const DETAILS: &str = "Moshing with friends";
/// The name of the art asset in the Discord Developer Portal (`docs/discord.md`).
pub const LOGO_ASSET: &str = "logo";
pub const LOGO_TEXT: &str = "AudioMosh";
pub const BUTTON_LABEL: &str = "Get AudioMosh";
/// The page that offers the download. A constant, so no invite can ride on the button.
pub const BUTTON_URL: &str = "https://audiomosh.party/join/";

/// What the room plays: live shares (Open, Elected, Round robin) or the shared queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plays {
    Live,
    Queue,
}

/// The room as presence sees it: a role, a mode and a head count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InRoom {
    party: u128,
    joined_ms: u64,
    /// The host can change while the room lives, so each snapshot says.
    hosting: bool,
    plays: Plays,
    members: usize,
    /// The join code of this member's own Discord invite, while it hosts and offers one.
    join: Option<JoinCode>,
    /// The join code this member's host shares, while it is a guest. Apart from `join`, so taking
    /// away the one never takes the other.
    host_join: Option<JoinCode>,
}

/// A join code. It carries an invite token, so `Debug` never prints it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct JoinCode(String);

impl fmt::Debug for JoinCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JoinCode(..)")
    }
}

impl InRoom {
    /// `party` is a fresh random value for this room session, never derived from the ticket.
    /// `joined_ms` is when this member entered the room, in Unix milliseconds.
    pub fn new(party: u128, joined_ms: u64, me: MemberIdx, room: &RoomState) -> Self {
        let mut r = Self {
            party,
            joined_ms,
            hosting: false,
            plays: Plays::Live,
            members: 1,
            join: None,
            host_join: None,
        };
        r.follow(me, room);
        r
    }

    /// Takes the role, the head count and the mode from a new snapshot. True when one changed.
    /// `me` is this member's index now: a member that rejoins can come back under another one.
    pub fn follow(&mut self, me: MemberIdx, room: &RoomState) -> bool {
        let hosting = room.host == me;
        let plays = match room.mode {
            Mode::Queue => Plays::Queue,
            Mode::Open | Mode::Elected | Mode::RoundRobin { .. } | Mode::Multi => Plays::Live,
        };
        // This member counts itself, and the wire format caps a room at MAX_MEMBERS.
        let members = room.members.len().clamp(1, MAX_MEMBERS);
        let changed = (hosting, plays, members) != (self.hosting, self.plays, self.members);
        self.hosting = hosting;
        self.plays = plays;
        self.members = members;
        changed
    }

    pub fn party(&self) -> u128 {
        self.party
    }

    /// The join code for this member's role: its own while it hosts, its host's otherwise.
    fn offered(&self) -> Option<&JoinCode> {
        match self.hosting {
            true => self.join.as_ref(),
            false => self.host_join.as_ref(),
        }
    }

    /// The join code Discord gets, if any.
    #[cfg(test)]
    pub fn join(&self) -> Option<&str> {
        self.offered().map(|c| c.0.as_str())
    }

    /// Sets the join code of this member's own invite, or takes it away with `None`. True when it
    /// changed.
    pub fn set_join(&mut self, code: Option<String>) -> bool {
        let code = code.map(JoinCode);
        std::mem::replace(&mut self.join, code.clone()) != code
    }

    /// Sets the join code the host shares, as [`InRoom::set_join`] sets this member's own.
    pub fn set_host_join(&mut self, code: Option<String>) -> bool {
        let code = code.map(JoinCode);
        std::mem::replace(&mut self.host_join, code.clone()) != code
    }
}

/// Discord's activity object, as `SET_ACTIVITY` takes it. Every string is a constant except the
/// party id, which is 32 hex digits of a random number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Activity {
    details: &'static str,
    state: &'static str,
    timestamps: Timestamps,
    assets: Assets,
    party: Party,
    /// Only while the member's Join button is on and there is a code. Discord then shows its own
    /// Join button, and none of ours: a button with a join secret is not documented to work.
    #[serde(skip_serializing_if = "Option::is_none")]
    secrets: Option<Secrets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buttons: Option<[Button; 1]>,
}

impl Activity {
    /// The join code it carries, so friends may ask to join.
    pub fn join(&self) -> Option<&JoinCode> {
        self.secrets.as_ref().map(|s| &s.join)
    }

    /// The same activity with no join code, so it has the Get AudioMosh button.
    pub fn without_join(&self) -> Self {
        Self {
            secrets: None,
            buttons: Some(GET_BUTTON),
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Secrets {
    /// The join code of the room's Discord invite.
    join: JoinCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Timestamps {
    /// Unix milliseconds. Discord counts the elapsed time up from it.
    start: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Assets {
    large_image: &'static str,
    large_text: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Party {
    id: String,
    /// Members in the room, and the most it can hold. Discord shows "(3 of 16)".
    size: [usize; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Button {
    label: &'static str,
    url: &'static str,
}

const GET_BUTTON: [Button; 1] = [Button {
    label: BUTTON_LABEL,
    url: BUTTON_URL,
}];

fn state_text(hosting: bool, plays: Plays) -> &'static str {
    match (hosting, plays) {
        (true, Plays::Live) => "Hosting · Live",
        (true, Plays::Queue) => "Hosting · Queue",
        (false, Plays::Live) => "Listening · Live",
        (false, Plays::Queue) => "Listening · Queue",
    }
}

/// The activity to show, or `None` to show nothing: the setting is off, or there is no room.
/// `ask` is whether this member's profile gets the Join button.
pub fn activity(enabled: bool, ask: bool, room: Option<&InRoom>) -> Option<Activity> {
    let room = room.filter(|_| enabled)?;
    let secrets = room
        .offered()
        .filter(|_| ask)
        .map(|join| Secrets { join: join.clone() });
    let buttons = secrets.is_none().then_some(GET_BUTTON);
    Some(Activity {
        details: DETAILS,
        state: state_text(room.hosting, room.plays),
        timestamps: Timestamps {
            start: room.joined_ms,
        },
        assets: Assets {
            large_image: LOGO_ASSET,
            large_text: LOGO_TEXT,
        },
        party: Party {
            id: format!("{:032x}", room.party),
            size: [room.members, MAX_MEMBERS],
        },
        secrets,
        buttons,
    })
}

/// True for a Discord application id: a snowflake of 17 to 20 digits. The placeholder is not one,
/// so a build without a real id never talks to Discord.
pub fn is_app_id(id: &str) -> bool {
    (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::{PeerAddr, PeerId, SourceId};
    use mosh_core::room::{
        Intent, ModeKind, SourceInfo, SourceKind, apply, join, move_host, transfer,
    };

    /// The first member to join hosts.
    const HOST: MemberIdx = MemberIdx(0);

    const PARTY: u128 = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210;
    const JOINED: u64 = 1_765_000_000_000;

    /// A room whose every peer string is distinctive, so a leak would show in the payload.
    fn room() -> (RoomState, MemberIdx) {
        let mut s = RoomState::default();
        let host = join(
            &mut s,
            PeerId([0xab; 32]),
            "HostNameAda".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let guest = join(
            &mut s,
            PeerId([0xcd; 32]),
            "GuestNameBo".into(),
            PeerAddr::default(),
        )
        .unwrap();
        let info = SourceInfo {
            label: "LabelSpotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(&mut s, guest, Intent::Publish(SourceId(0), info), 0).unwrap();
        let song = Intent::Enqueue {
            title: "TitleSecretSong".into(),
            duration_ms: Some(1000),
        };
        apply(&mut s, guest, song, 0).unwrap();
        assert_eq!(s.host, host);
        (s, guest)
    }

    fn json(a: &Activity) -> serde_json::Value {
        serde_json::to_value(a).unwrap()
    }

    fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
            serde_json::Value::Object(o) => {
                // Keys are fixed by the struct, but check them too.
                for (k, v) in o {
                    out.push(k.clone());
                    strings(v, out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn nothing_shows_while_the_setting_is_off_or_outside_a_room() {
        let (s, me) = room();
        let r = InRoom::new(PARTY, JOINED, me, &s);
        assert_eq!(activity(false, false, Some(&r)), None);
        assert_eq!(activity(true, false, None), None);
        assert_eq!(activity(false, false, None), None);
        assert!(activity(true, false, Some(&r)).is_some());
    }

    #[test]
    fn the_payload_has_the_documented_shape() {
        let (s, _) = room();
        let r = InRoom::new(PARTY, JOINED, HOST, &s);
        let v = json(&activity(true, false, Some(&r)).unwrap());
        assert_eq!(
            v,
            serde_json::json!({
                "details": "Moshing with friends",
                "state": "Hosting · Live",
                "timestamps": { "start": JOINED },
                "assets": { "large_image": "logo", "large_text": "AudioMosh" },
                "party": { "id": "0123456789abcdeffedcba9876543210", "size": [2, 16] },
                "buttons": [{
                    "label": "Get AudioMosh",
                    "url": "https://audiomosh.party/join/"
                }],
            })
        );
    }

    #[test]
    fn the_state_names_the_role_and_what_plays() {
        let (mut s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, guest, &s);
        let state = |r: &InRoom| json(&activity(true, false, Some(r)).unwrap())["state"].clone();
        assert_eq!(state(&r), "Listening · Live");
        apply(&mut s, HOST, Intent::SetMode(ModeKind::Queue), 0).unwrap();
        assert!(r.follow(guest, &s));
        assert_eq!(state(&r), "Listening · Queue");
        let host = InRoom::new(PARTY, JOINED, HOST, &s);
        assert_eq!(state(&host), "Hosting · Queue");
        // Elected and round robin play live shares too.
        apply(&mut s, HOST, Intent::SetMode(ModeKind::Elected), 0).unwrap();
        assert!(r.follow(guest, &s));
        assert_eq!(state(&r), "Listening · Live");
        let rr = ModeKind::RoundRobin { turn_ms: 60_000 };
        apply(&mut s, HOST, Intent::SetMode(rr), 0).unwrap();
        assert!(!r.follow(guest, &s), "round robin is still live");
        // The host hands the room to the guest, which hosts from then on.
        move_host(&mut s, guest).unwrap();
        assert!(r.follow(guest, &s));
        assert_eq!(state(&r), "Hosting · Live");
    }

    #[test]
    fn a_member_back_under_a_new_index_hosts_only_when_the_room_names_that_index() {
        // The guest joined at 1, lost its link, and came back at 3 while another member took 1.
        let (mut s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, guest, &s);
        let state = |r: &InRoom| json(&activity(true, false, Some(r)).unwrap())["state"].clone();
        let mut add =
            |n: u8, name: &str| join(&mut s, PeerId([n; 32]), name.into(), PeerAddr::default());
        add(0x21, "ann").unwrap();
        let back = add(0x22, "back").unwrap();
        assert_eq!(back, MemberIdx(3));
        move_host(&mut s, guest).unwrap();
        r.follow(back, &s);
        assert_eq!(
            state(&r),
            "Listening · Live",
            "index 1 hosts, and it is not this member"
        );
        move_host(&mut s, back).unwrap();
        assert!(r.follow(back, &s));
        assert_eq!(state(&r), "Hosting · Live");
    }

    #[test]
    fn the_party_size_follows_the_head_count() {
        let (mut s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, guest, &s);
        let size =
            |r: &InRoom| json(&activity(true, false, Some(r)).unwrap())["party"]["size"].clone();
        assert_eq!(size(&r), serde_json::json!([2, 16]));
        join(
            &mut s,
            PeerId([0x11; 32]),
            "third".into(),
            PeerAddr::default(),
        )
        .unwrap();
        assert!(r.follow(guest, &s));
        assert_eq!(size(&r), serde_json::json!([3, 16]));
        // A snapshot that changes only names, labels or the queue changes nothing shown.
        let song = Intent::Enqueue {
            title: "another".into(),
            duration_ms: None,
        };
        apply(&mut s, guest, song, 0).unwrap();
        assert!(!r.follow(guest, &s));
    }

    #[test]
    fn no_peer_string_or_id_reaches_the_payload() {
        let (s, guest) = room();
        let ticketish = "mosh2abcdefghijklmnop";
        for me in [HOST, guest] {
            let r = InRoom::new(PARTY, JOINED, me, &s);
            let a = activity(true, false, Some(&r)).unwrap();
            let text = serde_json::to_string(&a).unwrap();
            let mut leaks = vec![
                ticketish.to_owned(),
                "mosh1".into(),
                "mosh2".into(),
                "audiomosh://".into(),
            ];
            for m in s.members.values() {
                leaks.push(m.name.clone());
                leaks.push(m.peer.0.iter().map(|b| format!("{b:02x}")).collect());
                leaks.push(m.peer.0[..4].iter().map(|b| format!("{b:02x}")).collect());
                leaks.extend(m.sources.values().map(|i| i.label.clone()));
            }
            leaks.extend(s.queue.iter().map(|e| e.title.clone()));
            for leak in &leaks {
                assert!(!text.contains(leak.as_str()), "{leak} leaked into {text}");
            }
            // Stronger: every string is a known constant or the party id.
            let party = format!("{PARTY:032x}");
            let allowed = [
                DETAILS,
                "Hosting · Live",
                "Listening · Live",
                LOGO_ASSET,
                LOGO_TEXT,
                BUTTON_LABEL,
                BUTTON_URL,
                party.as_str(),
            ];
            let keys = [
                "details",
                "state",
                "timestamps",
                "start",
                "assets",
                "large_image",
                "large_text",
                "party",
                "id",
                "size",
                "buttons",
                "label",
                "url",
            ];
            let mut all = Vec::new();
            strings(&json(&a), &mut all);
            for s in all {
                assert!(
                    allowed.contains(&s.as_str()) || keys.contains(&s.as_str()),
                    "unexpected string {s:?} in {text}"
                );
            }
            // No join secret, match secret or instance flag: nothing that lets anyone in.
            assert!(
                !text.contains("secret") && !text.contains("instance"),
                "{text}"
            );
        }
    }

    const CODE: &str = "mosh2examplejoincodeforthetests";

    #[test]
    fn a_host_that_lets_friends_ask_shows_its_join_code_instead_of_the_button() {
        let (s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, HOST, &s);
        assert!(r.set_join(Some(CODE.into())));
        assert!(
            !r.set_join(Some(CODE.into())),
            "the same code changes nothing"
        );
        let asks = json(&activity(true, true, Some(&r)).unwrap());
        assert_eq!(asks["secrets"], serde_json::json!({ "join": CODE }));
        assert!(
            asks.get("buttons").is_none(),
            "Discord shows Ask to Join instead"
        );
        // Every other field keeps its constant text.
        let plain = json(&activity(true, false, Some(&r)).unwrap());
        for k in ["details", "state", "timestamps", "assets", "party"] {
            assert_eq!(asks[k], plain[k], "{k}");
        }
        assert!(plain.get("secrets").is_none(), "the setting is off");
        let refused = activity(true, true, Some(&r)).unwrap().without_join();
        assert_eq!(json(&refused), plain, "a refused code leaves the button");
        assert_eq!(plain["buttons"][0]["label"], BUTTON_LABEL);
        assert_eq!(activity(false, true, Some(&r)), None);
        // A guest never shows its own, left from when it hosted.
        let mut g = InRoom::new(PARTY, JOINED, guest, &s);
        g.set_join(Some(CODE.into()));
        assert!(
            json(&activity(true, true, Some(&g)).unwrap())
                .get("secrets")
                .is_none()
        );
        // Debug output never shows it, so a stray `{:?}` cannot log an invite token.
        let printed = format!("{r:?} {:?}", activity(true, true, Some(&r)));
        assert!(!printed.contains(CODE), "{printed}");
        assert!(r.set_join(None));
        let gone = json(&activity(true, true, Some(&r)).unwrap());
        assert!(gone.get("secrets").is_none());
        assert_eq!(gone["buttons"][0]["label"], BUTTON_LABEL);
    }

    #[test]
    fn the_party_id_is_the_random_value_alone() {
        let (s, guest) = room();
        let a = InRoom::new(1, JOINED, guest, &s);
        let b = InRoom::new(2, JOINED, guest, &s);
        let id = |r: &InRoom| json(&activity(true, false, Some(r)).unwrap())["party"]["id"].clone();
        assert_eq!(id(&a), "00000000000000000000000000000001");
        assert_ne!(id(&a), id(&b));
        assert_eq!(a.party(), 1);
    }

    #[test]
    fn only_a_snowflake_counts_as_an_app_id() {
        assert!(is_app_id("1234567890123456789"));
        assert!(is_app_id("12345678901234567"));
        assert!(is_app_id(super::super::DISCORD_APP_ID));
        assert!(!is_app_id("PASTE_DISCORD_APPLICATION_ID"));
        for bad in [
            "",
            "0",
            "1234",
            "12345678901234567890123",
            "12345678901234567a",
            " 1234567890123456789",
        ] {
            assert!(!is_app_id(bad), "{bad:?}");
        }
    }

    /// What `me` shows with the join setting `ask` and, once one is made, the join code.
    fn shown(me: MemberIdx, ask: bool, code: Option<&str>) -> serde_json::Value {
        let (s, _) = room();
        let mut r = InRoom::new(PARTY, JOINED, me, &s);
        r.set_join(code.map(str::to_owned));
        json(&activity(true, ask, Some(&r)).unwrap())
    }

    const HOSTS_CODE: &str = "mosh2thehostsjoincodeforthetests";

    fn secret(ask: bool, r: &InRoom) -> Option<String> {
        let v = json(&activity(true, ask, Some(r)).unwrap());
        assert_ne!(v.get("secrets").is_some(), v.get("buttons").is_some());
        v["secrets"]["join"].as_str().map(str::to_owned)
    }

    #[test]
    fn a_guest_shows_its_hosts_code_while_its_own_join_is_on() {
        let (s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, guest, &s);
        assert!(r.set_host_join(Some(HOSTS_CODE.into())));
        assert!(!r.set_host_join(Some(HOSTS_CODE.into())));
        assert_eq!(secret(true, &r).as_deref(), Some(HOSTS_CODE));
        assert_eq!(secret(false, &r), None, "its own Join is off");
        assert_eq!(activity(false, true, Some(&r)), None);
        let printed = format!("{r:?}");
        assert!(!printed.contains(HOSTS_CODE), "{printed}");
        // The party stays the member's own, so two profiles do not show one party.
        let v = json(&activity(true, true, Some(&r)).unwrap());
        assert_eq!(v["party"]["id"], format!("{PARTY:032x}"));
        assert!(r.set_host_join(None));
        assert_eq!(secret(true, &r), None);
    }

    #[test]
    fn the_role_picks_the_code_and_clearing_ones_own_keeps_the_hosts() {
        let (mut s, guest) = room();
        let mut r = InRoom::new(PARTY, JOINED, HOST, &s);
        r.set_join(Some(CODE.into()));
        assert_eq!(secret(true, &r).as_deref(), Some(CODE));
        // It gives the room away and hears the new host's code before it drops its own.
        transfer(&mut s, guest).unwrap();
        r.follow(HOST, &s);
        assert_eq!(secret(true, &r), None);
        r.set_host_join(Some(HOSTS_CODE.into()));
        assert_eq!(secret(true, &r).as_deref(), Some(HOSTS_CODE));
        assert!(r.set_join(None));
        assert_eq!(secret(true, &r).as_deref(), Some(HOSTS_CODE));
        // It hosts again: the host's code is not its to show.
        transfer(&mut s, HOST).unwrap();
        r.follow(HOST, &s);
        assert_eq!(secret(true, &r), None);
        r.set_join(Some(CODE.into()));
        assert_eq!(secret(true, &r).as_deref(), Some(CODE));
    }

    fn assert_button_alone(v: &serde_json::Value) {
        assert_eq!(v["buttons"][0]["label"], BUTTON_LABEL);
        assert!(v.get("secrets").is_none(), "{v}");
    }

    #[test]
    fn a_guest_whose_host_shares_no_code_shows_the_button() {
        let (_, guest) = room();
        assert_button_alone(&shown(guest, true, Some(CODE)));
    }

    #[test]
    fn a_host_with_join_off_shows_the_button() {
        assert_button_alone(&shown(HOST, false, Some(CODE)));
    }

    #[test]
    fn a_host_with_join_on_and_no_code_yet_shows_the_button() {
        assert_button_alone(&shown(HOST, true, None));
    }

    #[test]
    fn a_host_with_a_join_code_shows_the_secret_and_no_button() {
        let v = shown(HOST, true, Some(CODE));
        assert_eq!(v["secrets"]["join"], CODE);
        assert!(v.get("buttons").is_none(), "{v}");
    }

    #[test]
    fn the_button_opens_the_join_page_with_no_invite_on_it() {
        let (_, guest) = room();
        let url = shown(guest, false, None)["buttons"][0]["url"].clone();
        assert_eq!(url, "https://audiomosh.party/join/");
    }
}
