//! The host's invites: the settings for new links, links to the clipboard, what the invite panel
//! and the knock cards show, and the devices the host admitted by hand.
//!
//! A link never reaches the webview. Rust makes it and writes it to the clipboard, and the UI
//! gets only metadata: ids, labels, times, counts and device fingerprints.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mosh_core::ids::PeerId;
use mosh_core::invite::{
    InviteId, InvitePolicy, InviteStatus, KnockId, MAX_DEVICES, MAX_LABEL_CHARS, fingerprint,
};
use mosh_core::wire::same_name;
use mosh_engine::{GateView, Room, RoomTicket, Session};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, UserAttentionType};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::commands::{AppState, Res, current_session};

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
        let ttl_ms = match self.expires_min {
            None => None,
            Some(m) if EXPIRY_CHOICES_MIN.contains(&m) => Some(u64::from(m) * 60_000),
            Some(_) => {
                return Err("Pick 15 minutes, 1 hour, 8 hours or until the room closes.".into());
            }
        };
        let label = self.label.trim();
        if label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
            return Err(format!(
                "A label is at most {MAX_LABEL_CHARS} characters, with no control characters."
            ));
        }
        let policy = InvitePolicy {
            ttl_ms,
            max_uses: self.one_person.then_some(1),
            approval: self.approval,
        };
        Ok((policy, (!label.is_empty()).then(|| label.to_owned())))
    }
}

/// What goes on the clipboard: the page link, or for Discord a masked link that shows words.
pub fn link_text(ticket: &RoomTicket, dev: bool, discord: bool) -> String {
    let link = ticket.page_link(dev);
    match discord {
        // The angle brackets stop Discord from showing a preview of the page.
        true => format!("[Join my AudioMosh room](<{link}>)"),
        false => link,
    }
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
    let invites = view
        .invites
        .iter()
        .filter(|i| i.status == InviteStatus::Live)
        .map(|i| InviteUi {
            id: i.id.0,
            label: i.label.clone(),
            created_ms: i.created_ms,
            expires_ms: i.expires_ms,
            one_person: i.max_uses == Some(1),
            uses: i.uses,
            approval: i.approval,
        })
        .collect();
    let knocks = view
        .knocks
        .iter()
        .map(|k| {
            let link = view.invites.iter().find(|i| i.id == k.invite);
            let others = view.knocks.iter().filter(|o| o.id != k.id);
            KnockUi {
                id: k.id.0,
                name: k.name.clone(),
                device: fingerprint(&k.peer),
                invite: k.invite.0,
                invite_label: link.and_then(|i| i.label.clone()),
                invite_created_ms: link.map_or(0, |i| i.created_ms),
                deadline_ms: k.deadline_ms,
                kicked_before: k.kicked_before,
                same_name: others
                    .map(|o| o.name.as_str())
                    .chain(members.iter().copied())
                    .any(|n| same_name(n, &k.name)),
            }
        })
        .collect();
    GateUi {
        invites,
        knocks,
        known: view.known.len(),
    }
}

/// The known devices in a saved file. A file that does not parse holds none, and an entry that
/// is not a key is skipped.
pub fn parse_known(text: &str) -> Vec<PeerId> {
    #[derive(Deserialize)]
    struct File {
        devices: Vec<serde_json::Value>,
    }
    let Ok(file) = serde_json::from_str::<File>(text) else {
        return Vec::new();
    };
    let mut devices: Vec<PeerId> = file
        .devices
        .iter()
        .filter_map(|d| peer_from_hex(d.as_str()?))
        .collect();
    let extra = devices.len().saturating_sub(MAX_DEVICES);
    devices.drain(..extra);
    devices
}

