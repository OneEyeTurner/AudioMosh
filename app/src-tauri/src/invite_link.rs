//! Invite links the OS hands the app: in its launch arguments, from a second instance on Windows
//! and Linux, or as an Apple Event on macOS. A link only fills the join form. The ticket stays
//! here, in Rust: the UI gets the host device's fingerprint and the time the link arrived, and
//! joins with the id of the invite it showed.

#[cfg(target_os = "linux")]
pub mod linux;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mosh_core::ids::PeerId;
use mosh_core::invite::fingerprint;
use mosh_engine::{RoomTicket, parse_invite};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::commands::Res;

/// A pending invite lapses after 10 minutes.
pub const LAPSE_MS: u64 = 10 * 60_000;
/// The window comes to the front at most once every 2 seconds, so a page that fires links cannot
/// keep stealing focus.
pub const RAISE_GAP_MS: u64 = 2_000;
/// The event that tells the UI a link arrived.
pub const EVENT: &str = "invite://link";
const LAPSED: &str = "That invite link has lapsed or changed. Open it again from Discord.";

/// The schemes this build opens: `plugins.deep-link.desktop.schemes` in its config, which the
/// bundler also registers with the OS. AudioMosh has `audiomosh`, AudioMosh Dev `audiomosh-dev`.
pub fn schemes(plugins: &serde_json::Value) -> Vec<String> {
    let list = &plugins["deep-link"]["desktop"]["schemes"];
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

/// The link in a process's arguments. Only the program followed by exactly one URL with one of
/// `schemes` counts; anything else is not a link and is ignored.
pub fn link_in_args<'a>(args: &'a [String], schemes: &[String]) -> Option<&'a str> {
    match args {
        [_program, link] if has_scheme(link, schemes) => Some(link),
        _ => None,
    }
}

/// The scheme Discord opens the app with, to join a friend who let Discord friends ask to join.
/// Both builds register it, and the one registered last wins.
pub fn discord_scheme() -> String {
    format!("discord-{}", crate::presence::DISCORD_APP_ID)
}

/// Whether `link` is Discord opening the app to join a friend. Such a link carries nothing: the
/// friend's join code comes over Discord's own connection, once the app asks for it.
pub fn is_discord_link(link: &str) -> bool {
    has_scheme(link, &[discord_scheme()])
}

/// Whether `s` is a URL with one of `schemes`, in either case.
pub fn has_scheme(s: &str, schemes: &[String]) -> bool {
    s.split_once("://")
        .is_some_and(|(scheme, _)| schemes.iter().any(|k| k.eq_ignore_ascii_case(scheme)))
}

struct Invite {
    id: u64,
    ticket: RoomTicket,
    /// When it arrived on the inbox's monotonic clock, which decides the lapse.
    at_ms: u64,
    /// When it arrived on the wall clock, for the UI.
    wall_ms: u64,
}

impl Invite {
    fn view(&self, now_ms: u64) -> InviteView {
        InviteView {
            id: self.id,
            host: fingerprint(&PeerId(*self.ticket.addr.id.as_bytes())),
            at_ms: self.wall_ms,
            lapses_in_ms: (self.at_ms + LAPSE_MS).saturating_sub(now_ms),
        }
    }
}

/// What the UI shows of an invite: never the ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    pub id: u64,
    /// The host device's 64-bit fingerprint, "3fa2 c1d0 9b7e 44a1".
    pub host: String,
    /// When the link arrived, in wall-clock milliseconds.
    pub at_ms: u64,
    /// How long until it lapses, so the UI takes the card away on time.
    pub lapses_in_ms: u64,
}

/// The pending invite, and a second link that waits for the user to choose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    pub pending: Option<InviteView>,
    /// A second link: the lobby asks whether to use it instead.
    pub offered: Option<InviteView>,
    /// Grows with every change, so the UI drops a view that a newer one overtook.
    pub version: u64,
}

/// What became of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Arrived {
    /// It is the pending invite now.
    Pending,
    /// Another invite was pending, so this one waits for the user to choose.
    Offered,
    /// It is the invite already pending or offered.
    Same,
    /// It does not parse.
    Invalid,
}

/// The invites links brought, as plain rules over `now_ms`, a monotonic clock in milliseconds,
/// so a wall clock stepped back keeps no invite past its lapse.
#[derive(Default)]
pub struct Inbox {
    next_id: u64,
    version: u64,
    pending: Option<Invite>,
    offered: Option<Invite>,
    raised_ms: Option<u64>,
}

