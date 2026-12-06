//! The host's invites: the settings for new links, links to the clipboard, what the invite panel
//! and the knock cards show, and the devices the host admitted by hand.
//!
//! A link never reaches the webview. Rust makes it and writes it to the clipboard, and the UI
//! gets only metadata: ids, labels, times, counts and device fingerprints.

use mosh_core::ids::PeerId;
use mosh_core::invite::InvitePolicy;
use mosh_engine::{GateView, RoomTicket};
use serde::{Deserialize, Serialize};

use crate::commands::Res;

/// The expiry choices for new links, in minutes. `None` lasts until the room closes.
pub const EXPIRY_CHOICES_MIN: [u32; 3] = [15, 60, 480];
/// A knock flashes the window at most this often.
pub const ATTENTION_GAP_MS: u64 = 30_000;

/// The invite panel's settings for new links. The UI keeps them for the room, and each new
/// room starts from the defaults, approval on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSettings {
    pub expires_min: Option<u32>,
    pub approval: bool,
    pub one_person: bool,
    /// Empty for none.
    pub label: String,
}

impl LinkSettings {
    /// The core's policy and label, or a sentence saying what is wrong.
    pub fn policy(&self) -> Res<(InvitePolicy, Option<String>)> {
        Ok((InvitePolicy::OPEN, None))
    }
}

/// What goes on the clipboard: the page link, or for Discord a masked link that shows words.
pub fn link_text(ticket: &RoomTicket, dev: bool, discord: bool) -> String {
    let _ = (ticket, dev, discord);
    String::new()
}

/// A live invite, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteUi {
    pub id: u32,
    pub label: Option<String>,
    pub created_ms: u64,
    pub expires_ms: Option<u64>,
    pub one_person: bool,
    pub uses: u16,
    pub approval: bool,
}

/// A guest waiting at the door, as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnockUi {
    pub id: u32,
    pub name: String,
    /// The guest's device fingerprint, which its waiting screen shows too.
    pub device: String,
    pub invite: u32,
    pub invite_label: Option<String>,
    pub invite_created_ms: u64,
    pub deadline_ms: u64,
    pub kicked_before: bool,
    /// Another guest or a member has the same name.
    pub same_name: bool,
}

/// What the host's UI shows of its door.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateUi {
    pub invites: Vec<InviteUi>,
    pub knocks: Vec<KnockUi>,
    /// How many devices skip the knock through a live link.
    pub known: usize,
}

/// The gate as the UI shows it. `members` are the names in the room.
pub fn gate_ui(view: &GateView, members: &[&str]) -> GateUi {
    let _ = (view, members);
    GateUi::default()
}

/// The known devices in a saved file. A file that does not parse holds none, and an entry that
/// is not a key is skipped.
pub fn parse_known(text: &str) -> Vec<PeerId> {
    let _ = text;
    Vec::new()
}

pub fn known_json(devices: &[PeerId]) -> String {
    let _ = devices;
    String::new()
}

/// Decides when the gate's known devices go to the file. Until the gate has taken the saved list,
/// its view holds none, and saving that would forget them all.
pub struct KnownSaver {
    primed: bool,
    last: Vec<PeerId>,
}

impl KnownSaver {
    pub fn new(loaded: &[PeerId]) -> Self {
        KnownSaver {
            primed: true,
            last: loaded.to_vec(),
        }
    }

    /// What to save, given the gate's known devices now.
    pub fn next(&mut self, known: &[PeerId]) -> Option<Vec<PeerId>> {
        let _ = (known, self.primed, &self.last);
        None
    }
}

/// Decides when a knock flashes the window.
#[derive(Default)]
pub struct Attention {
    seen: Vec<u32>,
    last_ms: Option<u64>,
}

impl Attention {
    /// Whether to flash now, given the ids of the knocks waiting.
    pub fn knocks(&mut self, ids: &[u32], now_ms: u64) -> bool {
        let _ = (ids, now_ms, &self.seen, self.last_ms);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::invite::{InviteId, InviteInfo, InviteStatus, InviteToken, Knock, KnockId};
    use mosh_engine::SecretKey;

    fn settings(expires_min: Option<u32>, label: &str) -> LinkSettings {
        LinkSettings {
            expires_min,
            approval: true,
            one_person: false,
            label: label.into(),
        }
    }

    #[test]
    fn link_settings_become_the_policy_or_say_what_is_wrong() {
        let (p, label) = settings(Some(60), "").policy().unwrap();
        assert_eq!(p.ttl_ms, Some(3_600_000));
        assert_eq!(p.max_uses, None);
        assert!(p.approval);
        assert_eq!(label, None);
        let one = LinkSettings {
            one_person: true,
            approval: false,
            ..settings(None, "  Ada's link ")
        };
        let (p, label) = one.policy().unwrap();
        assert_eq!((p.ttl_ms, p.max_uses, p.approval), (None, Some(1), false));
        assert_eq!(label.as_deref(), Some("Ada's link"));
        for m in EXPIRY_CHOICES_MIN {
            assert!(settings(Some(m), "").policy().is_ok());
        }
        assert!(settings(Some(7), "").policy().is_err(), "not a choice");
        assert!(settings(Some(0), "").policy().is_err());
        assert!(settings(None, &"x".repeat(41)).policy().is_err());
        assert!(settings(None, &"x".repeat(40)).policy().is_ok());
        assert!(settings(None, "a\nb").policy().is_err());
    }

    fn ticket() -> RoomTicket {
        RoomTicket {
            addr: SecretKey::from_bytes(&[7; 32]).public().into(),
            invite: InviteToken([9; 16]),
        }
    }

    #[test]
    fn a_link_is_the_page_and_discord_gets_it_masked() {
        let t = ticket();
        assert_eq!(link_text(&t, false, false), t.page_link(false));
        assert_eq!(link_text(&t, true, false), t.page_link(true));
        assert_eq!(
            link_text(&t, false, true),
            format!("[Join my AudioMosh room](<{}>)", t.page_link(false))
        );
    }

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }

