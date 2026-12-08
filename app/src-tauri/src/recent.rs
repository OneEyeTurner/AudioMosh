//! Rooms this device can come back to without an invite: the lobby's Recent rooms, and the resume
//! file an update leaves so the relaunched app rejoins at once. Each visit holds a room id, the
//! members' keys, names and relay hints, and a time. None holds a ticket, an invite token or a
//! room secret: a rejoin works on this device's key, which the host checks against its door
//! list. The files are `rooms.json` and `resume.json` in the app config directory, or
//! `<MOSH_IDENTITY>.rooms.json` and `<MOSH_IDENTITY>.resume.json` with the override, so two
//! identities on one machine keep their own.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mosh_core::ids::{PeerAddr, PeerId, RoomId};
use mosh_core::room::RoomState;
use mosh_core::wire::{MAX_MEMBERS, valid_name};
use mosh_engine::{Contact, RejoinError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use crate::commands::{AppState, Res};
use crate::files::beside_identity;

/// How many rooms the lobby lists.
pub const MAX_RECENT: usize = 5;
/// How long a room stays in the list after this device was last in it.
pub const RECENT_MS: u64 = 24 * 60 * 60 * 1000;
/// How long the resume file an update leaves stays good, as long as the relaunch marker.
pub const RESUME_MS: u64 = crate::update::RELAUNCH_MS;
/// The longest relay hint kept. A relay URL is far shorter.
const MAX_RELAY: usize = 256;
/// How far ahead of the clock a visit's time may be, as after the clock stepped back.
const AHEAD_MS: u64 = 2 * 60 * 1000;
/// The most bytes read from `rooms.json` or `resume.json`. Five rooms of 16 members, each with the
/// longest name and relay hint, take about 60 KiB.
const MAX_FILE: u64 = 128 * 1024;

/// A member as a visit remembers it. `key` is the member's public key in hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub key: String,
    pub name: String,
    pub relay: Option<String>,
}

/// One room this device was in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Visit {
    /// The room id in hex.
    pub room: String,
    /// This device's key in hex.
    pub me: String,
    /// The host, then the line of succession.
    pub members: Vec<Member>,
    /// When this device was last in the room, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

pub fn room_hex(id: RoomId) -> String {
    hex(&id.0)
}

pub fn parse_room(s: &str) -> Option<RoomId> {
    unhex(s).map(RoomId)
}

/// Whether `at` lies in the `window` before `now`. A time up to [`AHEAD_MS`] ahead, as after the
/// clock stepped back, still counts.
fn within(at: u64, now: u64, window: u64) -> bool {
    at <= now.saturating_add(AHEAD_MS) && now.saturating_sub(at) <= window
}

impl Visit {
    /// The room `state` as this device `me` sees it at `now_ms`.
    pub fn of(state: &RoomState, me: PeerId, now_ms: u64) -> Visit {
        let members = Contact::of_room(state)
            .into_iter()
            .filter_map(|c| {
                let m = state.members.values().find(|m| m.peer == c.peer)?;
                Some(Member {
                    key: hex(&c.peer.0),
                    name: m.name.clone(),
                    relay: c.addr.relay,
                })
            })
            .collect();
        Visit {
            room: room_hex(state.id),
            me: hex(&me.0),
            members,
            at_ms: now_ms,
        }
    }

    /// The visit if it reads as one this app wrote. Members that do not are dropped.
    fn checked(mut self) -> Option<Visit> {
        parse_room(&self.room)?;
        unhex::<32>(&self.me)?;
        self.members.retain(|m| {
            unhex::<32>(&m.key).is_some()
                && valid_name(&m.name)
                && m.relay.as_ref().is_none_or(|r| r.len() <= MAX_RELAY)
        });
        self.members.truncate(MAX_MEMBERS);
        self.has_company().then_some(self)
    }

    /// Whether anyone but this device is in the room, so there is someone to dial.
    pub fn has_company(&self) -> bool {
        !self.contacts().is_empty()
    }

    /// Whom to dial to come back, in order: the host, then the line, without this device.
    pub fn contacts(&self) -> Vec<Contact> {
        let me = unhex::<32>(&self.me).map(PeerId);
        let mut out: Vec<Contact> = Vec::new();
        for m in &self.members {
            let Some(peer) = unhex::<32>(&m.key).map(PeerId) else {
                continue;
            };
            if Some(peer) == me || out.iter().any(|c| c.peer == peer) {
                continue;
            }
            out.push(Contact {
                peer,
                addr: PeerAddr {
                    relay: m.relay.clone(),
                    direct: Vec::new(),
                },
            });
        }
        out
    }
}