impl Inbox {
    /// Takes a ticket that Discord handed over, as [`Inbox::receive`] takes a link.
    pub fn receive_ticket(&mut self, ticket: RoomTicket, now_ms: u64, wall_ms: u64) -> Arrived {
        self.lapse(now_ms);
        let text = ticket.to_string();
        let same = |i: &Option<Invite>| i.as_ref().is_some_and(|i| i.ticket.to_string() == text);
        if same(&self.pending) || same(&self.offered) {
            return Arrived::Same;
        }
        self.next_id += 1;
        let invite = Invite {
            id: self.next_id,
            ticket,
            at_ms: now_ms,
            wall_ms,
        };
        self.version += 1;
        if self.pending.is_none() {
            self.pending = Some(invite);
            Arrived::Pending
        } else {
            self.offered = Some(invite);
            Arrived::Offered
        }
    }

    /// Takes a link. It never replaces the pending invite: a second link is offered, and a third
    /// replaces only the offer, whose new id makes a choice aimed at the old one fail.
    pub fn receive(&mut self, link: &str, now_ms: u64, wall_ms: u64) -> Arrived {
        self.lapse(now_ms);
        match parse_invite(link) {
            Ok(ticket) => self.receive_ticket(ticket, now_ms, wall_ms),
            Err(_) => Arrived::Invalid,
        }
    }

    /// Keeps the invite `id` names, the pending one or the one offered, and drops the other.
    pub fn choose(&mut self, id: u64, now_ms: u64) -> Res<()> {
        self.lapse(now_ms);
        match (&self.pending, &self.offered) {
            (_, Some(o)) if o.id == id => self.pending = self.offered.take(),
            (Some(p), _) if p.id == id => self.offered = None,
            _ => return Err(LAPSED.into()),
        }
        self.version += 1;
        Ok(())
    }

    /// The ticket of the pending invite, if `id` still names it. It stays pending, so a join that
    /// fails can be tried again.
    pub fn ticket(&mut self, id: u64, now_ms: u64) -> Res<RoomTicket> {
        self.lapse(now_ms);
        match &self.pending {
            Some(p) if p.id == id => Ok(p.ticket.clone()),
            _ => Err(LAPSED.into()),
        }
    }

    /// Forgets every invite: the app entered a room, or the user dismissed it.
    pub fn clear(&mut self) {
        if self.pending.is_some() || self.offered.is_some() {
            self.version += 1;
        }
        self.pending = None;
        self.offered = None;
    }

    pub fn view(&mut self, now_ms: u64) -> InboxView {
        self.lapse(now_ms);
        InboxView {
            pending: self.pending.as_ref().map(|i| i.view(now_ms)),
            offered: self.offered.as_ref().map(|i| i.view(now_ms)),
            version: self.version,
        }
    }

    /// Whether to bring the window to the front now.
    pub fn raise(&mut self, now_ms: u64) -> bool {
        let ok = self
            .raised_ms
            .is_none_or(|t| now_ms.saturating_sub(t) >= RAISE_GAP_MS);
        if ok {
            self.raised_ms = Some(now_ms);
        }
        ok
    }

    /// The pending invite lapses after [`LAPSE_MS`], and an offer with it: a link nobody chose
    /// never becomes the invite on its own.
    fn lapse(&mut self, now_ms: u64) {
        let old = |i: &Invite| now_ms.saturating_sub(i.at_ms) >= LAPSE_MS;
        if self.pending.as_ref().is_some_and(old) {
            self.clear();
        }
        if self.offered.as_ref().is_some_and(old) {
            self.offered = None;
            self.version += 1;
        }
    }
}

/// The app's inbox, managed by Tauri, and its clock.
pub struct Links {
    inbox: Mutex<Inbox>,
    start: Instant,
    wall_start: u64,
    /// The most the wall clock has run ahead of `start`, in milliseconds.
    ahead: AtomicU64,
}

impl Default for Links {
    fn default() -> Self {
        Links {
            inbox: Mutex::default(),
            start: Instant::now(),
            wall_start: wall_ms(),
            ahead: AtomicU64::new(0),
        }
    }
}

