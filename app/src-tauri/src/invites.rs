//! The host's invites: the settings for new links, links to the clipboard, what the invite panel
//! and the knock cards show, and the devices the host admitted by hand.
//!
//! A link never reaches the webview. Rust makes it and writes it to the clipboard, and the UI
//! gets only metadata: ids, labels, times, counts and device fingerprints.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mosh_core::friends::Friends;
use mosh_core::ids::PeerId;
use mosh_core::invite::{
    InviteId, InvitePolicy, InviteStatus, KnockId, MAX_DEVICES, MAX_LABEL_CHARS, Via, fingerprint,
};
use mosh_core::wire::same_name;
use mosh_engine::{GateView, Room, RoomTicket, Session, parse_invite};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, UserAttentionType};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tokio::sync::watch;

use crate::commands::{AppState, Res, current_session};
use crate::member_invite;
use crate::presence::offer::{DISCORD_LABEL, is_label, labelled};
use crate::recent::now_ms;

/// The expiry choices for new links, in minutes. `None` lasts until the room closes.
pub const EXPIRY_CHOICES_MIN: [u32; 3] = [15, 60, 480];
/// A knock flashes the window at most this often, and so does a friend's invite.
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
        if is_label(label, DISCORD_LABEL) {
            return Err(
                "The label Discord is kept for Discord's Ask to Join. Pick another.".into(),
            );
        }
        if is_label(label, member_invite::LABEL) {
            return Err(
                "The label Member invite is kept for your members' friends. Pick another.".into(),
            );
        }
        let policy = InvitePolicy {
            ttl_ms,
            max_uses: self.one_person.then_some(1),
            approval: self.approval,
            always_ask: false,
            shared_knocks: false,
        };
        Ok((policy, (!label.is_empty()).then(|| label.to_owned())))
    }
}

/// Refuses `what` on the invite `id` if the app keeps it for itself, the one Discord shows or
/// the members' one: both always ask the host first, and their codes are not links.
pub fn not_kept(view: &GateView, id: u32, what: &str) -> Res<()> {
    let Some(invite) = view.invites.iter().find(|i| i.id.0 == id) else {
        return Ok(());
    };
    let (whose, setting) = if labelled(invite, DISCORD_LABEL) {
        ("Discord's invite", "Let Discord friends ask to join")
    } else if member_invite::is_member_invite(invite) {
        ("The member invite", "Members' friends can ask to join")
    } else {
        return Ok(());
    };
    Err(format!(
        "{whose} can't {what}. Turn off \"{setting}\" instead."
    ))
}

/// What goes on the clipboard: the page link, or for Discord a masked link that shows words.
pub fn link_text(ticket: &RoomTicket, discord: bool) -> String {
    let link = ticket.page_link(false);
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
    /// `None` for a Discord friend of the host who asked from their lobby, through no link.
    pub invite: Option<u32>,
    /// That friend's name on this host's own friends list: the account their pass proved, so
    /// not a name the guest chose. `None` for a knock through a link.
    pub friend: Option<String>,
    pub invite_label: Option<String>,
    /// `None` only if the link's record is gone, which the gate avoids while a knock waits on it.
    pub invite_created_ms: Option<u64>,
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
    /// How many people could not ask because too many wait, at most `MAX_CROWDED_OUT`, which
    /// stands for that many or more. A count alone: nothing such a person sent reaches the page.
    pub crowded_out: u8,
    /// How many devices skip the knock through a live link.
    pub known: usize,
}