/// The rooms to list at `now_ms`: the newest first, none older than [`RECENT_MS`], at most
/// [`MAX_RECENT`], one per room.
pub fn fresh(mut list: Vec<Visit>, now_ms: u64) -> Vec<Visit> {
    list.retain(|v| within(v.at_ms, now_ms, RECENT_MS));
    list.sort_by_key(|v| std::cmp::Reverse(v.at_ms));
    let mut seen = Vec::new();
    list.retain(|v| {
        let new = !seen.contains(&v.room);
        seen.push(v.room.clone());
        new
    });
    list.truncate(MAX_RECENT);
    list
}

/// `list` with `visit` in front, in place of an older visit to the same room.
pub fn remember(mut list: Vec<Visit>, visit: Visit, now_ms: u64) -> Vec<Visit> {
    list.retain(|v| v.room != visit.room);
    list.insert(0, visit);
    fresh(list, now_ms)
}

/// `list` without `room`, kept to what the lobby lists at `now_ms`.
pub fn forget(mut list: Vec<Visit>, room: &str, now_ms: u64) -> Vec<Visit> {
    list.retain(|v| v.room != room);
    fresh(list, now_ms)
}

/// The file's bytes, unless it cannot be read or holds more than [`MAX_FILE`].
fn read_capped(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE).then_some(bytes)
}

/// Reads a list of visits, keeping each one that reads, so one bad entry costs only itself. The
/// flag says whether the file held anything that did not read: an entry, or a whole file that is
/// not a list or is over [`MAX_FILE`]. A missing file holds nothing.
fn read_list(path: &Path) -> (Vec<Visit>, bool) {
    let Some(bytes) = read_capped(path) else {
        return (Vec::new(), path.exists());
    };
    let Ok(Value::Array(items)) = serde_json::from_slice(&bytes) else {
        return (Vec::new(), true);
    };
    let held = items.len();
    let list: Vec<Visit> = items
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Visit>(v).ok()?.checked())
        .collect();
    let dropped = list.len() != held;
    (list, dropped)
}

/// Writes through a temporary file and a rename, so a crash leaves the old file or the new one.
fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    crate::files::write_atomic(path, &serde_json::to_vec(value)?)
}

/// Takes the resume file: it is read once and removed, whether or not it was still good.
fn read_resume(path: &Path, now_ms: u64) -> Option<Visit> {
    let bytes = read_capped(path);
    let _ = std::fs::remove_file(path);
    let visit = serde_json::from_slice::<Visit>(&bytes?).ok()?.checked()?;
    within(visit.at_ms, now_ms, RESUME_MS).then_some(visit)
}

/// The recent rooms and the resume file. `None` paths keep everything in memory, as in a build
/// with no config folder.
#[derive(Default)]
pub struct Recent {
    rooms: Option<PathBuf>,
    resume: Option<PathBuf>,
    list: Mutex<Vec<Visit>>,
}

impl Recent {
    /// Reads the list at `now_ms`. Rooms the lobby would no longer list leave the file too.
    pub fn open(rooms: Option<PathBuf>, resume: Option<PathBuf>, now_ms: u64) -> Recent {
        let (read, dropped) = rooms.as_deref().map(read_list).unwrap_or_default();
        let recent = Recent {
            rooms,
            resume,
            list: Mutex::new(read.clone()),
        };
        // What did not read leaves the file too, so no room outstays its day on disk.
        if dropped || fresh(read.clone(), now_ms) != read {
            recent.change(|list| fresh(list, now_ms));
        }
        recent
    }

    fn change(&self, f: impl FnOnce(Vec<Visit>) -> Vec<Visit>) {
        let mut list = self.list.lock().unwrap_or_else(|e| e.into_inner());
        *list = f(std::mem::take(&mut *list));
        if let Some(path) = &self.rooms
            && let Err(e) = write_json(path, &*list)
        {
            eprintln!("AudioMosh could not save your recent rooms: {e}");
        }
    }

    pub fn list(&self, now_ms: u64) -> Vec<Visit> {
        fresh(
            self.list.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            now_ms,
        )
    }