/// The inbox's clock: monotonic time plus the most the wall clock ever ran ahead of it. On Linux
/// and macOS `Instant` stops while the computer sleeps, and the wall clock does not, so a night
/// asleep still counts. A wall clock set back changes nothing; one set forward lapses early.
fn tick(mono_ms: u64, wall_ms: u64, ahead: &AtomicU64) -> u64 {
    let now = wall_ms.saturating_sub(mono_ms);
    mono_ms + ahead.fetch_max(now, Ordering::Relaxed).max(now)
}

impl Links {
    fn with<T>(&self, f: impl FnOnce(&mut Inbox, u64) -> T) -> T {
        let mono = self.start.elapsed().as_millis() as u64;
        let now = tick(mono, wall_ms().saturating_sub(self.wall_start), &self.ahead);
        f(
            &mut self.inbox.lock().unwrap_or_else(|e| e.into_inner()),
            now,
        )
    }

    pub fn clear(&self) {
        self.with(|i, _| i.clear());
    }
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The marker a relaunch for an update leaves, beside the identity key.
fn relaunch_marker<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    if let Some(mut p) = std::env::var_os("MOSH_IDENTITY").filter(|p| !p.is_empty()) {
        p.push(".relaunch");
        return Some(p.into());
    }
    app.path().app_config_dir().ok().map(|d| d.join("relaunch"))
}

/// How long a relaunch marker counts. On Windows it has to outlast the passive installer.
const RELAUNCH_FRESH: Duration = Duration::from_secs(5 * 60);

/// `on`: the updater is about to install, which relaunches the app with the same arguments (on
/// Windows the installer does, after the app exits). The new process finds this marker and
/// ignores a link in them, which was opened long before. Off: the install failed.
#[tauri::command]
pub fn before_relaunch<R: Runtime>(app: AppHandle<R>, on: bool) {
    if let Some(p) = relaunch_marker(&app) {
        mark(&p, on);
    }
}

fn mark(p: &Path, on: bool) {
    let _ = match on {
        true => std::fs::write(p, b""),
        false => std::fs::remove_file(p),
    };
}

/// Whether this process is an update's relaunch. Removes the marker.
fn relaunched<R: Runtime>(app: &AppHandle<R>) -> bool {
    relaunch_marker(app).is_some_and(|p| take_marker(&p))
}

/// Whether `p` is a marker younger than [`RELAUNCH_FRESH`]. Removes it either way.
fn take_marker(p: &Path) -> bool {
    let fresh = std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < RELAUNCH_FRESH);
    let _ = std::fs::remove_file(p);
    fresh
}

/// Whether this build is AudioMosh Dev, whose links open the page with `?dev`.
pub fn is_dev<R: Runtime>(app: &AppHandle<R>) -> bool {
    app_schemes(app)
        .iter()
        .any(|s| s == mosh_engine::DEV_SCHEME)
}

fn app_schemes<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
    let plugins = serde_json::to_value(&app.config().plugins).unwrap_or_default();
    schemes(&plugins)
}

/// A second instance's arguments.
pub fn from_args<R: Runtime>(app: &AppHandle<R>, args: &[String]) {
    if let Some(link) = link_in_args(args, &app_schemes(app)) {
        opened(app, link);
    }
}

/// A link with one of this app's schemes. Discord's carries nothing: the app asks Discord for the
/// friend's join code instead.
fn opened<R: Runtime>(app: &AppHandle<R>, link: &str) {
    if is_discord_link(link) {
        if let Some(p) = app.try_state::<crate::presence::Presence>() {
            p.listen();
        }
        return;
    }
    arrive(app, |i, now, wall| i.receive(link, now, wall));
}

/// A friend's room the user chose in Discord: it fills the join form as a link does.
pub fn from_discord<R: Runtime>(app: &AppHandle<R>, ticket: RoomTicket) {
    arrive(app, |i, now, wall| i.receive_ticket(ticket, now, wall));
}

/// This process's own arguments, unless it is an update's relaunch, which repeats them.
pub fn from_launch<R: Runtime>(app: &AppHandle<R>, args: &[String]) {
    if !relaunched(app) {
        from_args(app, args);
    }
}