fn peer_from_hex(s: &str) -> Option<PeerId> {
    if s.len() != 64 {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(PeerId(key))
}

/// The file the known devices are saved in: full keys, oldest first. No names: the panel shows
/// only how many there are.
pub fn known_json(devices: &[PeerId]) -> String {
    let hex: Vec<String> = devices
        .iter()
        .map(|p| p.0.iter().map(|b| format!("{b:02x}")).collect())
        .collect();
    serde_json::json!({ "devices": hex }).to_string()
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
            primed: loaded.is_empty(),
            last: loaded.to_vec(),
        }
    }

    /// What to save, given the gate's known devices now. Before any invite exists nothing can
    /// change the gate's list, so its first non-empty list is the saved one.
    pub fn next(&mut self, known: &[PeerId]) -> Option<Vec<PeerId>> {
        if !self.primed {
            if known.is_empty() {
                return None;
            }
            self.primed = true;
        }
        if known == self.last.as_slice() {
            return None;
        }
        self.last = known.to_vec();
        Some(self.last.clone())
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
        let new = ids.iter().any(|id| !self.seen.contains(id));
        self.seen = ids.to_vec();
        let due = self
            .last_ms
            .is_none_or(|t| now_ms.saturating_sub(t) >= ATTENTION_GAP_MS);
        if new && due {
            self.last_ms = Some(now_ms);
        }
        new && due
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `known.json` in the config folder, or `<MOSH_IDENTITY>.known.json` beside a test identity.
fn known_path(app: &AppHandle) -> Option<PathBuf> {
    if let Some(mut p) = std::env::var_os("MOSH_IDENTITY").filter(|p| !p.is_empty()) {
        p.push(".known.json");
        return Some(p.into());
    }
    app.path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("known.json"))
}

fn load_known(path: &Path) -> Vec<PeerId> {
    std::fs::read_to_string(path).map_or_else(|_| Vec::new(), |t| parse_known(&t))
}

/// Writes through a temporary file and a rename, so a crash never leaves half a list.
fn save_known(path: &Path, devices: &[PeerId]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, known_json(devices))?;
    std::fs::rename(&tmp, path)
}

/// Sends the UI the gate whenever it or the members change, while this member hosts, and an
/// empty one otherwise. When this member starts hosting, in a new room or after a host change,
/// it hands the gate the saved known devices, then saves the list as Admit and kick change it.
/// A new knock flashes the window.
pub async fn follow(app: AppHandle, session: Arc<Session>) {
    let room = session.room();
    let mut gate = room.gate_watch();
    let mut state = room.state();
    let path = known_path(&app);
    let mut hosting = false;
    let mut saver = KnownSaver::new(&[]);
    let mut attention = Attention::default();
    // A hand-off snapshot can name this member host a moment before it can take commands.
    let mut unsent: Option<Vec<PeerId>> = None;
    let mut last: Option<GateUi> = None;
    loop {
        let host_now = room.is_host();
        if host_now && !hosting {
            let loaded = path.as_deref().map(load_known).unwrap_or_default();
            saver = KnownSaver::new(&loaded);
            attention = Attention::default();
            unsent = Some(loaded);
        }
        if !host_now {
            unsent = None;
        }
        hosting = host_now;
        if let Some(devices) = &unsent
            && room.set_known(devices.clone()).is_ok()
        {
            unsent = None;
        }
        let ui = match hosting {
            true => {
                let view = gate.borrow_and_update().clone();
                if let (Some(save), Some(p)) = (saver.next(&view.known), path.as_deref()) {
                    let _ = save_known(p, &save);
                }
                let ids: Vec<u32> = view.knocks.iter().map(|k| k.id.0).collect();
                if attention.knocks(&ids, now_ms())
                    && let Some(w) = app.get_webview_window("main")
                {
                    let _ = w.request_user_attention(Some(UserAttentionType::Informational));
                }
                let s = state.borrow_and_update();
                let names: Vec<&str> = s.members.values().map(|m| m.name.as_str()).collect();
                gate_ui(&view, &names)
            }
            false => GateUi::default(),
        };
        if last.as_ref() != Some(&ui) {
            let _ = app.emit("invites://gate", &ui);
            last = Some(ui);
        }
        tokio::select! {
            r = gate.changed() => if r.is_err() { return },
            r = state.changed() => if r.is_err() { return },
            () = tokio::time::sleep(Duration::from_millis(100)), if unsent.is_some() => {}
        }
    }
}

/// What the toast says once a link is on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopiedView {
    pub id: u32,
    pub expires_ms: Option<u64>,
    pub approval: bool,
    pub one_person: bool,
    pub discord: bool,
}

/// The room, if this member hosts it.
async fn hosted(state: &AppState) -> Res<Arc<Session>> {
    let session = current_session(state).await?;
    if !session.room().is_host() {
        return Err("Only the host can do that.".into());
    }
    Ok(session)
}