    fn invite(id: u32, label: Option<&str>, status: InviteStatus, approval: bool) -> InviteInfo {
        InviteInfo {
            id: InviteId(id),
            label: label.map(Into::into),
            created_ms: 1_000 * id as u64,
            expires_ms: Some(10_000_000),
            max_uses: (id == 2).then_some(1),
            uses: 0,
            approval,
            status,
        }
    }

    fn knock(id: u32, name: &str, invite: u32, kicked: bool) -> Knock {
        Knock {
            id: KnockId(id),
            peer: peer(id as u8),
            name: name.into(),
            invite: InviteId(invite),
            since_ms: 0,
            deadline_ms: 120_000,
            kicked_before: kicked,
        }
    }

    #[test]
    fn the_panel_lists_live_links_and_cards_say_who_knocks_through_which() {
        let view = GateView {
            invites: vec![
                invite(1, Some("Ada's link"), InviteStatus::Expired, true),
                invite(2, None, InviteStatus::Live, false),
                invite(3, Some("Raid"), InviteStatus::Live, true),
                invite(4, None, InviteStatus::Revoked, true),
            ],
            knocks: vec![
                knock(5, "Ada", 1, false),
                knock(6, "ada", 3, true),
                knock(7, "Cy", 3, false),
                knock(8, "Host", 3, false),
            ],
            known: vec![peer(1), peer(2)],
        };
        let ui = gate_ui(&view, &["Host", "Bo"]);
        let ids: Vec<_> = ui.invites.iter().map(|i| i.id).collect();
        assert_eq!(ids, [2, 3], "only live links");
        assert!(ui.invites[0].one_person);
        assert!(!ui.invites[0].approval);
        assert_eq!(ui.known, 2);
        let k = &ui.knocks;
        assert_eq!(k.len(), 4);
        // A knock through a link that expired since stays, and says which link it was.
        assert_eq!(k[0].invite_label.as_deref(), Some("Ada's link"));
        assert_eq!(k[0].invite_created_ms, 1_000);
        assert_eq!(k[0].device, mosh_core::invite::fingerprint(&peer(5)));
        assert!(k[0].same_name && k[1].same_name, "Ada and ada");
        assert!(k[1].kicked_before);
        assert!(!k[2].same_name);
        assert!(k[3].same_name, "the name of someone in the room");
    }

    #[test]
    fn known_devices_round_trip_and_junk_is_skipped() {
        let devices = vec![peer(1), peer(200)];
        assert_eq!(parse_known(&known_json(&devices)), devices);
        assert_eq!(parse_known(&known_json(&[])), Vec::<PeerId>::new());
        assert_eq!(parse_known("not json"), Vec::<PeerId>::new());
        let hex = "ab".repeat(32);
        let mixed = format!(r#"{{"devices":["{hex}","short","{}",7]}}"#, "zz".repeat(32));
        assert_eq!(parse_known(&mixed), vec![PeerId([0xab; 32])]);
        // At most 256, the newest kept.
        let many: Vec<PeerId> = (0..300u32)
            .map(|i| {
                let mut k = [0u8; 32];
                k[..4].copy_from_slice(&i.to_le_bytes());
                PeerId(k)
            })
            .collect();
        let kept = parse_known(&known_json(&many));
        assert_eq!(kept.len(), 256);
        assert_eq!(kept.last(), many.last());
    }

    #[test]
    fn known_devices_are_saved_only_once_the_gate_holds_the_saved_list() {
        let loaded = vec![peer(1), peer(2)];
        let mut s = KnownSaver::new(&loaded);
        assert_eq!(s.next(&[]), None, "the gate has not taken the list yet");
        assert_eq!(s.next(&loaded), None, "nothing new");
        let more = vec![peer(1), peer(2), peer(3)];
        assert_eq!(s.next(&more), Some(more.clone()), "an admit");
        assert_eq!(s.next(&more), None);
        assert_eq!(s.next(&[]), Some(vec![]), "a kick of every known device");
        let mut fresh = KnownSaver::new(&[]);
        assert_eq!(fresh.next(&[]), None);
        assert_eq!(fresh.next(&[peer(4)]), Some(vec![peer(4)]));
    }

    #[test]
    fn a_new_knock_flashes_the_window_at_most_every_30_seconds() {
        let mut a = Attention::default();
        assert!(!a.knocks(&[], 0));
        assert!(a.knocks(&[1], 1_000));
        assert!(!a.knocks(&[1], 2_000), "the same knock");
        assert!(!a.knocks(&[1, 2], 3_000), "too soon");
        assert!(!a.knocks(&[2], 40_000), "nothing new since");
        assert!(a.knocks(&[2, 3], 40_000));
    }
}