/// A URL the OS opened the app with, on macOS.
#[cfg(target_os = "macos")]
pub fn from_url<R: Runtime>(app: &AppHandle<R>, url: &str) {
    if has_scheme(url, &app_schemes(app)) {
        opened(app, url);
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkEvent {
    arrived: Arrived,
    inbox: InboxView,
}

fn arrive<R: Runtime>(app: &AppHandle<R>, take: impl FnOnce(&mut Inbox, u64, u64) -> Arrived) {
    let links = app.state::<Links>();
    let wall = wall_ms();
    let (arrived, inbox, raise) =
        links.with(|i, now| (take(i, now, wall), i.view(now), i.raise(now)));
    if raise && let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    let _ = app.emit_to("main", EVENT, LinkEvent { arrived, inbox });
}

/// The invites links brought, for a lobby that just opened.
#[tauri::command]
pub fn pending_invite(links: tauri::State<'_, Links>) -> InboxView {
    links.with(|i, now| i.view(now))
}

/// Keeps the invite `id` names when a second link asked which one to use.
#[tauri::command]
pub fn choose_invite(links: tauri::State<'_, Links>, id: u64) -> Res<InboxView> {
    links.with(|i, now| i.choose(id, now).map(|()| i.view(now)))
}

#[tauri::command]
pub fn forget_invite(links: tauri::State<'_, Links>) {
    links.clear();
}

/// The pending invite's ticket, for `join_invite`, if `id` still names it.
pub fn ticket(links: &Links, id: u64) -> Res<RoomTicket> {
    links.with(|i, now| i.ticket(id, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::invite::InviteToken;
    use mosh_engine::SecretKey;

    fn link(key: u8) -> String {
        let ticket = RoomTicket {
            addr: SecretKey::from_bytes(&[key; 32]).public().into(),
            invite: InviteToken([key; 16]),
        };
        format!("audiomosh://join/{ticket}")
    }

    fn empty(v: &InboxView) -> bool {
        v.pending.is_none() && v.offered.is_none()
    }

    #[test]
    fn every_change_raises_the_version_and_nothing_else_does() {
        let mut inbox = Inbox::default();
        let mut last = inbox.view(0).version;
        let mut changed = |inbox: &mut Inbox, yes: bool| {
            let v = inbox.view(0).version;
            assert_eq!(v > last, yes, "version {last} then {v}");
            assert!(v >= last);
            last = v;
        };
        assert_eq!(inbox.receive(&link(1), 0, 0), Arrived::Pending);
        changed(&mut inbox, true);
        assert_eq!(inbox.receive(&link(1), 0, 0), Arrived::Same);
        assert_eq!(inbox.receive("audiomosh://join/x", 0, 0), Arrived::Invalid);
        changed(&mut inbox, false);
        assert_eq!(inbox.receive(&link(2), 0, 0), Arrived::Offered);
        changed(&mut inbox, true);
        let offered = inbox.view(0).offered.unwrap().id;
        assert!(inbox.choose(offered + 7, 0).is_err());
        changed(&mut inbox, false);
        inbox.choose(offered, 0).unwrap();
        changed(&mut inbox, true);
        inbox.clear();
        changed(&mut inbox, true);
        inbox.clear();
        changed(&mut inbox, false);
        inbox.receive(&link(3), 0, 0);
        changed(&mut inbox, true);
        let v = inbox.view(LAPSE_MS);
        assert!(empty(&v));
        assert!(v.version > last, "a lapse is a change");
    }

    #[test]
    fn the_clock_counts_sleep_and_never_runs_back() {
        let ahead = AtomicU64::new(0);
        assert_eq!(tick(1_000, 1_000, &ahead), 1_000);
        // Asleep for an hour: `Instant` stood still, the wall clock did not.
        let hour = 3_600_000;
        assert_eq!(tick(2_000, 2_000 + hour, &ahead), 2_000 + hour);
        // The wall clock set back a day changes nothing.
        assert_eq!(tick(3_000, 0, &ahead), 3_000 + hour);
        assert_eq!(tick(4_000, 4_000, &ahead), 4_000 + hour);
    }

    #[test]
    fn a_fresh_relaunch_marker_counts_once_and_an_old_one_never() {
        let dir = std::env::temp_dir().join(format!("mosh-relaunch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("relaunch");
        assert!(!take_marker(&p), "no marker");
        mark(&p, true);
        assert!(take_marker(&p));
        assert!(!p.exists(), "taking it removes it");
        assert!(!take_marker(&p), "it counts once");
        mark(&p, true);
        mark(&p, false);
        assert!(!take_marker(&p), "a failed install takes it back");
        mark(&p, true);
        let old = std::time::SystemTime::now() - RELAUNCH_FRESH - Duration::from_secs(1);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(
            !take_marker(&p),
            "an old marker is left from a failed relaunch"
        );
        assert!(!p.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_schemes_come_from_the_deep_link_config() {
        let plugins =
            serde_json::json!({ "deep-link": { "desktop": { "schemes": ["audiomosh"] } } });
        assert_eq!(schemes(&plugins), ["audiomosh"]);
        assert!(schemes(&serde_json::json!({})).is_empty());
        let discord = discord_scheme();
        assert_eq!(
            discord,
            format!("discord-{}", crate::presence::DISCORD_APP_ID)
        );
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(schemes(&conf["plugins"]), ["audiomosh", discord.as_str()]);
        let dev: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.dev.conf.json")).unwrap();
        assert_eq!(
            schemes(&dev["plugins"]),
            ["audiomosh-dev", discord.as_str()]
        );
    }

    #[test]
    fn discord_opening_the_app_is_told_apart_from_an_invite_link() {
        let d = discord_scheme();
        for l in [
            format!("{d}://"),
            format!("{d}://join"),
            format!("{}://", d.to_uppercase()),
        ] {
            assert!(is_discord_link(&l), "{l}");
            assert!(link_in_args(&s(&["app", &l]), std::slice::from_ref(&d)).is_some());
        }
        for l in [
            link(1),
            "discord-1234://".to_string(),
            format!("{d}:"),
            d.clone(),
            "discord://".to_string(),
        ] {
            assert!(!is_discord_link(&l), "{l}");
        }
    }

    #[test]
    fn a_ticket_from_discord_fills_the_pending_invite_like_a_link() {
        let mut inbox = Inbox::default();
        let t: RoomTicket = parse_invite(&link(2)).unwrap();
        let code = mosh_engine::parse_join_code(&t.join_code()).unwrap();
        assert_eq!(
            inbox.receive_ticket(code.clone(), 1_000, 1_000),
            Arrived::Pending
        );
        assert_eq!(inbox.receive_ticket(code, 1_100, 1_100), Arrived::Same);
        assert_eq!(inbox.receive(&link(3), 1_200, 1_200), Arrived::Offered);
        let v = inbox.view(1_200);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("mosh2"), "{json}");
        let id = v.pending.unwrap().id;
        assert_eq!(inbox.ticket(id, 1_300).unwrap().invite, t.invite);
    }

    #[test]
    fn only_the_program_and_one_link_with_this_apps_scheme_count() {
        let mine = s(&["audiomosh"]);
        let l = link(1);
        let dev = l.replacen("audiomosh", "audiomosh-dev", 1);
        let upper = l.replacen("audiomosh", "AudioMosh", 1);
        assert_eq!(link_in_args(&s(&["app", &l]), &mine), Some(l.as_str()));
        assert_eq!(
            link_in_args(&s(&["app", &upper]), &mine),
            Some(upper.as_str())
        );
        for args in [
            s(&["app"]),
            s(&[]),
            s(&["app", &l, &l]),
            s(&["app", "--flag", &l]),
            s(&["app", &dev]),
            s(&["app", &l["audiomosh://join/".len()..]]),
            s(&[
                "app",
                "https://oneeyeturner.github.io/AudioMosh/join/#mosh2abc",
            ]),
            s(&["app", "/home/friend/song.mp3"]),
            s(&["app", "audiomosh:join"]),
        ] {
            assert_eq!(link_in_args(&args, &mine), None, "{args:?}");
        }
        assert_eq!(link_in_args(&s(&["app", &l]), &[]), None);
    }

    #[test]
    fn a_link_fills_the_pending_invite_and_the_view_has_no_ticket() {
        let mut inbox = Inbox::default();
        assert_eq!(inbox.receive(&link(1), 1_000, 1_000), Arrived::Pending);
        let v = inbox.view(1_000);
        let p = v.pending.clone().unwrap();
        assert_eq!(p.at_ms, 1_000);
        assert_eq!(p.host.len(), 19);
        assert_eq!(v.offered, None);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("mosh2"), "{json}");
        assert!(inbox.ticket(p.id, 2_000).is_ok());
        assert!(
            inbox.ticket(p.id, 2_000).is_ok(),
            "a failed join can try again"
        );
    }

    #[test]
    fn the_lapse_runs_on_the_monotonic_clock_and_the_ui_sees_the_wall_time() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 1_000, 1_800_000_000_000);
        let p = inbox.view(61_000).pending.unwrap();
        assert_eq!(p.at_ms, 1_800_000_000_000);
        assert_eq!(p.lapses_in_ms, LAPSE_MS - 60_000);
        assert!(empty(&inbox.view(1_000 + LAPSE_MS)));
    }

    #[test]
    fn junk_is_refused_and_changes_nothing() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        let before = inbox.view(0);
        let l = link(2);
        for junk in [
            "audiomosh://join/".to_string(),
            "audiomosh://join/mosh1aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            "audiomosh://open/x".into(),
            format!("{l}/extra"),
            format!("{l}?then=/etc/passwd"),
            format!("{}{}", l, "a".repeat(2000)),
            l.replace("mosh2", "mosh2!"),
        ] {
            assert_eq!(inbox.receive(&junk, 0, 0), Arrived::Invalid, "{junk:.40}");
        }
        assert_eq!(inbox.view(0), before);
    }

    #[test]
    fn a_second_link_never_replaces_the_pending_invite_silently() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        let first = inbox.view(0).pending.unwrap();
        assert_eq!(inbox.receive(&link(1), 10, 10), Arrived::Same);
        assert_eq!(inbox.receive(&link(2), 20, 20), Arrived::Offered);
        let v = inbox.view(20);
        let pending = v.pending.as_ref().unwrap();
        assert_eq!((pending.id, &pending.host), (first.id, &first.host));
        assert_eq!(pending.lapses_in_ms, first.lapses_in_ms - 20);
        let second = v.offered.unwrap();
        assert_ne!(second.host, first.host);
        assert_eq!(inbox.receive(&link(2), 30, 30), Arrived::Same);
        // A third link replaces the offer, so a choice aimed at the second one fails.
        assert_eq!(inbox.receive(&link(3), 40, 40), Arrived::Offered);
        assert!(inbox.choose(second.id, 50).is_err());
        let third = inbox.view(50).offered.unwrap();
        inbox.choose(third.id, 60).unwrap();
        let v = inbox.view(60);
        assert_eq!(v.pending.as_ref().map(|p| p.id), Some(third.id));
        assert_eq!(v.offered, None);
        assert!(
            inbox.ticket(first.id, 70).is_err(),
            "the first invite is gone"
        );
        assert!(inbox.ticket(third.id, 70).is_ok());
    }

    #[test]
    fn keeping_the_first_invite_drops_the_offer() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        inbox.receive(&link(2), 0, 0);
        let v = inbox.view(0);
        let (first, second) = (v.pending.unwrap(), v.offered.unwrap());
        inbox.choose(first.id, 0).unwrap();
        assert_eq!(inbox.view(0).offered, None);
        assert!(inbox.choose(second.id, 0).is_err());
        assert!(inbox.ticket(second.id, 0).is_err());
    }

    #[test]
    fn a_pending_invite_lapses_after_ten_minutes_and_takes_its_offer_with_it() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        let id = inbox.view(0).pending.unwrap().id;
        inbox.receive(&link(2), LAPSE_MS - 1, LAPSE_MS - 1);
        assert!(inbox.ticket(id, LAPSE_MS - 1).is_ok());
        assert!(inbox.ticket(id, LAPSE_MS).is_err());
        assert!(empty(&inbox.view(LAPSE_MS)));
        assert_eq!(
            inbox.receive(&link(2), LAPSE_MS, LAPSE_MS),
            Arrived::Pending
        );
    }

    #[test]
    fn entering_a_room_forgets_every_invite() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        inbox.receive(&link(2), 0, 0);
        let id = inbox.view(0).pending.unwrap().id;
        inbox.clear();
        assert!(empty(&inbox.view(0)));
        assert!(inbox.ticket(id, 0).is_err());
    }

    #[test]
    fn the_window_comes_forward_at_most_every_two_seconds() {
        let mut inbox = Inbox::default();
        assert!(inbox.raise(10_000));
        assert!(!inbox.raise(10_000 + RAISE_GAP_MS - 1));
        assert!(inbox.raise(10_000 + RAISE_GAP_MS));
        assert!(
            !inbox.raise(5_000),
            "a clock that stepped back raises nothing"
        );
    }

    #[test]
    fn ids_never_repeat() {
        let mut inbox = Inbox::default();
        inbox.receive(&link(1), 0, 0);
        let a = inbox.view(0).pending.unwrap().id;
        inbox.clear();
        inbox.receive(&link(1), 0, 0);
        let b = inbox.view(0).pending.unwrap().id;
        assert_ne!(
            a, b,
            "a join aimed at a forgotten invite must not land on a new one"
        );
    }
}