/// Puts `ticket`'s link on the clipboard and says what it was.
async fn copy(
    app: &AppHandle,
    room: &Room,
    id: InviteId,
    ticket: &RoomTicket,
    discord: bool,
) -> Res<CopiedView> {
    let text = link_text(ticket, crate::invite_link::is_dev(app), discord);
    app.clipboard()
        .write_text(text)
        .map_err(|_| "Could not copy the link to the clipboard.".to_string())?;
    // The host replies before it publishes the gate, so the new invite may be a moment behind.
    let mut gate = room.gate_watch();
    let info = tokio::time::timeout(
        Duration::from_secs(2),
        gate.wait_for(|g| g.invites.iter().any(|i| i.id == id)),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(|g| g.invites.iter().find(|i| i.id == id).cloned())
    .ok_or("The link was copied, but the room did not list it.")?;
    Ok(CopiedView {
        id: id.0,
        expires_ms: info.expires_ms,
        approval: info.approval,
        one_person: info.max_uses == Some(1),
        discord,
    })
}

/// **Copy invite link**: the newest live link with these settings that has a quarter of its
/// life left, else a new one. `fresh` always makes a new one, as every one-person link is.
#[tauri::command]
pub async fn copy_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: LinkSettings,
    fresh: bool,
    discord: bool,
) -> Res<CopiedView> {
    let (policy, label) = settings.policy()?;
    let session = hosted(&state).await?;
    let room = session.room();
    let made = match fresh {
        true => room.invite(policy, label).await,
        false => room.copy_link(policy, label).await,
    };
    let (id, ticket) = made.map_err(|e| format!("{e:#}"))?;
    copy(&app, room, id, &ticket, discord).await
}

/// **Copy** on a live link in the panel: the same invite, with the host's current address.
#[tauri::command]
pub async fn copy_invite_again(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u32,
    discord: bool,
) -> Res<CopiedView> {
    let session = hosted(&state).await?;
    let room = session.room();
    let ticket = room
        .invite_link(InviteId(id))
        .await
        .map_err(|e| format!("{e:#}"))?
        .ok_or("That link no longer works.")?;
    copy(&app, room, InviteId(id), &ticket, discord).await
}

/// **Turn off**: the link admits nobody new, and its knocks are turned away.
#[tauri::command]
pub async fn revoke_invite(state: State<'_, AppState>, id: u32) -> Res<()> {
    hosted(&state)
        .await?
        .room()
        .revoke_invite(InviteId(id))
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn revoke_all_invites(state: State<'_, AppState>) -> Res<()> {
    hosted(&state)
        .await?
        .room()
        .revoke_all_invites()
        .map_err(|e| format!("{e:#}"))
}

/// The **Ask me** switch on a link already sent.
#[tauri::command]
pub async fn set_invite_approval(state: State<'_, AppState>, id: u32, approval: bool) -> Res<()> {
    let session = hosted(&state).await?;
    session
        .room()
        .set_invite_approval(InviteId(id), approval)
        .map_err(|e| format!("{e:#}"))
}

/// **Admit** on a card. The id names that knock, so a replaced knock is never let in by it.
#[tauri::command]
pub async fn admit_knock(state: State<'_, AppState>, id: u32) -> Res<()> {
    hosted(&state)
        .await?
        .room()
        .admit(KnockId(id))
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn deny_knock(state: State<'_, AppState>, id: u32) -> Res<()> {
    hosted(&state)
        .await?
        .room()
        .deny(KnockId(id))
        .map_err(|e| format!("{e:#}"))
}

/// **Forget all** known devices: in the file, and in the room this member hosts.
#[tauri::command]
pub async fn forget_known(app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    if let Some(p) = known_path(&app) {
        save_known(&p, &[]).map_err(|_| "Could not forget the devices.".to_string())?;
    }
    if let Ok(session) = hosted(&state).await {
        session
            .room()
            .set_known(Vec::new())
            .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

/// The gate now, for a page that reloaded.
#[tauri::command]
pub async fn invite_gate(state: State<'_, AppState>) -> Res<GateUi> {
    let Ok(session) = hosted(&state).await else {
        return Ok(GateUi::default());
    };
    let room = session.room();
    let view = room.gate_watch().borrow().clone();
    let s = room.state();
    let s = s.borrow();
    let names: Vec<&str> = s.members.values().map(|m| m.name.as_str()).collect();
    Ok(gate_ui(&view, &names))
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