    pub fn find(&self, room: &str, now_ms: u64) -> Option<Visit> {
        self.list(now_ms).into_iter().find(|v| v.room == room)
    }

    /// Keeps `visit` in front. A room with no one else in it has no one to come back to, so it
    /// leaves the list instead.
    pub fn remember(&self, visit: Visit, now_ms: u64) {
        if !visit.has_company() {
            return self.forget(&visit.room, now_ms);
        }
        self.change(|list| remember(list, visit, now_ms));
    }

    pub fn forget(&self, room: &str, now_ms: u64) {
        self.change(|list| forget(list, room, now_ms));
    }

    /// Keeps the room for later, or drops it when a rejoin showed it cannot come back.
    pub fn after_rejoin(&self, room: &str, e: &RejoinError, now_ms: u64) {
        if !e.may_pass() {
            self.forget(room, now_ms);
        }
    }

    /// Leaves `visit` for the app that the update starts, unless no one else is in the room.
    pub fn write_resume(&self, visit: &Visit) -> Result<(), String> {
        let Some(path) = &self.resume else {
            return Ok(());
        };
        if !visit.has_company() {
            self.drop_resume();
            return Ok(());
        }
        write_json(path, visit).map_err(|e| format!("AudioMosh could not save your room: {e}"))
    }