/// The gate as the UI shows it. `members` are the names in the room, and `friends` is the
/// host's own friends list, which names a friend who knocks.
pub fn gate_ui(view: &GateView, members: &[&str], friends: Option<&Friends>) -> GateUi {
    let invites = view
        .invites
        .iter()
        .filter(|i| {
            i.status == InviteStatus::Live
                && !labelled(i, DISCORD_LABEL)
                && !member_invite::is_member_invite(i)
        })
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
            let link = view.invites.iter().find(|i| Some(i.id) == k.via.invite());
            let others = view.knocks.iter().filter(|o| o.id != k.id);
            KnockUi {
                id: k.id.0,
                name: k.name.clone(),
                device: fingerprint(&k.peer),
                invite: k.via.invite().map(|id| id.0),
                friend: match k.via {
                    Via::Friend(account) => Some(crate::friends::name_of(
                        friends.and_then(|list| list.get(account)),
                    )),
                    Via::Invite(_) => None,
                },
                invite_label: link.and_then(|i| i.label.clone()),
                invite_created_ms: link.map(|i| i.created_ms),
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
        crowded_out: view.crowded_out,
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
    // A device listed twice keeps its newest place, as the gate keeps it.
    let mut seen = std::collections::HashSet::new();
    let mut devices: Vec<PeerId> = file
        .devices
        .iter()
        .rev()
        .filter_map(|d| peer_from_hex(d.as_str()?))
        .filter(|p| seen.insert(*p))
        .take(MAX_DEVICES)
        .collect();
    devices.reverse();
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

/// Keeps the known-devices file in step with the gate while this member hosts. The follower
/// hands the gate a list (the saved one when hosting starts, an empty one after **Forget all**)
/// and saves nothing until the gate took it. From then on it saves each change. A write that
/// fails is tried again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownSync {
    /// A list for the gate that it has not taken yet.
    hand: Option<Vec<PeerId>>,
    /// The gate's list in the last view a live host published since it took the list handed.
    shown: Option<Vec<PeerId>>,
    /// What the file holds, as far as this host knows. `None` when it must be written again.
    saved: Option<Vec<PeerId>>,
}

impl KnownSync {
    /// Hosting starts, with `loaded` from the file.
    pub fn start(loaded: Vec<PeerId>) -> Self {
        KnownSync {
            hand: Some(loaded.clone()),
            shown: None,
            saved: Some(loaded),
        }
    }

    /// **Forget all**: the gate gets an empty list, then the file is written again. It wins over
    /// a list the gate has not taken yet.
    pub fn forget(&mut self) {
        self.hand = Some(Vec::new());
        self.shown = None;
        self.saved = None;
    }

    /// The list for the gate, while it has not taken one.
    pub fn to_hand(&self) -> Option<Vec<PeerId>> {
        self.hand.clone()
    }

    /// The gate took the list. What it showed before no longer counts.
    pub fn handed(&mut self) {
        self.hand = None;
        self.shown = None;
    }

    /// Notes the gate's list from `view`. A view no live host published, such as the empty one
    /// left when hosting ends, says nothing about the list.
    pub fn saw(&mut self, view: &GateView) {
        if view.hosting && self.hand.is_none() {
            self.shown = Some(view.known.clone());
        }
    }

    /// What to write: the list the gate last showed, when the file does not hold it. Nothing
    /// while the gate has not taken the list handed to it.
    pub fn to_save(&self) -> Option<Vec<PeerId>> {
        if self.hand.is_some() {
            return None;
        }
        let shown = self.shown.as_ref()?;
        (self.saved.as_ref() != Some(shown)).then(|| shown.clone())
    }

    /// The write of `devices` worked or failed. A failed one is tried again.
    pub fn wrote(&mut self, devices: Vec<PeerId>, ok: bool) {
        self.saved = ok.then_some(devices);
    }

    /// How long until the follower should look again with no change from the room: soon while
    /// the gate has not taken a list (a member that just took over cannot command yet), and
    /// after `retry` while a write is owed.
    pub fn wake(&self, retry: Duration) -> Option<Duration> {
        if self.hand.is_some() {
            Some(Duration::from_millis(100))
        } else if self.to_save().is_some() {
            Some(retry)
        } else {
            None
        }
    }
}

/// Decides when something new, a knock or a friend's invite, flashes the window.
#[derive(Default)]
pub struct Attention<K> {
    seen: Vec<K>,
    last_ms: Option<u64>,
}

impl<K: Clone + PartialEq> Attention<K> {
    /// Whether to flash now, given the ids of all that waits.
    pub fn news(&mut self, ids: &[K], now_ms: u64) -> bool {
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

/// The known devices' file. Older builds read it only under this name.
const KNOWN_FILE: &str = "known.json";

/// `known.json` in the config folder, or `<MOSH_IDENTITY>.known.json` beside a test identity.
fn known_path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(app.path().app_config_dir(), KNOWN_FILE)
}

fn load_known(path: &Path) -> Vec<PeerId> {
    std::fs::read_to_string(path).map_or_else(|_| Vec::new(), |t| parse_known(&t))
}

/// Writes so that a crash never leaves half a list. One write at a time, so **Forget all** and a
/// follower never share the temporary file.
fn save_known(path: &Path, devices: &[PeerId]) -> std::io::Result<()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::files::write_atomic(path, known_json(devices).as_bytes())
}

/// How long a follower waits to write the known-devices file again after a write failed.
const SAVE_RETRY: Duration = Duration::from_secs(5);

/// **Forget all** tells every room's follower through this, so a follower that has not yet
/// handed the gate its saved list hands it an empty one instead.
#[derive(Default)]
pub struct ForgetKnown(watch::Sender<u64>);

/// What a follower touches besides the room: the known-devices file, the window and the page.
trait Outside {
    fn load(&self) -> Vec<PeerId>;
    fn save(&self, devices: Vec<PeerId>) -> impl Future<Output = std::io::Result<()>> + Send;
    fn attention(&self);
    fn show(&self, ui: &GateUi);
    /// The host's Discord friends, which name a friend who knocks.
    fn friends(&self) -> Option<Friends> {
        None
    }
}

struct AppOutside {
    app: AppHandle,
    path: Option<PathBuf>,
}

impl Outside for AppOutside {
    fn load(&self) -> Vec<PeerId> {
        self.path.as_deref().map(load_known).unwrap_or_default()
    }

    /// The write blocks on the disk, so it runs off the async threads.
    async fn save(&self, devices: Vec<PeerId>) -> std::io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        tauri::async_runtime::spawn_blocking(move || save_known(&path, &devices))
            .await
            .map_err(std::io::Error::other)?
    }

    fn attention(&self) {
        if let Some(w) = self.app.get_webview_window("main") {
            let _ = w.request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    fn show(&self, ui: &GateUi) {
        let _ = self.app.emit("invites://gate", ui);
    }

    fn friends(&self) -> Option<Friends> {
        friends_of(&self.app)
    }
}

fn friends_of(app: &AppHandle) -> Option<Friends> {
    app.try_state::<crate::discord::DiscordStore>()?.friends()
}

/// Sends the UI the gate whenever it or the members change, while this member hosts, and an
/// empty one otherwise. When this member starts hosting, in a new room or after a host change,
/// it hands the gate the saved known devices, then saves the list as Admit, kick and **Forget
/// all** change it. A new knock flashes the window.
pub async fn follow(app: AppHandle, session: Arc<Session>) {
    let forget = app.state::<ForgetKnown>().0.subscribe();
    let out = AppOutside {
        path: known_path(&app),
        app,
    };
    follow_room(session.room(), &out, forget, SAVE_RETRY).await;
}

/// Writes the known devices if `known` says a write is owed, and notes whether it worked.
async fn save_owed(known: &mut KnownSync, out: &impl Outside) {
    let Some(save) = known.to_save() else {
        return;
    };
    let ok = out.save(save.clone()).await;
    if let Err(e) = &ok {
        eprintln!("known devices: could not save ({:?})", e.kind());
    }
    known.wrote(save, ok.is_ok());
}

async fn follow_room(
    room: &Room,
    out: &impl Outside,
    mut forget: watch::Receiver<u64>,
    retry: Duration,
) {
    let mut gate = room.gate_watch();
    let mut state = room.state();
    let mut known: Option<KnownSync> = None;
    let mut attention = Attention::default();
    let mut last: Option<GateUi> = None;
    forget.borrow_and_update();
    loop {
        match (room.is_host(), known.as_mut()) {
            (true, None) => {
                known = Some(KnownSync::start(out.load()));
                attention = Attention::default();
            }
            (false, Some(k)) => {
                // A write still owed gets one last try with the list a live host last showed.
                save_owed(k, out).await;
                known = None;
            }
            _ => {}
        }
        if let Some(k) = known.as_mut()
            && let Some(list) = k.to_hand()
            && room.set_known(list).await.is_ok()
        {
            k.handed();
        }
        let ui = match known.as_mut() {
            Some(k) => {
                let view = gate.borrow_and_update().clone();
                k.saw(&view);
                save_owed(k, out).await;
                let ids: Vec<u32> = view.knocks.iter().map(|k| k.id.0).collect();
                if attention.news(&ids, now_ms()) {
                    out.attention();
                }
                let s = state.borrow_and_update();
                let names: Vec<&str> = s.members.values().map(|m| m.name.as_str()).collect();
                gate_ui(&view, &names, out.friends().as_ref())
            }
            None => GateUi::default(),
        };
        if last.as_ref() != Some(&ui) {
            out.show(&ui);
            last = Some(ui);
        }
        let wake = known.as_ref().and_then(|k| k.wake(retry));
        let closed = tokio::select! {
            r = gate.changed() => r.is_err(),
            r = state.changed() => r.is_err(),
            r = forget.changed() => {
                if let (Ok(()), Some(k)) = (&r, known.as_mut()) {
                    k.forget();
                }
                r.is_err()
            }
            () = tokio::time::sleep(wake.unwrap_or_default()), if wake.is_some() => false,
        };
        if closed {
            // The room closed: a write still owed gets one last try.
            if let Some(k) = known.as_mut() {
                save_owed(k, out).await;
            }
            return;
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
    let text = link_text(ticket, discord);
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
    not_kept(&room.gate_watch().borrow(), id, "be copied")?;
    let ticket = room
        .invite_link(InviteId(id))
        .await
        .map_err(|e| format!("{e:#}"))?
        .ok_or("That link no longer works.")?;
    copy(&app, room, InviteId(id), &ticket, discord).await
}

/// What a member's **Copy link** puts on the clipboard: the page link of the code its host keeps
/// for members' friends, which makes whoever uses it knock, the host's own friend aside.
fn member_link(room: &Room) -> Res<String> {
    const OFF: &str = "The host has not let members invite friends.";
    let code = room.member_invite().borrow().clone().ok_or(OFF)?;
    let ticket = parse_invite(code.as_str()).map_err(|_| OFF)?;
    Ok(link_text(&ticket, false))
}

/// **Copy link** on a member's invite friends modal. The link goes to the clipboard alone, never
/// to the page or a log.
#[tauri::command]
pub async fn copy_member_link(app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    let session = current_session(&state).await?;
    let link = member_link(session.room())?;
    app.clipboard()
        .write_text(link)
        .map_err(|_| "Could not copy the link to the clipboard.".to_string())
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
    not_kept(
        &session.room().gate_watch().borrow(),
        id,
        "skip your approval",
    )?;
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

/// **Forget all** known devices: in the room this member hosts, whose follower empties the gate
/// and then the file, and in the file now, for the next room.
#[tauri::command]
pub async fn forget_known(app: AppHandle, forget: State<'_, ForgetKnown>) -> Res<()> {
    forget.0.send_modify(|n| *n = n.wrapping_add(1));
    let Some(path) = known_path(&app) else {
        return Ok(());
    };
    // The write waits on other writes and on the disk, so it runs off the async threads.
    tauri::async_runtime::spawn_blocking(move || save_known(&path, &[]))
        .await
        .map_err(std::io::Error::other)
        .and_then(|r| r)
        .map_err(|_| "Could not forget the devices.".to_string())
}

/// The gate now, for a page that reloaded.
#[tauri::command]
pub async fn invite_gate(app: AppHandle, state: State<'_, AppState>) -> Res<GateUi> {
    let Ok(session) = hosted(&state).await else {
        return Ok(GateUi::default());
    };
    let room = session.room();
    let view = room.gate_watch().borrow().clone();
    let s = room.state();
    let s = s.borrow();
    let names: Vec<&str> = s.members.values().map(|m| m.name.as_str()).collect();
    Ok(gate_ui(&view, &names, friends_of(&app).as_ref()))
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

    #[test]
    fn the_discord_label_is_kept_for_discords_invite() {
        for l in ["Discord", " discord ", "DISCORD"] {
            let e = settings(None, l).policy().unwrap_err();
            assert!(e.contains("Discord"), "{e}");
        }
        assert!(settings(None, "Discord pals").policy().is_ok());
    }

    #[test]
    fn the_panel_never_lists_or_loosens_discords_invite() {
        let view = GateView {
            invites: vec![
                invite(1, Some("Discord"), InviteStatus::Live, true),
                invite(3, Some("Raid"), InviteStatus::Live, true),
            ],
            knocks: vec![knock(5, "Ada", 1, false)],
            known: vec![],
            hosting: true,
            ..GateView::default()
        };
        let ui = gate_ui(&view, &[], None);
        let ids: Vec<_> = ui.invites.iter().map(|i| i.id).collect();
        assert_eq!(ids, [3]);
        // A friend from Discord still knocks, and the card says so.
        assert_eq!(ui.knocks[0].invite_label.as_deref(), Some("Discord"));
        assert!(not_kept(&view, 3, "copy").is_ok());
        assert!(
            not_kept(&view, 9, "copy").is_ok(),
            "unknown ids are the room's to refuse"
        );
        let e = not_kept(&view, 1, "copy").unwrap_err();
        assert!(e.contains("Discord"), "{e}");
    }

    #[test]
    fn the_panel_never_lists_or_loosens_the_member_invite() {
        let view = GateView {
            invites: vec![
                invite(1, Some("Member invite"), InviteStatus::Live, true),
                invite(3, Some("Raid"), InviteStatus::Live, true),
            ],
            knocks: vec![knock(5, "Nova", 1, false)],
            known: vec![],
            hosting: true,
            ..GateView::default()
        };
        let ui = gate_ui(&view, &[], None);
        let ids: Vec<_> = ui.invites.iter().map(|i| i.id).collect();
        assert_eq!(ids, [3]);
        assert_eq!(ui.knocks[0].invite_label.as_deref(), Some("Member invite"));
        let e = not_kept(&view, 1, "skip your approval").unwrap_err();
        assert_eq!(
            e,
            "The member invite can't skip your approval. Turn off \"Members' friends can ask to join\" instead."
        );
        for l in ["Member invite", " member INVITE "] {
            let e = settings(None, l).policy().unwrap_err();
            assert!(e.contains("Member invite"), "{e}");
        }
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
        assert_eq!(link_text(&t, false), t.page_link(false));
        assert_eq!(
            link_text(&t, true),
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
            via: InviteId(invite).into(),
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
            crowded_out: 3,
            hosting: true,
            ..GateView::default()
        };
        let ui = gate_ui(&view, &["Host", "Bo"], None);
        let ids: Vec<_> = ui.invites.iter().map(|i| i.id).collect();
        assert_eq!(ids, [2, 3], "only live links");
        assert_eq!(serde_json::to_value(&ui).unwrap()["crowdedOut"], 3);
        assert!(ui.invites[0].one_person);
        assert!(!ui.invites[0].approval);
        assert_eq!(ui.known, 2);
        let k = &ui.knocks;
        assert_eq!(k.len(), 4);
        // A knock through a link that expired since stays, and says which link it was.
        assert_eq!(k[0].invite_label.as_deref(), Some("Ada's link"));
        assert_eq!(k[0].invite_created_ms, Some(1_000));
        assert_eq!(k[0].device, mosh_core::invite::fingerprint(&peer(5)));
        assert!(k[0].same_name && k[1].same_name, "Ada and ada");
        assert!(k[1].kicked_before);
        assert!(!k[2].same_name);
        assert!(k[3].same_name, "the name of someone in the room");
    }

    #[test]
    fn the_last_stable_release_reads_the_known_devices_this_build_writes() {
        crate::files::downgrade_fixture(KNOWN_FILE, known_json(&[peer(1), peer(2)]).as_bytes());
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

    fn hosting(known: &[PeerId]) -> GateView {
        GateView {
            known: known.to_vec(),
            hosting: true,
            ..GateView::default()
        }
    }

    #[test]
    fn known_devices_are_saved_once_the_gate_took_its_list_and_a_failed_write_is_retried() {
        const RETRY: Duration = Duration::from_secs(5);
        let loaded = vec![peer(1), peer(2)];
        let mut k = KnownSync::start(loaded.clone());
        assert_eq!(k.to_hand(), Some(loaded.clone()));
        k.saw(&hosting(&[]));
        assert_eq!(k.to_save(), None, "the gate has not taken the list yet");
        assert_eq!(k.wake(RETRY), Some(Duration::from_millis(100)));
        k.handed();
        assert_eq!(k.to_hand(), None);
        k.saw(&hosting(&loaded));
        assert_eq!(k.to_save(), None, "the file holds it already");
        assert_eq!(k.wake(RETRY), None);
        let more = vec![peer(1), peer(2), peer(3)];
        k.saw(&hosting(&more));
        assert_eq!(k.to_save(), Some(more.clone()), "an admit");
        k.wrote(more.clone(), false);
        assert_eq!(k.wake(RETRY), Some(RETRY), "a failed write is owed");
        assert_eq!(k.to_save(), Some(more.clone()), "and tried again");
        k.wrote(more.clone(), true);
        assert_eq!(k.to_save(), None);
        assert_eq!(k.wake(RETRY), None);
        k.saw(&hosting(&[peer(1)]));
        assert_eq!(k.to_save(), Some(vec![peer(1)]), "a kick");
        // Forget all before the gate took the saved list: the empty list wins.
        let mut k = KnownSync::start(loaded.clone());
        k.forget();
        assert_eq!(k.to_hand(), Some(vec![]));
        k.saw(&hosting(&loaded));
        assert_eq!(k.to_save(), None);
        k.handed();
        assert_eq!(k.to_save(), None, "nothing shown since the gate took it");
        k.saw(&hosting(&[]));
        assert_eq!(k.to_save(), Some(vec![]), "the file is written again");
    }

    #[test]
    fn the_empty_view_left_when_hosting_ends_is_never_saved() {
        let loaded = vec![peer(1), peer(2)];
        let mut k = KnownSync::start(loaded.clone());
        k.handed();
        k.saw(&hosting(&loaded));
        k.saw(&GateView::default());
        assert_eq!(k.to_save(), None, "the file keeps its list");
        // A write still owed keeps the list a live host last showed.
        k.saw(&hosting(&[peer(1)]));
        k.wrote(vec![peer(1)], false);
        k.saw(&GateView::default());
        assert_eq!(k.to_save(), Some(vec![peer(1)]));
    }

    #[test]
    fn forget_all_never_writes_back_the_list_it_forgot() {
        let loaded = vec![peer(1), peer(2)];
        let mut k = KnownSync::start(loaded.clone());
        k.handed();
        k.saw(&hosting(&loaded));
        k.forget();
        // The gate has not taken the empty list, say because hosting just ended.
        assert_eq!(k.to_save(), None, "the forgotten list stays forgotten");
        k.saw(&hosting(&loaded));
        assert_eq!(k.to_save(), None, "a view from before the gate took it");
    }

    #[test]
    fn a_device_listed_twice_keeps_its_newest_place() {
        let text = known_json(&[peer(1), peer(2), peer(1)]);
        assert_eq!(parse_known(&text), vec![peer(2), peer(1)]);
    }

    /// A follower's world in memory. The next write fails while `fail` is set.
    #[derive(Default)]
    struct Fake {
        file: std::sync::Mutex<Vec<PeerId>>,
        writes: std::sync::Mutex<Vec<Vec<PeerId>>>,
        fail: std::sync::atomic::AtomicBool,
        shown: std::sync::Mutex<Vec<GateUi>>,
    }

    impl Outside for Fake {
        fn load(&self) -> Vec<PeerId> {
            self.file.lock().unwrap().clone()
        }
        async fn save(&self, devices: Vec<PeerId>) -> std::io::Result<()> {
            self.writes.lock().unwrap().push(devices.clone());
            if self.fail.swap(false, std::sync::atomic::Ordering::SeqCst) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            *self.file.lock().unwrap() = devices;
            Ok(())
        }
        fn attention(&self) {}
        fn show(&self, ui: &GateUi) {
            self.shown.lock().unwrap().push(ui.clone());
        }
    }

    async fn ep() -> mosh_engine::Endpoint {
        mosh_engine::bind(SecretKey::generate(), mosh_engine::Relays::Disabled)
            .await
            .unwrap()
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let wait = async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap_or_else(|_| panic!("never: {what}"));
    }

    #[tokio::test]
    async fn a_hosts_follower_hands_the_gate_its_saved_devices_and_forget_empties_both() {
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let out = Fake::default();
        *out.file.lock().unwrap() = vec![peer(1), peer(2)];
        let (forget, heard) = watch::channel(0u64);
        let gate = host.gate_watch();
        let test = async {
            until("the gate holds the saved devices", || {
                gate.borrow().known == vec![peer(1), peer(2)]
            })
            .await;
            assert!(out.writes.lock().unwrap().is_empty(), "nothing changed");
            out.fail.store(true, std::sync::atomic::Ordering::SeqCst);
            forget.send_modify(|n| *n += 1);
            until("the gate forgets", || gate.borrow().known.is_empty()).await;
            until("the file forgets", || out.file.lock().unwrap().is_empty()).await;
            assert_eq!(
                *out.writes.lock().unwrap(),
                vec![Vec::<PeerId>::new(), vec![]],
                "the write that failed was tried again"
            );
        };
        tokio::select! {
            () = follow_room(&host, &out, heard, Duration::from_millis(50)) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[tokio::test]
    async fn a_write_still_owed_when_the_follower_stops_gets_one_last_try() {
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let out = Fake::default();
        *out.file.lock().unwrap() = vec![peer(1)];
        let (forget, heard) = watch::channel(0u64);
        let gate = host.gate_watch();
        let follower = follow_room(&host, &out, heard, Duration::from_secs(3600));
        let test = async {
            until("the gate holds the saved device", || {
                gate.borrow().known == vec![peer(1)]
            })
            .await;
            out.fail.store(true, std::sync::atomic::Ordering::SeqCst);
            forget.send_modify(|n| *n += 1);
            until("the first write fails", || {
                out.writes.lock().unwrap().len() == 1
            })
            .await;
            // A closed watch stops the follower the same way a room that ends does.
            drop(forget);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = follower => {}
            () = test => unreachable!(),
        }
        assert!(
            out.file.lock().unwrap().is_empty(),
            "the last try wrote the empty list"
        );
        assert_eq!(out.writes.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_member_that_takes_over_hands_the_gate_its_saved_devices() {
        let host = Room::host(ep().await, "host".into()).await.unwrap();
        let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
        let ann = Room::join(ep().await, &ticket, "ann".into()).await.unwrap();
        let out = Fake::default();
        *out.file.lock().unwrap() = vec![peer(9)];
        let (_forget, heard) = watch::channel(0u64);
        let gate = ann.gate_watch();
        let state = ann.state();
        let test = async {
            until("both are in the room", || state.borrow().members.len() == 2).await;
            assert!(gate.borrow().known.is_empty(), "a guest has no gate");
            host.leave().await;
            until("the new host's gate holds its saved devices", || {
                gate.borrow().known == vec![peer(9)]
            })
            .await;
            let shown = out.shown.lock().unwrap();
            assert_eq!(
                shown.first(),
                Some(&GateUi::default()),
                "a guest shows no gate"
            );
            assert!(out.writes.lock().unwrap().is_empty());
        };
        tokio::select! {
            () = follow_room(&ann, &out, heard, Duration::from_millis(50)) => panic!("the follower stopped"),
            () = test => {}
        }
    }

    #[test]
    fn a_new_knock_flashes_the_window_at_most_every_30_seconds() {
        let mut a = Attention::default();
        assert!(!a.news(&[], 0));
        assert!(a.news(&[1], 1_000));
        assert!(!a.news(&[1], 2_000), "the same knock");
        assert!(!a.news(&[1, 2], 3_000), "too soon");
        assert!(!a.news(&[2], 40_000), "nothing new since");
        assert!(a.news(&[2, 3], 40_000));
    }
}