    pub fn drop_resume(&self) {
        if let Some(path) = &self.resume {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The room the update left this app to rejoin, if it left one within [`RESUME_MS`]. It also
    /// goes back into the list, so a rejoin finds it.
    pub fn take_resume(&self, now_ms: u64) -> Option<Visit> {
        let visit = read_resume(self.resume.as_deref()?, now_ms)?;
        self.remember(visit.clone(), now_ms);
        Some(visit)
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The recent rooms' file and the rejoin's file. Older builds read them only under these names.
pub const ROOMS_FILE: &str = "rooms.json";
pub const RESUME_FILE: &str = "resume.json";

pub fn setup(app: &AppHandle) {
    let rooms = beside_identity(app.path().app_config_dir(), ROOMS_FILE);
    let resume = beside_identity(app.path().app_config_dir(), RESUME_FILE);
    app.manage(Recent::open(rooms, resume, now_ms()));
}

/// A recent room as the lobby lists it. Names are a peer's words.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentView {
    room: String,
    /// Who hosted when this device was last in the room.
    host: String,
    host_was_me: bool,
    /// The other members, the host first.
    others: Vec<String>,
    at_ms: u64,
}

impl From<Visit> for RecentView {
    fn from(v: Visit) -> Self {
        let host = v.members.first();
        RecentView {
            host: host.map(|m| m.name.clone()).unwrap_or_default(),
            host_was_me: host.is_some_and(|m| m.key == v.me),
            others: v
                .members
                .iter()
                .filter(|m| m.key != v.me)
                .map(|m| m.name.clone())
                .collect(),
            room: v.room,
            at_ms: v.at_ms,
        }
    }
}

#[tauri::command]
pub fn recent_rooms(recent: State<'_, Recent>) -> Vec<RecentView> {
    let list = recent.list(now_ms());
    list.into_iter().map(RecentView::from).collect()
}

/// The room an update left this app to rejoin, once: the file goes whether it was fresh or not.
#[tauri::command]
pub fn take_resume(recent: State<'_, Recent>) -> Option<RecentView> {
    recent.take_resume(now_ms()).map(RecentView::from)
}

/// `on`: the updater is about to leave the room and restart, so leave the room for the next
/// launch to rejoin. Off: the install failed, so take it back.
#[tauri::command]
pub async fn prepare_restart(app: AppHandle, state: State<'_, AppState>, on: bool) -> Res<()> {
    let recent = app.state::<Recent>();
    if !on {
        recent.drop_resume();
        return Ok(());
    }
    let Ok(session) = crate::commands::current_session(&state).await else {
        recent.drop_resume();
        return Ok(());
    };
    let room = session.room();
    let visit = Visit::of(&room.state().borrow(), room.peer(), now_ms());
    recent.write_resume(&visit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::room::{Reject, join};

    const NOW: u64 = 1_800_000_000_000;

    /// An empty folder of the test's own, removed when it drops.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("mosh-recent-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn recent(&self) -> Recent {
            self.recent_at(NOW)
        }

        fn recent_at(&self, now_ms: u64) -> Recent {
            Recent::open(
                Some(self.0.join("rooms.json")),
                Some(self.0.join("resume.json")),
                now_ms,
            )
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn peer(n: u8) -> PeerId {
        PeerId([n; 32])
    }

    /// A room with members 0 (host, key 10) to n - 1, each with a relay hint.
    fn room(id: u8, n: u8) -> RoomState {
        let mut s = RoomState {
            id: RoomId([id; 16]),
            ..RoomState::default()
        };
        for i in 0..n {
            let addr = PeerAddr {
                relay: Some(format!("https://relay{i}.example/")),
                direct: vec!["192.0.2.1:4000".parse().unwrap()],
            };
            join(&mut s, peer(10 + i), format!("m{i}").into(), addr).unwrap();
        }
        s
    }

    fn visit(id: u8, at_ms: u64) -> Visit {
        Visit::of(&room(id, 2), peer(11), at_ms)
    }

    fn rooms(list: &[Visit]) -> Vec<String> {
        list.iter().map(|v| v.room.clone()).collect()
    }

    #[test]
    fn the_last_stable_release_reads_the_rooms_and_resume_files_this_build_writes() {
        let dir = Dir::new("downgrade");
        let recent = dir.recent();
        recent.remember(visit(1, NOW - 60_000), NOW);
        recent.remember(visit(2, NOW), NOW);
        recent.write_resume(&visit(2, NOW)).unwrap();
        for name in [ROOMS_FILE, RESUME_FILE] {
            crate::files::downgrade_fixture(name, &std::fs::read(dir.path().join(name)).unwrap());
        }
    }

    #[test]
    fn the_list_keeps_the_five_newest_rooms_of_the_last_day_once_each() {
        let mut list = Vec::new();
        for i in 0..7u8 {
            list = remember(list, visit(i, NOW - 60_000 * u64::from(7 - i)), NOW);
        }
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(
            rooms(&list),
            [6, 5, 4, 3, 2].map(|i| room_hex(RoomId([i; 16])))
        );
        // Room 3 again goes to the front, once.
        list = remember(list, visit(3, NOW), NOW);
        assert_eq!(rooms(&list)[0], room_hex(RoomId([3; 16])));
        assert_eq!(list.len(), MAX_RECENT);
        // A day later only the newest visit is left.
        let later = fresh(list.clone(), NOW + RECENT_MS);
        assert_eq!(rooms(&later), [room_hex(RoomId([3; 16]))]);
        assert!(fresh(list, NOW + RECENT_MS + 1).is_empty());
        // A visit stamped ahead counts only within the clock's slack.
        assert_eq!(fresh(vec![visit(1, NOW + AHEAD_MS)], NOW).len(), 1);
        assert!(fresh(vec![visit(1, NOW + AHEAD_MS + 1)], NOW).is_empty());
    }

    #[test]
    fn a_rejoin_tries_the_host_then_the_line_and_never_this_device() {
        let mut s = room(1, 4);
        // Member 3 is the heir, so it comes right after the host.
        s.heir = Some(mosh_core::ids::MemberIdx(3));
        let v = Visit::of(&s, peer(12), NOW);
        let order: Vec<PeerId> = v.contacts().iter().map(|c| c.peer).collect();
        assert_eq!(order, [peer(10), peer(13), peer(11)]);
        let host = &v.contacts()[0];
        assert_eq!(host.addr.relay.as_deref(), Some("https://relay0.example/"));
        assert!(host.addr.direct.is_empty(), "no IP address is kept");
        assert_eq!(v.members[0].name, "m0");

        // A host that updated comes back through the member it handed the room to.
        let as_host = Visit::of(&s, peer(10), NOW);
        assert_eq!(as_host.contacts()[0].peer, peer(13));
    }

    #[test]
    fn the_resume_file_is_used_once_and_only_while_fresh() {
        let dir = Dir::new("resume");
        let recent = dir.recent();
        let resume = dir.path().join("resume.json");

        recent.write_resume(&visit(1, NOW)).unwrap();
        assert!(resume.exists());
        let back = recent.take_resume(NOW + RESUME_MS).expect("a fresh resume");
        assert_eq!(back, visit(1, NOW));
        assert!(!resume.exists(), "used once");
        assert!(recent.take_resume(NOW + RESUME_MS).is_none());
        assert_eq!(rooms(&recent.list(NOW)), [room_hex(RoomId([1; 16]))]);

        recent.write_resume(&visit(2, NOW)).unwrap();
        assert!(recent.take_resume(NOW + RESUME_MS + 1).is_none(), "expired");
        assert!(!resume.exists(), "an expired file goes too");

        std::fs::write(&resume, b"{ not json").unwrap();
        assert!(recent.take_resume(NOW).is_none());
        assert!(!resume.exists());

        recent.write_resume(&visit(3, NOW)).unwrap();
        recent.drop_resume();
        assert!(recent.take_resume(NOW).is_none());
    }

    #[test]
    fn nothing_written_lets_anyone_in() {
        let dir = Dir::new("secret");
        let recent = dir.recent();
        recent.remember(visit(1, NOW), NOW);
        recent.write_resume(&visit(1, NOW)).unwrap();
        for name in ["rooms.json", "resume.json"] {
            let text = std::fs::read_to_string(dir.path().join(name)).unwrap();
            let json: Value = serde_json::from_str(&text).unwrap();
            let one = if json.is_array() {
                json[0].clone()
            } else {
                json
            };
            let mut fields: Vec<&str> = one.as_object().unwrap().keys().map(|k| &**k).collect();
            fields.sort();
            assert_eq!(fields, ["atMs", "me", "members", "room"], "{name}");
            let member = one["members"][0].as_object().unwrap();
            let mut fields: Vec<&str> = member.keys().map(|k| &**k).collect();
            fields.sort();
            assert_eq!(fields, ["key", "name", "relay"], "{name}");
            for word in ["ticket", "invite", "token", "secret", "mosh2", "192.0.2.1"] {
                assert!(!text.contains(word), "{name} holds {word}");
            }
        }
    }

    #[test]
    fn a_damaged_list_keeps_what_still_reads() {
        let dir = Dir::new("damaged");
        let good = serde_json::to_value(visit(1, NOW)).unwrap();
        // A room of three whose host's name does not read.
        let mut bad_name = serde_json::to_value(Visit::of(&room(2, 3), peer(11), NOW)).unwrap();
        bad_name["members"][0]["name"] = "\u{202e}evil".into();
        // A room whose other member's key does not read leaves only this device.
        let mut only_me = good.clone();
        only_me["members"][0]["key"] = "00".into();
        let mut no_members = good.clone();
        no_members["members"] = Value::Array(Vec::new());
        let mut bad_room = good.clone();
        bad_room["room"] = "zz".into();
        let list = Value::Array(vec![
            good,
            bad_name,
            only_me,
            no_members,
            bad_room,
            7.into(),
        ]);
        std::fs::write(
            dir.path().join("rooms.json"),
            serde_json::to_vec(&list).unwrap(),
        )
        .unwrap();
        let recent = dir.recent();
        let list = recent.list(NOW);
        assert_eq!(rooms(&list).len(), 2, "the bad entries gone");
        let file = std::fs::read(dir.path().join("rooms.json")).unwrap();
        let file: Vec<Value> = serde_json::from_slice(&file).unwrap();
        assert_eq!(file.len(), 2, "and gone from the file");
        assert_eq!(list[0], visit(1, NOW));
        // The visit with the bad name kept its other members.
        let keys: Vec<&str> = list[1].members.iter().map(|m| &*m.key).collect();
        assert_eq!(keys, [hex(&[11; 32]), hex(&[12; 32])]);
    }

    #[test]
    fn a_rejoin_that_cannot_work_drops_the_room() {
        let recent = Recent::default();
        for i in 1..=4 {
            recent.remember(visit(i, NOW), NOW);
        }
        let hex = |i| room_hex(RoomId([i; 16]));
        recent.after_rejoin(&hex(1), &RejoinError::Ended, NOW);
        recent.after_rejoin(&hex(2), &RejoinError::NotAdmitted, NOW);
        recent.after_rejoin(&hex(3), &RejoinError::Unreachable, NOW);
        recent.after_rejoin(&hex(4), &RejoinError::OtherVersion, NOW);
        assert_eq!(rooms(&recent.list(NOW)), [hex(4), hex(3)]);

        // A full room, or a name someone took, can work later; another refusal cannot.
        for i in 5..=7 {
            recent.remember(visit(i, NOW), NOW);
        }
        recent.after_rejoin(&hex(5), &RejoinError::Refused(Reject::RoomFull), NOW);
        recent.after_rejoin(&hex(6), &RejoinError::Refused(Reject::NameTaken), NOW);
        recent.after_rejoin(&hex(7), &RejoinError::Refused(Reject::NotInRoom), NOW);
        assert_eq!(rooms(&recent.list(NOW)), [hex(6), hex(5), hex(4), hex(3)]);

        // No one let this device back in, but nothing said the room ended: it may still run.
        recent.remember(visit(8, NOW), NOW);
        recent.after_rejoin(&hex(8), &RejoinError::NotLetIn, NOW);
        assert_eq!(rooms(&recent.list(NOW))[0], hex(8));
    }

    #[test]
    fn a_room_with_no_one_else_is_neither_kept_nor_resumed() {
        let dir = Dir::new("alone");
        let recent = dir.recent();
        let alone = Visit::of(&room(1, 1), peer(10), NOW);
        assert!(!alone.has_company());
        recent.remember(visit(1, NOW), NOW);
        // The others left: the room goes from the list.
        recent.remember(alone.clone(), NOW);
        assert!(recent.list(NOW).is_empty());
        recent.write_resume(&alone).unwrap();
        assert!(!dir.path().join("resume.json").exists());
        // A file that names only this device does not read.
        let text = serde_json::to_vec(&alone).unwrap();
        std::fs::write(dir.path().join("resume.json"), text).unwrap();
        assert!(recent.take_resume(NOW).is_none());
    }

    /// The rooms on disk, as the next launch reads them.
    fn on_disk(dir: &Dir) -> Vec<String> {
        rooms(&read_list(&dir.path().join("rooms.json")).0)
    }

    #[test]
    fn rooms_past_their_day_or_the_five_newest_leave_the_file() {
        let dir = Dir::new("prune");
        let hex = |i| room_hex(RoomId([i; 16]));
        // A file from an older build, or written before the clock moved on: seven rooms.
        let old: Vec<Visit> = (1..=7u8)
            .map(|i| visit(i, NOW - RECENT_MS + 60_000 * u64::from(i)))
            .collect();
        write_json(&dir.path().join("rooms.json"), &old).unwrap();
        let recent = dir.recent();
        assert_eq!(
            on_disk(&dir),
            [7, 6, 5, 4, 3].map(hex),
            "opening keeps five"
        );

        // Forgetting a room also drops those whose day ran out since.
        recent.forget(&hex(7), NOW + 5 * 60_000);
        assert_eq!(on_disk(&dir), [6, 5].map(hex));
        assert!(
            dir.recent_at(NOW + RECENT_MS)
                .list(NOW + RECENT_MS)
                .is_empty()
        );
        assert!(
            on_disk(&dir).is_empty(),
            "a launch a day later empties the file"
        );
    }

    #[test]
    fn a_file_over_the_cap_reads_as_empty() {
        let dir = Dir::new("big");
        // Valid JSON, padded with spaces to `len` bytes.
        let padded = |value: &Value, len: u64| {
            let mut bytes = serde_json::to_vec(value).unwrap();
            let close = bytes.pop().unwrap();
            bytes.resize(len as usize - 1, b' ');
            bytes.push(close);
            bytes
        };
        let list = serde_json::to_value(vec![visit(1, NOW)]).unwrap();
        let one = serde_json::to_value(visit(1, NOW)).unwrap();
        let rooms_file = dir.path().join("rooms.json");
        std::fs::write(&rooms_file, padded(&list, MAX_FILE)).unwrap();
        assert_eq!(dir.recent().list(NOW).len(), 1, "a file at the cap reads");
        std::fs::write(&rooms_file, padded(&list, MAX_FILE + 1)).unwrap();
        assert!(dir.recent().list(NOW).is_empty(), "one byte more does not");
        assert!(on_disk(&dir).is_empty(), "and leaves the file");
        assert!(std::fs::metadata(&rooms_file).unwrap().len() < MAX_FILE);

        let resume = dir.path().join("resume.json");
        std::fs::write(&resume, padded(&one, MAX_FILE + 1)).unwrap();
        assert!(dir.recent().take_resume(NOW).is_none());
        std::fs::write(&resume, padded(&one, MAX_FILE)).unwrap();
        assert!(dir.recent().take_resume(NOW).is_some());
    }
}
