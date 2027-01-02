//! Tauri commands, thin over [`Session`]. Every argument is checked here, because the webview is
//! only as trustworthy as the page it shows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use mosh_audio::capture::{self, AppMatch, CaptureError, CaptureTarget};
use mosh_audio::control::Target;
use mosh_audio::playback;
use mosh_audio::silencing::tap;
use mosh_core::friend_invite::Pending;
use mosh_core::ids::{MemberIdx, PeerId, RoomId, SourceId};
#[cfg(test)]
use mosh_core::invite::InvitePolicy;
use mosh_core::invite::fingerprint;
use mosh_core::pass::Pass;
use mosh_core::remote::Remote;
use mosh_core::room::{
    Effects, Intent, Profile, Reject, Repeat, RoomState, SourceInfo, SourceKind, may_enqueue,
};
use mosh_core::turns::TurnRule;
use mosh_core::wire::{
    MAX_NAME_CHARS, MAX_QUEUE, MAX_SEAT_LEVEL, MAX_SOURCES_PER_MEMBER, valid_label, valid_name,
};
use mosh_engine::fetch::{Browser, FetchOptions, MediaUrl, Progress, Route, fetch};
use mosh_engine::handoff::Handoff;
use mosh_engine::playing::{Watcher, known_player};
use mosh_engine::{
    Contact, Handover, NotListed, Output, RejoinError, Relays, Room, RoomEvent, Session,
    SourceInput, TransferError, bind, load_or_create_identity, parse_invite,
};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::{JoinHandle, spawn, spawn_blocking};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{Mutex, oneshot, watch};

use crate::friends::{Rail, RoomHold};
use crate::handoff::{self, HandoffView, PolicyName, SupportByKind};
use crate::library::{Kept, Library};
use crate::recent::{self, Recent, Visit};
use crate::view::turns::RuleView;
use crate::view::{
    ActionName, EffectsView, KeyView, RepeatView, RoleView, RoomMode, RoomView, StageKindView,
    pressed_view, reject_text, room_view, transfer_text,
};

pub(crate) const MAX_TEXT: usize = 256;
pub(crate) const MAX_APPS: usize = 64;

pub(crate) type Res<T> = Result<T, String>;

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

pub struct Active {
    session: Arc<Session>,
    /// Serializes `share` and `stop_share`, so two shares never pick the same source id.
    share_lock: Arc<Mutex<()>>,
    /// Pauses or mutes each shared app while someone else holds the stage.
    handoff: Arc<Handoff>,
    /// Tells the room what each shared app or "Everything" share plays, while its switch is on.
    watcher: Arc<Watcher>,
    tasks: Vec<JoinHandle<()>>,
    /// The link being fetched. Dropping it, as leaving the room does, cancels the fetch.
    fetch: Option<Fetching>,
    /// Keeps the lobby shut while the room's endpoint is up. `None` only in tests.
    hold: Option<RoomHold>,
}

struct Fetching {
    id: u64,
    cancel: oneshot::Sender<()>,
}

#[derive(Default)]
pub struct AppState(Mutex<Option<Active>>);

/// Runs `f` while this member is in no room and cannot enter one. It refuses at once while a room
/// opens or closes, because that can hold the slot for 25 s, and drops what `f` made when a join
/// waits outside the slot. A join registers itself before it looks for a silencing test, and the
/// test does the reverse, so one of the two always sees the other.
pub(crate) fn outside_room<T>(
    state: &AppState,
    joining: &Joining,
    f: impl FnOnce() -> Res<T>,
) -> Res<T> {
    match state.0.try_lock() {
        Err(_) => Err("A room is opening or closing. Wait a moment and test again.".into()),
        Ok(slot) if slot.is_some() => {
            Err("Leave the room first, so friends do not hear the test.".into())
        }
        Ok(_empty) => {
            let made = f()?;
            if joining.pending() {
                return Err("Stop joining the room first.".into());
            }
            Ok(made)
        }
    }
}

pub(crate) async fn current_session(state: &AppState) -> Res<Arc<Session>> {
    Ok(current(state).await?.0)
}

async fn current(state: &AppState) -> Res<(Arc<Session>, Arc<Mutex<()>>)> {
    let g = state.0.lock().await;
    let a = g.as_ref().ok_or("You are not in a room.")?;
    Ok((a.session.clone(), a.share_lock.clone()))
}

/// Gives the room's streams that hold no seat the saved default volume. It runs on its
/// own, so a save never waits for a join that holds the room, and it reads the volume once it
/// holds the room, so the latest save wins whatever order two of them get there in.
pub(crate) fn apply_default_gain(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            a.session
                .set_default_gain(app.state::<crate::settings::SettingsStore>().get().gain());
        }
    });
}

pub(crate) fn apply_stage_level(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            a.session.set_stage_gain(
                app.state::<crate::settings::SettingsStore>()
                    .get()
                    .stage_gain(),
            );
        }
    });
}

/// How this member hears the room, as Settings under Network says.
pub(crate) fn apply_network(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            set_network(
                &app.state::<crate::settings::SettingsStore>().get(),
                &a.session,
            );
        }
    });
}

/// Only Linux can silence the shared player so far. Elsewhere the switch stays off whatever the
/// file says, or the player and its copy would sound together at the start of each share.
fn set_network(saved: &crate::settings::Settings, session: &Session) {
    let on = saved.hear_with_room && cfg!(target_os = "linux");
    session.set_hear_with_room(on, saved.nudge_ms.into());
    session.set_buffer(saved.buffer);
}

/// Shows the room the saved avatar, when it differs from the one this member last sent. Like
/// [`apply_default_gain`], it runs on its own and reads the setting once it holds the room.
pub(crate) fn apply_avatar(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            let avatar = app.state::<crate::settings::SettingsStore>().get().avatar;
            let room = a.session.room();
            if room.avatar() != avatar {
                room.set_avatar(avatar);
            }
        }
    });
}

/// Shows the room the saved stage mark, look, temperament, bubble tint and laser. Like
/// [`apply_avatar`], it runs on its own and reads the setting once it holds the room, so the latest
/// save wins.
pub(crate) fn apply_looks(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            send_looks(
                &app.state::<crate::settings::SettingsStore>().get(),
                &a.session,
            );
        }
    });
}

/// Tells the room how this member's alien, bubbles and laser look, from the saved settings.
fn send_looks(saved: &crate::settings::Settings, session: &Session) {
    session.room().set_looks(saved.looks());
}

/// Lets every member press the keys of this member's live shares, or only the host and this
/// member, after "Let the room control my player" changed. Like [`apply_default_gain`], it runs
/// on its own and reads the setting once it holds the room, so the latest save wins. Letting
/// guests in can give up on a busy room, and a toast says so: the switch still reads on.
pub(crate) fn apply_room_control(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let Ok((session, lock)) = current(&state).await else {
            return;
        };
        let on = || {
            app.state::<crate::settings::SettingsStore>()
                .get()
                .room_control
        };
        if let Err(e) = apply_room_control_on(session, &lock, on).await {
            let message = format!(
                "Guests still cannot press your player's keys: {e}. Turn \"Let the room control my player\" off and on to try again."
            );
            let _ = app.emit("room://rejected", Rejected { message });
        }
    });
}

/// [`apply_room_control_in`] on a session this task held. It lets go of it first and keeps only a
/// weak hold between tries, so a leave never waits on a room that stays busy.
async fn apply_room_control_on(
    session: Arc<Session>,
    lock: &Mutex<()>,
    on: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let weak = Arc::downgrade(&session);
    drop(session);
    apply_room_control_in(weak, lock, on).await
}

/// How long [`keep_trying`] waits before it tries a busy room again.
const REMOTE_RETRY: Duration = Duration::from_millis(100);
/// How many times [`keep_trying`] tries to let guests in before it gives up and leaves them out.
const GRANT_TRIES: u32 = 20;

/// [`apply_room_control`] on a session. Every live share this member publishes takes the setting,
/// as this member published it (`Room::remote`), not as the host lists it: after a host change
/// the new host's list can lag, and a share missing from it would keep the old choice. Each try
/// reads the setting under the share lock, so a share that is starting has read it already, and a
/// newer change, which applies itself, ends this one. A busy room drops a change, so the shares
/// it dropped are tried again while they last and the session does (see [`keep_trying`]). Fails
/// with the room's error when letting guests in gave up.
async fn apply_room_control_in(
    session: Weak<Session>,
    lock: &Mutex<()>,
    on: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let mut want = None;
    let mut left: Option<Vec<SourceId>> = None;
    let step = || {
        let now = on();
        if *want.get_or_insert(now) != now {
            return Try::Done;
        }
        let Some(session) = session.upgrade() else {
            return Try::Done;
        };
        let room = session.room();
        let shares = left.get_or_insert_with(|| {
            (0..MAX_SOURCES_PER_MEMBER as u8)
                .map(SourceId)
                .filter(|&s| s != SourceId::QUEUE && room.remote(s).is_some())
                .collect()
        });
        let mut busy = None;
        shares.retain(|&s| match room.update_remote(s, |r| r.guests = now) {
            Ok(_) => false,
            // The share stopped meanwhile: nothing is left to change.
            Err(_) if room.remote(s).is_none() => false,
            Err(e) => {
                busy = Some(e);
                true
            }
        });
        match busy {
            None => Try::Done,
            Some(error) => Try::Busy { grant: now, error },
        }
    };
    keep_trying(lock, REMOTE_RETRY, step).await
}

/// One try of [`keep_trying`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Try {
    /// Nothing is left to change.
    Done,
    /// The room dropped a change. `grant` says it would have let guests in.
    Busy { grant: bool, error: &'static str },
}

/// Runs `step` under the share lock, again every `retry` while the room is busy, and never holds
/// the lock between tries, so a stop or a new share does not wait on a busy room. Letting guests
/// in gives up after [`GRANT_TRIES`], and a dropped change leaves them out. Keeping them out does
/// not give up: a share must not go on letting guests in after its sharer said no, since the
/// sharer checks the published choice before a press runs. It ends when the share stops, the
/// session ends or the setting changes again.
async fn keep_trying(
    lock: &Mutex<()>,
    retry: Duration,
    mut step: impl FnMut() -> Try,
) -> Result<(), &'static str> {
    let mut tries = 0u32;
    loop {
        let tried = {
            let _one_at_a_time = lock.lock().await;
            step()
        };
        tries = tries.saturating_add(1);
        match tried {
            Try::Done => return Ok(()),
            Try::Busy { grant: true, error } if tries >= GRANT_TRIES => return Err(error),
            Try::Busy { .. } => tokio::time::sleep(retry).await,
        }
    }
}

/// The name the lobby gave, the saved alien, and the stored pass.
fn me(app: &AppHandle, name: String) -> Profile {
    Profile {
        pass: stored_pass(app),
        ..Profile::new(
            name,
            app.state::<crate::settings::SettingsStore>().get().avatar,
        )
    }
}

/// The pass this device holds while it is signed in with Discord, for every room it hosts or
/// joins. An open room takes a newer one, or none, with [`apply_pass`].
fn stored_pass(app: &AppHandle) -> Option<Pass> {
    app.try_state::<crate::discord::DiscordStore>()?.pass()
}

/// Gives the open room the stored pass, so it joins a new host as who is signed in now. Like
/// [`apply_default_gain`], it runs on its own and reads the pass once it holds the room.
pub(crate) fn apply_pass(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Some(a) = state.0.lock().await.as_ref() {
            a.session.room().set_pass(stored_pass(&app));
        }
    });
}

/// Presses a media key on the share on stage. The answer comes as `room://pressed`.
#[tauri::command]
pub async fn press(state: State<'_, AppState>, key: KeyView, action: ActionName) -> Res<()> {
    let (session, _) = current(&state).await?;
    session
        .room()
        .press(key.into(), action.into())
        .map_err(|e| press_error(e).to_string())
}

/// What the bar says when a press could not leave this member: `Room::press`'s error.
fn press_error(e: &str) -> &'static str {
    match e {
        "the room is busy" => "The room is busy. Try again in a moment.",
        "the room closed" => "You are not in a room.",
        _ => "Reconnecting. Try again in a moment.",
    }
}

pub(crate) async fn current_handoff(state: &AppState) -> Res<Arc<Handoff>> {
    let g = state.0.lock().await;
    let a = g.as_ref().ok_or("You are not in a room.")?;
    Ok(a.handoff.clone())
}

pub(crate) async fn current_watcher(state: &AppState) -> Res<Arc<Watcher>> {
    let g = state.0.lock().await;
    let a = g.as_ref().ok_or("You are not in a room.")?;
    Ok(a.watcher.clone())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    spawn_blocking(f).await.map_err(err)
}

/// 1 to [`MAX_TEXT`] characters, none of them control characters.
pub(crate) fn text_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control)
}

fn text(what: &str, s: &str) -> Res<()> {
    if !text_ok(s) {
        return Err(format!("{what} must be 1 to {MAX_TEXT} characters"));
    }
    Ok(())
}

fn output(device: Option<String>) -> Res<Output> {
    #[cfg(debug_assertions)]
    if let Some(o) = crate::e2e::output_override()? {
        return Ok(o);
    }
    if let Some(d) = &device {
        text("The output device", d)?;
    }
    Ok(Output::Device(device))
}

pub(crate) fn name_rule() -> String {
    format!(
        "Your name must be 1 to {MAX_NAME_CHARS} characters, with no control or text direction characters."
    )
}

fn name(name: &str) -> Res<String> {
    let name = name.trim();
    if !valid_name(name) {
        return Err(name_rule());
    }
    Ok(name.to_owned())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfoView {
    default_name: String,
    os: &'static str,
    discord_share: bool,
    /// What "When someone else takes the stage" can do on this system.
    handoff: SupportByKind,
    /// Whether this build can show AudioMosh on a Discord profile.
    discord_presence: bool,
    /// Which silencing test Settings offers, if any.
    silencing_test: Option<crate::silencing::Offer>,
    /// The player that was muted when AudioMosh died, until the person says how it fared.
    silencing_left: Option<String>,
    /// A debug build that an e2e script drives: the sky then takes the journey's events.
    e2e: bool,
    youtube_browsers: Vec<BrowserView>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserView {
    id: Browser,
    label: &'static str,
}

fn youtube_browsers() -> Vec<BrowserView> {
    Browser::ALL
        .into_iter()
        .filter(|b| b.here())
        .map(|b| BrowserView {
            id: b,
            label: b.label(),
        })
        .collect()
}

/// The OS the UI shows. A debug build takes another from `MOSH_E2E_OS`.
fn os() -> &'static str {
    #[cfg(debug_assertions)]
    if let Some(os) = crate::e2e::os_override() {
        return os;
    }
    std::env::consts::OS
}

#[tauri::command]
pub async fn app_info(
    app: AppHandle,
    taps: State<'_, crate::silencing::tap::TapTest>,
) -> Res<AppInfoView> {
    let silencing_test = crate::silencing::offer(&app);
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    let default_name: String = user.trim().chars().take(MAX_NAME_CHARS).collect();
    Ok(AppInfoView {
        default_name: if valid_name(&default_name) {
            default_name
        } else {
            "friend".into()
        },
        os: os(),
        discord_share: blocking(capture::discord_share_active).await?,
        handoff: handoff::support(),
        discord_presence: crate::presence::available(),
        silencing_test,
        silencing_left: silencing_test.and_then(|_| taps.left()),
        e2e: cfg!(debug_assertions)
            && std::env::var_os("MOSH_E2E_SCRIPT").is_some_and(|s| !s.is_empty()),
        youtube_browsers: youtube_browsers(),
    })
}

#[tauri::command]
pub async fn discord_share() -> Res<bool> {
    blocking(capture::discord_share_active).await
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppEntry {
    name: String,
    binary: Option<String>,
    /// A music player, whose share shows its song by default.
    known_player: bool,
}

fn capture_err(e: CaptureError) -> String {
    match e {
        CaptureError::Unsupported => "Sharing apps is not supported on this system yet.".into(),
        e => err(e),
    }
}

/// An app with several output streams would otherwise list once per stream.
fn dedupe(apps: Vec<capture::AppInfo>) -> Vec<AppEntry> {
    let mut out: Vec<AppEntry> = Vec::new();
    for a in apps {
        if !out.iter().any(|e| e.name.eq_ignore_ascii_case(&a.name)) {
            out.push(AppEntry {
                known_player: music_player(&a.name, a.binary.as_deref()),
                name: a.name,
                binary: a.binary,
            });
        }
    }
    out
}

/// `silencing` asks for the list of the silencing test. On macOS a miss of that one refuses every
/// room until macOS answers again. A miss of the share picker's only says so there: macOS may be
/// asking about recording audio, and the list then waits for the person's answer.
#[tauri::command]
pub async fn list_apps(silencing: bool) -> Res<Vec<AppEntry>> {
    // The list comes from Core Audio, which would not answer this either.
    if tap::stuck() {
        return Err(tap::NOT_ANSWERING.into());
    }
    let apps = if silencing && cfg!(target_os = "macos") {
        blocking(tap::list_apps).await?.map_err(err)?
    } else {
        blocking(capture::list_apps).await?.map_err(capture_err)?
    };
    Ok(dedupe(apps))
}

#[tauri::command]
pub async fn list_input_devices() -> Res<Vec<String>> {
    blocking(capture::list_input_devices)
        .await?
        .map_err(capture_err)
}

#[tauri::command]
pub async fn list_output_devices() -> Res<Vec<String>> {
    blocking(playback::list_output_devices).await?.map_err(err)
}

/// A room the app entered. No ticket: only the host's invite panel makes links, and those go
/// to the clipboard from Rust.
#[derive(Serialize)]
pub struct Joined {
    room: RoomView,
}

pub(crate) fn identity_path(app: &AppHandle) -> Res<PathBuf> {
    if let Some(p) = crate::files::identity_override() {
        return Ok(p);
    }
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("No config folder for your identity key: {e}"))?;
    Ok(dir.join(mosh_engine::IDENTITY_FILE))
}

/// This device's endpoint for a room, and the hold that keeps the lobby shut until it has closed.
/// The app binds this device's key for a room nowhere else.
async fn endpoint(app: &AppHandle) -> Res<(mosh_engine::Endpoint, RoomHold)> {
    let path = identity_path(app)?;
    let key = blocking(move || load_or_create_identity(&path))
        .await?
        .map_err(err)?;
    let mut hold = app.state::<Rail>().hold().await;
    let endpoint = bind(key, Relays::Default).await.map_err(err)?;
    let room = endpoint.clone();
    hold.until(async move {
        // `closed` resolves when a close starts. The key is free once it has ended.
        room.closed().await;
        while !room.is_closed() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    Ok((endpoint, hold))
}

async fn enter(
    app: &AppHandle,
    slot: &mut Option<Active>,
    room: Room,
    hold: RoomHold,
    device: Option<String>,
) -> Res<Joined> {
    let out = output(device)?;
    let me = room.me();
    let session = Arc::new(Session::start(room, out).await.map_err(err)?);
    let saved = app.state::<crate::settings::SettingsStore>().get();
    session.set_default_gain(saved.gain());
    session.set_stage_gain(saved.stage_gain());
    set_network(&saved, &session);
    // A guest's join may have waited on its knock while Settings changed the alien. The slot was
    // empty then, so `apply_avatar` found no room to tell.
    if session.room().avatar() != saved.avatar {
        session.room().set_avatar(saved.avatar);
    }
    // The room shows this member's looks from its first moment, and a new host hears them again.
    send_looks(&saved, &session);
    // The pass may have been renewed or dropped while a join waited.
    session.room().set_pass(stored_pass(app));
    let room = with_links(
        room_view(
            &session.room().state().borrow(),
            me,
            &session.room().looks().borrow(),
            session.room().host_speaks(),
        ),
        &session,
    );
    let kept = remember(app, &session);
    let (handoff, events) = handoff::start(app, &session);
    let watcher = crate::playing::start(&session);
    let share_lock: Arc<Mutex<()>> = Arc::default();
    let mut tasks = forward(app, &session, &watcher, &share_lock, kept);
    tasks.push(handoff::forward(app, events));
    tasks.extend(handoff::serve_presses(&session, &handoff));
    tasks.push(crate::playing::forward(app, &session));
    tasks.push(crate::progress::forward(app, &session));
    tasks.push(crate::chatter::follow(app, &session));
    tasks.push(crate::presence::follow(app, &session));
    tasks.push(crate::lasers::forward(app, &session));
    tasks.push(crate::latency::forward(app, &session));
    tasks.push(crate::hearing::forward(app, &session));
    tasks.push(crate::network::forward(app, &session));
    // A pending invite link lapses once the app is in a room.
    app.state::<crate::invite_link::Links>().clear();
    *slot = Some(Active {
        session,
        share_lock,
        handoff,
        watcher,
        tasks,
        fetch: None,
        hold: Some(hold),
    });
    Ok(Joined { room })
}

/// Opens a room with no invite. The host makes links with **Copy invite link**.
#[tauri::command]
pub async fn host_room(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    name: String,
    output: Option<String>,
) -> Res<Joined> {
    let name = self::name(&name)?;
    if joining.pending() {
        return Err("Stop joining first.".into());
    }
    let mut slot = state.0.lock().await;
    if slot.is_some() {
        return Err("You are already in a room.".into());
    }
    app.state::<crate::silencing::SilencingTest>()
        .check_done()?;
    let me = me(&app, name);
    let (endpoint, hold) = endpoint(&app).await?;
    let room = Room::host(endpoint, me).await.map_err(err)?;
    enter(&app, &mut slot, room, hold, output).await
}

#[tauri::command]
pub async fn join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    ticket: String,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let name = self::name(&name)?;
    // A fixed message, so no part of the ticket, which carries the invite, reaches the UI.
    let parsed = parse_invite(&ticket).map_err(|e| e.to_string())?;
    join(&app, &state, &joining, Door::Ticket(&parsed), name, output).await
}

/// Joins with the invite a link brought, if `id` still names the pending one. The ticket never
/// passed through the webview.
#[tauri::command]
pub async fn join_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    links: State<'_, crate::invite_link::Links>,
    id: u64,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let name = self::name(&name)?;
    let ticket = crate::invite_link::ticket(&links, id)?;
    join(&app, &state, &joining, Door::Ticket(&ticket), name, output).await
}

/// Comes back to a recent room on this device's key, with no invite. A room that cannot take the
/// device back leaves the list, and the error says why.
#[tauri::command]
pub async fn rejoin_room(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    recent: State<'_, Recent>,
    room: String,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let name = self::name(&name)?;
    let gone = || String::from("That room is no longer in your recent rooms.");
    let id = recent::parse_room(&room).ok_or_else(gone)?;
    let visit = recent.find(&room, recent::now_ms()).ok_or_else(gone)?;
    let door = Door::Back(id, visit.contacts());
    join(&app, &state, &joining, door, name, output).await
}

/// What a room on the rail says once its host is no longer there to let this member in.
const SHUT_ROOM: &str = "That room is no longer open to you.";

/// Joins a friend's room from the rail, with no link: the host's gate lets a friend walk in or
/// has them wait for the host, by its own "Friends can walk in". `room` names it as the rail
/// does: the host's device stays in Rust.
#[tauri::command]
pub async fn join_friend_room(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    room: String,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let name = self::name(&name)?;
    join(&app, &state, &joining, Door::Ask(&room), name, output).await
}

/// Joins the room of the friend who invited this member. `id` is the friend's key on the
/// invite's card. A host's invite walks in on the host's key, as [`join_friend_room`] does. A
/// member's joins with the host's code, fetched from that member now, and may have to knock. A
/// join the host never let in leaves the card.
#[tauri::command]
pub async fn join_friend_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    joining: State<'_, Joining>,
    rail: State<'_, Rail>,
    id: String,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let name = self::name(&name)?;
    let invite = rail
        .invite(&id)
        .ok_or_else(|| String::from(crate::friends::invites::NO_INVITE))?;
    let used = || rail.take_invite(invite.from);
    let door = Door::Card(invite, &used);
    join(&app, &state, &joining, door, name, output).await
}

/// Stops the join that is connecting or knocking. The host drops the knock at once.
#[tauri::command]
pub fn cancel_join(joining: State<'_, Joining>) {
    joining.cancel();
}

/// What the lobby shows while the host decides: this device's code, for the host to compare.
#[derive(Serialize, Clone)]
struct Knocking {
    device: String,
}

/// How a join gets in: through an invite link, into a friend's room on its host's key, or back
/// into a recent room on this device's key. `Ask` is the room the rail shows under a key, which
/// becomes `Friend` once there is something to dial. `Card` is a friend's invite, which becomes
/// `Invite` the same way, with what to run once the host lets this member in.
enum Door<'a> {
    Ticket(&'a mosh_engine::RoomTicket),
    Friend(&'a mosh_engine::RoomTicket),
    Ask(&'a str),
    Card(Pending, &'a (dyn Fn() + Send + Sync)),
    Invite(&'a mosh_engine::RoomTicket, &'a (dyn Fn() + Send + Sync)),
    Back(RoomId, Vec<Contact>),
}

/// Connects, and knocks if the host asks first, without the room slot: Leave and Quit stay
/// responsive through a 2-minute knock. The join takes the slot when the host welcomes it.
async fn join(
    app: &AppHandle,
    state: &AppState,
    joining: &Joining,
    door: Door<'_>,
    name: String,
    output: Option<String>,
) -> Result<Joined, JoinFailed> {
    let (id, mut cancelled) = joining.start()?;
    let _unregister = Unregister(joining, id);
    app.state::<crate::silencing::SilencingTest>()
        .check_done()?;
    // A room the user gave up on holds the slot while it closes. Cancel still wins meanwhile.
    if or_cancel(state.0.lock(), &mut cancelled).await?.is_some() {
        return Err(String::from("You are already in a room.").into());
    }
    let dialed;
    // A member's invite needs the host's code from that member, and so does a room the rail
    // shows where a friend is a guest. The lobby asks for it, so this comes before the room's
    // endpoint, which shuts the lobby, and after the join is registered, so Cancel and Quit end
    // a fetch from a friend who is slow to answer.
    let door = match door {
        Door::Card(invite, used) => {
            let rail = app.state::<Rail>();
            let ticket = crate::friends::invites::invite_ticket(&rail, &invite);
            dialed = or_cancel(ticket, &mut cancelled).await??;
            Door::Invite(&dialed, used)
        }
        Door::Ask(room) => {
            let rail = app.state::<Rail>();
            let found = or_cancel(rail.ticket_to_ask(room), &mut cancelled).await?;
            dialed = found.ok_or_else(|| String::from(SHUT_ROOM))?;
            Door::Friend(&dialed)
        }
        door => door,
    };
    // The hold drops with a join that fails, once its endpoint has closed.
    let (endpoint, hold) = endpoint(app).await?;
    let me = me(app, name);
    let room = match door {
        Door::Ticket(ticket) => {
            let device = fingerprint(&PeerId(*endpoint.id().as_bytes()));
            let on_knock = move || {
                let _ = app.emit("room://knocking", Knocking { device });
            };
            join_or_cancel(endpoint, ticket, me, on_knock, cancelled, join_failed).await?
        }
        // The host lets a friend in, has them wait for its Admit, or closes without a word.
        Door::Friend(ticket) => {
            let device = fingerprint(&PeerId(*endpoint.id().as_bytes()));
            let on_knock = move || {
                let _ = app.emit("room://knocking", Knocking { device });
            };
            join_or_cancel(endpoint, ticket, me, on_knock, cancelled, walk_in_failed).await?
        }
        // A host's invite walks in. A member's knocks unless the host's friend rule lets this
        // member walk in.
        Door::Invite(ticket, used) => {
            let device = fingerprint(&PeerId(*endpoint.id().as_bytes()));
            let on_knock = move || {
                let _ = app.emit("room://knocking", Knocking { device });
            };
            join_invited(endpoint, ticket, me, on_knock, cancelled, used).await?
        }
        // Made into `Invite` above.
        Door::Card(..) => return Err(String::from(crate::friends::invites::NO_INVITE).into()),
        Door::Ask(_) => return Err(String::from(SHUT_ROOM).into()),
        Door::Back(id, contacts) => {
            let back = Room::rejoin(endpoint, id, &contacts, me);
            tokio::select! {
                joined = back => joined.map_err(|e| rejoin_failed(app, id, e))?,
                // Dropping the rejoin closes its endpoint.
                _ = &mut cancelled => return Err(String::from(CANCELLED).into()),
            }
        }
    };
    // The slot stays locked while a room the user gave up on closes, so Quit, which takes the
    // lock next, waits for its goodbye.
    let mut slot = state.0.lock().await;
    // A cancel that crossed the host's welcome wins: the user has already gone back.
    if !joining.is(id) || slot.is_some() {
        room.leave().await;
        return Err(String::from(CANCELLED).into());
    }
    match open_pending(joining, id, enter(app, &mut slot, room, hold, output)).await? {
        Some(joined) => Ok(joined),
        None => {
            if let Some(a) = slot.take() {
                close_active(a).await;
            }
            Err(String::from(CANCELLED).into())
        }
    }
}

/// A join on a friend's invite. `used` runs as soon as the host lets this member in, before
/// anything here can still fail: a host has dropped its note of the invite by then.
async fn join_invited(
    endpoint: mosh_engine::Endpoint,
    ticket: &mosh_engine::RoomTicket,
    me: Profile,
    on_knock: impl FnOnce(),
    cancelled: oneshot::Receiver<()>,
    used: impl FnOnce(),
) -> Result<Room, JoinFailed> {
    let room = join_or_cancel(endpoint, ticket, me, on_knock, cancelled, invite_failed).await?;
    used();
    Ok(room)
}

/// Waits for `wait` unless the join is cancelled first.
async fn or_cancel<T>(
    wait: impl std::future::Future<Output = T>,
    cancelled: &mut oneshot::Receiver<()>,
) -> Res<T> {
    tokio::select! {
        biased;
        _ = cancelled => Err(CANCELLED.into()),
        v = wait => Ok(v),
    }
}

/// Opens the room while join `id` still counts as pending, so Cancel, Leave or Quit while it
/// opens still win: then it returns `None`, and the caller closes what `open` made.
async fn open_pending<T>(
    joining: &Joining,
    id: u64,
    open: impl std::future::Future<Output = Res<T>>,
) -> Res<Option<T>> {
    let opened = open.await?;
    Ok(joining.finish(id).then_some(opened))
}

/// A refusal from the host reads as the app's sentence for it. Other errors already end in one
/// of the engine's sentences, or are transport errors.
fn join_error(e: anyhow::Error) -> String {
    match e.downcast_ref::<Reject>() {
        Some(r) => reject_text(r),
        None => err(e),
    }
}

/// A join command's error. `knock_again` is set when the host let the knock time out, so the
/// lobby offers to knock again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinFailed {
    pub message: String,
    pub knock_again: bool,
}

impl From<String> for JoinFailed {
    fn from(message: String) -> Self {
        JoinFailed {
            message,
            knock_again: false,
        }
    }
}

const CANCELLED: &str = "You stopped joining.";

/// The one join that may be connecting or knocking. It holds no room slot until the host
/// welcomes it, so Leave, Quit and an update can cancel it while it waits.
#[derive(Default)]
pub struct Joining {
    next: AtomicU64,
    pending: std::sync::Mutex<Option<(u64, oneshot::Sender<()>)>>,
}

impl Joining {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<(u64, oneshot::Sender<()>)>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the one pending join, or refuses a second.
    pub fn start(&self) -> Res<(u64, oneshot::Receiver<()>)> {
        let mut slot = self.slot();
        if slot.is_some() {
            return Err("You are already joining a room.".into());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (cancel, cancelled) = oneshot::channel();
        *slot = Some((id, cancel));
        Ok((id, cancelled))
    }

    /// Whether `id` is the pending join, not yet cancelled.
    pub fn is(&self, id: u64) -> bool {
        self.slot().as_ref().is_some_and(|(p, _)| *p == id)
    }

    /// Ends the pending join `id` once its room is open. False when it was cancelled.
    pub fn finish(&self, id: u64) -> bool {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|(p, _)| *p == id) {
            *slot = None;
            return true;
        }
        false
    }

    /// Cancels the pending join, if there is one.
    pub fn cancel(&self) -> bool {
        match self.slot().take() {
            Some((_, cancel)) => {
                let _ = cancel.send(());
                true
            }
            None => false,
        }
    }

    pub fn pending(&self) -> bool {
        self.slot().is_some()
    }
}

/// Ends the pending join `id` when the join gives up, whichever way it leaves.
struct Unregister<'a>(&'a Joining, u64);

impl Drop for Unregister<'_> {
    fn drop(&mut self) {
        self.0.finish(self.1);
    }
}

/// Joins through `ticket`, calling `on_knock` once the host puts the join in its waiting list,
/// until `cancel` fires. Dropping the join closes its endpoint, so the host drops the knock at
/// once. `failed` words what went wrong.
async fn join_or_cancel(
    endpoint: mosh_engine::Endpoint,
    ticket: &mosh_engine::RoomTicket,
    me: Profile,
    on_knock: impl FnOnce(),
    mut cancel: oneshot::Receiver<()>,
    failed: fn(anyhow::Error) -> JoinFailed,
) -> Result<Room, JoinFailed> {
    let (knocking, mut knocked) = oneshot::channel();
    let join = Room::join_knocking(endpoint, ticket, me, Some(knocking));
    tokio::pin!(join);
    let mut on_knock = Some(on_knock);
    loop {
        tokio::select! {
            joined = &mut join => return joined.map_err(failed),
            Ok(()) = &mut knocked, if on_knock.is_some() => {
                if let Some(f) = on_knock.take() {
                    f();
                }
            }
            // Dropping the join closes its endpoint, which takes the knock away.
            _ = &mut cancel => return Err(CANCELLED.to_owned().into()),
        }
    }
}

/// A rejoin that cannot work later either takes the room off the list.
fn rejoin_failed(app: &AppHandle, id: RoomId, e: RejoinError) -> JoinFailed {
    app.state::<Recent>()
        .after_rejoin(&recent::room_hex(id), &e, recent::now_ms());
    let message = match &e {
        RejoinError::Refused(r) => reject_text(r),
        e => e.to_string(),
    };
    message.into()
}

/// Keeps the room `session` is in at the front of the recent rooms, as it is now, and returns
/// the members it kept.
fn remember(app: &AppHandle, session: &Session) -> Vec<recent::Member> {
    let room = session.room();
    let now = recent::now_ms();
    let visit = Visit::of(&room.state().borrow(), room.peer(), now);
    let members = visit.members.clone();
    app.state::<Recent>().remember(visit, now);
    members
}

/// Keeps `visit` in the recent rooms while `session` still holds the room slot. Whoever takes
/// the slot keeps or forgets the room as it leaves, and a late state must not undo that.
async fn remember_while_in(app: &AppHandle, session: &Arc<Session>, visit: Visit) {
    let state = app.state::<AppState>();
    let slot = state.0.lock().await;
    if slot
        .as_ref()
        .is_some_and(|a| Arc::ptr_eq(&a.session, session))
    {
        app.state::<Recent>().remember(visit, recent::now_ms());
    }
}

fn join_failed(e: anyhow::Error) -> JoinFailed {
    JoinFailed {
        knock_again: matches!(e.downcast_ref::<Reject>(), Some(Reject::KnockTimeout)),
        message: join_error(e),
    }
}

/// A walk-in that failed. A transport error can name the host's key or addresses, which the page
/// never had, so none goes through.
fn walk_in_failed(e: anyhow::Error) -> JoinFailed {
    let reject = e.downcast_ref::<Reject>();
    let message = if let Some(r) = reject {
        reject_text(r)
    } else if mosh_engine::turned_away(&e) {
        "That room is not letting friends in right now. Ask for an invite link.".into()
    } else if mosh_engine::runs_another_version(&e) {
        "That room runs another version of AudioMosh.".into()
    } else {
        "Could not reach that room. Try again in a moment.".into()
    };
    JoinFailed {
        // A friend who asked and heard nothing from the host in time may ask again.
        knock_again: matches!(reject, Some(Reject::KnockTimeout)),
        message,
    }
}

/// As [`walk_in_failed`], but a host that turns an invited friend away holds no invite for them
/// any more.
fn invite_failed(e: anyhow::Error) -> JoinFailed {
    if mosh_engine::turned_away(&e) {
        return String::from(crate::friends::invites::DEAD_INVITE).into();
    }
    walk_in_failed(e)
}

/// What a reloaded UI needs to pick the room up again.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resumed {
    #[serde(flatten)]
    joined: Joined,
    handoff: Vec<HandoffView>,
    /// What the room's shares play, and the switch on each of this member's shares.
    playing: Vec<crate::playing::SongView>,
    show_playing: Vec<crate::playing::ShowView>,
    /// How far each share has played, as of now.
    progress: Vec<crate::progress::ProgressView>,
    hearing: crate::hearing::HearView,
}

#[tauri::command]
pub async fn current_room(state: State<'_, AppState>) -> Res<Option<Resumed>> {
    let (mut resumed, shown) = {
        let slot = state.0.lock().await;
        let Some(a) = slot.as_ref() else {
            return Ok(None);
        };
        let shown = a.session.room().playing().borrow().clone();
        (resumed(a), shown)
    };
    // Encoding the art takes a moment, so other commands need not wait for it.
    resumed.playing = crate::playing::current(shown).await;
    Ok(Some(resumed))
}

/// The room for a page that reloaded, songs aside.
fn resumed(a: &Active) -> Resumed {
    let s = &a.session;
    let room = with_links(
        room_view(
            &s.room().state().borrow(),
            s.room().me(),
            &s.room().looks().borrow(),
            s.room().host_speaks(),
        ),
        s,
    );
    Resumed {
        joined: Joined { room },
        handoff: handoff::status(&a.handoff),
        playing: Vec::new(),
        show_playing: crate::playing::status(&a.watcher),
        progress: crate::progress::views(&s.room().progress().borrow()),
        hearing: (&*s.hear_with_room().borrow()).into(),
    }
}

async fn close_active(a: Active) {
    a.watcher.close();
    for t in &a.tasks {
        t.abort();
    }
    for t in a.tasks {
        let _ = t.await;
    }
    // Together, so the app's exit budget covers both: the restores take milliseconds.
    tokio::join!(a.handoff.close(), Session::close_shared(a.session));
    // Only now, with the room closed, may the lobby open again.
    drop(a.hold);
}

/// Leaves the room without touching the recent rooms, as tests do.
#[cfg(test)]
async fn close_room(state: &AppState) {
    let taken = state.0.lock().await.take();
    if let Some(a) = taken {
        close_active(a).await;
    }
}

#[derive(Serialize, Clone)]
struct Ended {
    reason: EndReason,
    detail: String,
}

/// Why a room ended for this member, as the page gets it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum EndReason {
    /// The host removed this member.
    Kicked,
    /// The host ended the room for everyone.
    Ended,
    /// The connection or the search for the room failed.
    Disconnected,
}

impl EndReason {
    /// A host that removed this member, or ended the room, leaves nothing to rejoin, so Recent
    /// rooms forgets the room. A member that only lost the connection can still come back.
    fn forgets_room(self) -> bool {
        matches!(self, EndReason::Kicked | EndReason::Ended)
    }
}

/// A host hands the room to the next member in line, unless `end_for_everyone` is set.
#[tauri::command]
pub async fn leave_room(
    app: AppHandle,
    state: State<'_, AppState>,
    end_for_everyone: Option<bool>,
) -> Res<()> {
    app.state::<Joining>().cancel();
    // The slot goes first, so the state task can no longer keep a room this forgets.
    let taken = state.0.lock().await.take();
    if let Some(a) = taken {
        if end_for_everyone == Some(true) {
            let room = a.session.room();
            room.end_on_leave(true);
            let id = recent::room_hex(room.state().borrow().id);
            app.state::<Recent>().forget(&id, recent::now_ms());
        } else {
            remember(&app, &a.session);
        }
        // The page goes to the lobby itself once this returns. An event here could arrive after
        // the page had entered a newer room, and send that room to the lobby.
        close_active(a).await;
    }
    Ok(())
}

/// Leaves the room as the app exits, as Leave does: the room stays in the recent rooms, and a
/// host hands it to the next member in line.
pub async fn close_room_on_exit(app: &AppHandle, state: &AppState) {
    let taken = state.0.lock().await.take();
    if let Some(a) = taken {
        remember(app, &a.session);
        close_active(a).await;
    }
}

/// Acts only while `session` still holds the slot, so a room the user already left never ends twice.
async fn room_ended(app: &AppHandle, session: &Arc<Session>, reason: EndReason, detail: String) {
    let state = app.state::<AppState>();
    let taken = {
        let mut g = state.0.lock().await;
        if g.as_ref().is_some_and(|a| Arc::ptr_eq(&a.session, session)) {
            g.take()
        } else {
            None
        }
    };
    if let Some(a) = taken {
        if reason.forgets_room() {
            let id = recent::room_hex(a.session.room().state().borrow().id);
            app.state::<Recent>().forget(&id, recent::now_ms());
        } else {
            remember(app, &a.session);
        }
        let _ = app.emit("room://ended", Ended { reason, detail });
        // `close_active` aborts and awaits `a.tasks`, this task among them, so it runs on its own task.
        spawn(close_active(a));
    }
}

#[derive(Serialize, Clone)]
struct Rejected {
    message: String,
}

/// Another member favorited this member's song on stage. A peer's name and a title the room holds.
#[derive(Serialize, Clone)]
struct Loved {
    name: String,
    title: String,
}

/// Another member hosts the room now. Names are a peer's words.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct HostChanged {
    from: Option<String>,
    to: String,
    to_me: bool,
    how: HowView,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum HowView {
    Left,
    Lost,
    Stayed,
}

impl From<Handover> for HowView {
    fn from(how: Handover) -> HowView {
        match how {
            Handover::Left => HowView::Left,
            Handover::Lost => HowView::Lost,
            Handover::Stayed => HowView::Stayed,
        }
    }
}

/// Names the link of my queued download on stage, for the heart, and the key of each of my
/// entries that has a link, for its Keep button.
// shortcut: a download listed since the last state shows no link and no key until the next
// state; `enqueue_url` emits the room again once it queues one. Read them on the queue's
// mapping instead if a row ever shows wrong for it.
fn with_links(mut view: RoomView, session: &Session) -> RoomView {
    let me = session.room().me();
    for q in view.queue.iter_mut().filter(|q| q.owner == me.0) {
        // Not `queued_download`: it reads the room state, which `enter` and `resumed` borrow here.
        q.keep_key = session
            .entry_origin(q.id)
            .filter(|link| MediaUrl::parse(link).is_ok())
            .map(|link| crate::favorites::link_key(&link));
    }
    view.stage_link = my_queued_entry(&view)
        .and_then(|id| session.entry_origin(id))
        .map(|url| crate::favorites::link_key(&url));
    view
}

fn my_queued_entry(view: &RoomView) -> Option<u32> {
    view.seats
        .iter()
        .map(|seat| &seat.playing)
        .find(|np| np.role == RoleView::Owner && np.kind == StageKindView::Queued)
        .and_then(|np| np.entry)
}

/// Sends the room as it is now, with the links and keys only this machine knows.
fn emit_room(app: &AppHandle, session: &Session) {
    let room = session.room();
    let view = room_view(
        &room.state().borrow(),
        room.me(),
        &room.looks().borrow(),
        room.host_speaks(),
    );
    let _ = app.emit("room://state", with_links(view, session));
}

/// Tells the UI who hosts now. Invites die with the host that made them, so a member that took
/// over starts with none and makes its own from the header.
async fn host_changed(
    app: &AppHandle,
    session: &Arc<Session>,
    from: Option<String>,
    how: Handover,
) {
    let room = session.room();
    let visit = Visit::of(&room.state().borrow(), room.peer(), recent::now_ms());
    remember_while_in(app, session, visit).await;
    let (to, to_me) = {
        let s = room.state();
        let s = s.borrow();
        let to = s.members.get(&s.host).map(|m| m.name.clone());
        (to.unwrap_or_default(), s.host == room.me())
    };
    let _ = app.emit(
        "room://host-changed",
        HostChanged {
            from,
            to,
            to_me,
            how: how.into(),
        },
    );
}

/// Stops reading the player of a share whose capture stopped on its own, once the room no longer
/// lists it. Under the share lock, and only while the room still does not list it, so a new share
/// that took the id since keeps its own reading. `me` finds this member whatever its index.
async fn untrack_stopped(
    mut state: watch::Receiver<RoomState>,
    me: PeerId,
    source: SourceId,
    watcher: Arc<Watcher>,
    share_lock: Arc<Mutex<()>>,
) {
    let listed = |s: &RoomState| {
        s.members
            .values()
            .any(|m| m.peer == me && m.sources.contains_key(&source))
    };
    let gone = state.wait_for(|s| !listed(s));
    if !matches!(tokio::time::timeout(UNTRACK_WAIT, gone).await, Ok(Ok(_))) {
        return;
    }
    let _one_at_a_time = share_lock.lock().await;
    if !listed(&state.borrow()) {
        watcher.untrack(source);
    }
}

/// How long a stopped share waits for the room to drop it before its reading is left to the next
/// share of that id.
const UNTRACK_WAIT: Duration = Duration::from_secs(5);

#[derive(Serialize, Clone)]
struct ShareStopped {
    source: u8,
    reason: String,
}

/// `kept`: the members the recent rooms hold for this room.
fn forward(
    app: &AppHandle,
    session: &Arc<Session>,
    watcher: &Arc<Watcher>,
    share_lock: &Arc<Mutex<()>>,
    mut kept: Vec<recent::Member>,
) -> Vec<JoinHandle<()>> {
    let state = spawn({
        let (app, session) = (app.clone(), session.clone());
        async move {
            let mut rx = session.room().state();
            let mut looks = session.room().looks();
            loop {
                // A guest that follows the room to a new host can get a new index.
                let room = session.room();
                let (view, visit) = {
                    let s = rx.borrow_and_update();
                    (
                        room_view(
                            &s,
                            room.me(),
                            &looks.borrow_and_update(),
                            room.host_speaks(),
                        ),
                        Visit::of(&s, room.peer(), recent::now_ms()),
                    )
                };
                let _ = app.emit("room://state", with_links(view, &session));
                // Who is in the room changed: keep it as it is now, so a host who entered alone
                // has the room once someone joins, and a crash leaves it as it last was.
                if visit.members != kept {
                    kept = visit.members.clone();
                    remember_while_in(&app, &session, visit).await;
                }
                // The view shows each member's looks too, so a change to them is a new view.
                let ended = tokio::select! {
                    r = rx.changed() => r.is_err(),
                    r = looks.changed() => r.is_err(),
                };
                if ended {
                    return;
                }
            }
        }
    });
    let events = spawn({
        let (app, session) = (app.clone(), session.clone());
        async move {
            loop {
                match session.room().next_event().await {
                    Some(RoomEvent::Rejected(r)) => {
                        let _ = app.emit(
                            "room://rejected",
                            Rejected {
                                message: reject_text(&r),
                            },
                        );
                    }
                    Some(RoomEvent::HostChanged { from, how }) => {
                        host_changed(&app, &session, from, how).await;
                    }
                    Some(RoomEvent::Loved { name, title }) => {
                        let _ = app.emit("room://loved", Loved { name, title });
                    }
                    Some(RoomEvent::FriendJoined { discord, device }) => {
                        crate::friends_door::joined(&app, discord, device);
                    }
                    Some(RoomEvent::FriendHere { discord, device }) => {
                        crate::friends_door::here(&app, discord, device);
                    }
                    Some(RoomEvent::Reconnecting) => {
                        let _ = app.emit("room://reconnecting", true);
                    }
                    Some(RoomEvent::Reconnected) => {
                        let _ = app.emit("room://reconnecting", false);
                    }
                    Some(RoomEvent::AdmitFailed { name, reason }) => {
                        let _ = app.emit(
                            "room://rejected",
                            Rejected {
                                message: format!("{name} could not join. {}", reject_text(&reason)),
                            },
                        );
                    }
                    Some(RoomEvent::Pressed {
                        key,
                        action,
                        result,
                    }) => {
                        let _ = app.emit("room://pressed", pressed_view(key, action, result));
                    }
                    Some(RoomEvent::Kicked) => {
                        return room_ended(&app, &session, EndReason::Kicked, String::new()).await;
                    }
                    Some(RoomEvent::Ended) => {
                        return room_ended(&app, &session, EndReason::Ended, String::new()).await;
                    }
                    Some(RoomEvent::Disconnected(why)) => {
                        return room_ended(&app, &session, EndReason::Disconnected, why).await;
                    }
                    None => {
                        return room_ended(
                            &app,
                            &session,
                            EndReason::Disconnected,
                            "The room closed.".into(),
                        )
                        .await;
                    }
                }
            }
        }
    });
    let stopped = spawn({
        let (app, session) = (app.clone(), session.clone());
        let (watcher, share_lock) = (watcher.clone(), share_lock.clone());
        async move {
            // Dropped with this task when the room closes, which ends the waits in it.
            let mut untracking = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    s = session.next_stopped() => {
                        let _ = app.emit(
                            "share://stopped",
                            ShareStopped {
                                source: s.source.0,
                                reason: s.reason,
                            },
                        );
                        untracking.spawn(untrack_stopped(
                            session.room().state(),
                            session.room().peer(),
                            s.source,
                            watcher.clone(),
                            share_lock.clone(),
                        ));
                    }
                    Some(_) = untracking.join_next() => {}
                }
            }
        }
    });
    let gate = spawn(crate::invites::follow(app.clone(), session.clone()));
    let friends = spawn(crate::friends_door::follow(app.clone(), session.clone()));
    let levels = crate::levels::follow(app, session);
    let invitable = spawn(crate::friends::invites::follow_room(
        app.clone(),
        session.clone(),
    ));
    let members = spawn(crate::member_invite::follow(app.clone(), session.clone()));
    vec![
        state, events, stopped, gate, friends, levels, invitable, members,
    ]
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ShareSpec {
    Apps { apps: Vec<AppPick> },
    Everything,
    Device { device: Option<String> },
    Tone { hz: f32 },
}

/// An app as the share sheet lists it. `binary` is `None` when the system names none.
#[derive(Deserialize)]
pub struct AppPick {
    pub(crate) name: String,
    binary: Option<String>,
}

/// Each app matches by its name, and by its binary only when it has a real one.
pub(crate) fn app_matches(apps: Vec<AppPick>) -> Res<Vec<AppMatch>> {
    let mut matches = Vec::new();
    for a in apps {
        text("An app name", &a.name)?;
        matches.push(AppMatch::Name(a.name));
        if let Some(b) = a.binary.filter(|b| !b.is_empty()) {
            text("An app binary", &b)?;
            matches.push(AppMatch::Binary(b));
        }
    }
    Ok(matches)
}

/// An app the player list knows by its name or its binary.
fn music_player(name: &str, binary: Option<&str>) -> bool {
    known_player(&AppMatch::Name(name.into()))
        || binary.is_some_and(|b| known_player(&AppMatch::Binary(b.into())))
}

/// Whether a music player is all an app share picks: "Show what's playing" starts on only then.
fn only_music_players(apps: &[AppPick]) -> bool {
    apps.iter()
        .all(|a| music_player(&a.name, a.binary.as_deref()))
}

impl ShareSpec {
    /// "Show what's playing" for a share that does not say: on for an app share of music
    /// players only, off for everything else. A browser or a video player would show whatever
    /// its tab or file is called, and a share of everything could show any of them.
    fn shows_playing(&self) -> bool {
        matches!(self, ShareSpec::Apps { apps } if !apps.is_empty() && only_music_players(apps))
    }

    fn input(self) -> Res<(SourceInput, SourceKind)> {
        Ok(match self {
            ShareSpec::Apps { apps } => {
                if apps.is_empty() || apps.len() > MAX_APPS {
                    return Err(format!("Pick 1 to {MAX_APPS} apps."));
                }
                (
                    SourceInput::Capture(CaptureTarget::Apps(app_matches(apps)?)),
                    SourceKind::Apps,
                )
            }
            ShareSpec::Everything => (
                SourceInput::Capture(CaptureTarget::EverythingExcept(
                    capture::default_exclusions(),
                )),
                SourceKind::System,
            ),
            ShareSpec::Device { device } => {
                if let Some(d) = &device {
                    text("The input device", d)?;
                }
                (
                    SourceInput::Capture(CaptureTarget::Device(device)),
                    SourceKind::Device,
                )
            }
            ShareSpec::Tone { hz } => {
                if !(1.0..=21_845.0).contains(&hz) {
                    return Err("The tone must be between 1 Hz and 21845 Hz.".into());
                }
                (SourceInput::Tone { hz }, SourceKind::Device)
            }
        })
    }
}

/// `handoff` is "When someone else takes the stage" and `show_playing` is "Show what's playing",
/// both for an app share or a share of everything. `None` picks the default.
#[tauri::command]
pub async fn share(
    state: State<'_, AppState>,
    settings: State<'_, crate::settings::SettingsStore>,
    spec: ShareSpec,
    label: String,
    handoff: Option<PolicyName>,
    show_playing: Option<bool>,
    silencing: State<'_, crate::silencing::SilencingTest>,
) -> Res<u8> {
    // Friends would hear the test turn the player down and up.
    silencing.check_done()?;
    let guests = || settings.get().room_control;
    share_in(&state, spec, label, handoff, show_playing, guests).await
}

/// `guests` is "Let the room control my player", read once no other share is starting.
async fn share_in(
    state: &AppState,
    spec: ShareSpec,
    label: String,
    handoff: Option<PolicyName>,
    show_playing: Option<bool>,
    guests: impl FnOnce() -> bool,
) -> Res<u8> {
    let label = label.trim().to_owned();
    if !valid_label(&label) {
        return Err(
            "The label must be 1 to 64 characters, with no control or text direction characters."
                .into(),
        );
    }
    let show = show_playing.unwrap_or_else(|| spec.shows_playing());
    let (input, kind) = spec.input()?;
    let (session, lock) = current(state).await?;
    let hand = current_handoff(state).await?;
    let watcher = current_watcher(state).await?;
    let target = match &input {
        SourceInput::Capture(c) => Target::of(c),
        SourceInput::Tone { .. } => None,
    };
    let policy = match (&target, handoff) {
        (Some(t), asked) => Some(handoff::policy_for(hand.support(t), asked)?),
        (None, None | Some(PolicyName::Off)) => None,
        (None, Some(_)) => return Err("This share has no app to pause or mute.".into()),
    };
    if target.is_none() && show_playing == Some(true) {
        return Err("This share has no player to show.".into());
    }
    let _one_at_a_time = lock.lock().await;
    let me = session.room().me();
    let id = {
        let room = session.room().state();
        let room = room.borrow();
        let used = room.members.get(&me).map(|m| &m.sources);
        (0..MAX_SOURCES_PER_MEMBER as u8)
            .find(|i| used.is_none_or(|u| !u.contains_key(&SourceId(*i))))
            .ok_or("You are sharing 8 sources already. Stop one first.")?
    };
    // A share of this id that stopped on its own may still be read: its song must never land on
    // this one, whatever this one is.
    watcher.untrack(SourceId(id));
    session
        .publish(
            SourceId(id),
            SourceInfo {
                label,
                kind,
                remote: Remote {
                    can: Default::default(),
                    guests: guests(),
                },
            },
            input,
        )
        .await
        .map_err(err)?;
    if let Some(target) = target {
        watcher.track(SourceId(id), target.clone(), show);
        if let Some(policy) = policy {
            hand.track(SourceId(id), target, policy);
        }
    }
    Ok(id)
}

#[tauri::command]
pub async fn stop_share(state: State<'_, AppState>, source: u8) -> Res<()> {
    if usize::from(source) >= MAX_SOURCES_PER_MEMBER {
        return Err("No such source.".into());
    }
    let (session, lock) = current(&state).await?;
    let hand = current_handoff(&state).await?;
    let watcher = current_watcher(&state).await?;
    let _one_at_a_time = lock.lock().await;
    let stopped = session.unpublish(SourceId(source)).await.map_err(err);
    // Unpublishing cleared the song in the room.
    watcher.untrack(SourceId(source));
    // After the share stops, so the room never hears the app come back.
    hand.untrack(SourceId(source)).await;
    stopped
}

pub(crate) const MAX_PATH_CHARS: usize = 4096;

pub(crate) fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A path from the file dialog or a drop. The webview could send anything, so only an absolute
/// path to a regular file passes: a folder is a mistake to explain, and a FIFO would hang its reader.
pub(crate) fn local_file(path: &str) -> Res<PathBuf> {
    if path.is_empty() || path.chars().count() > MAX_PATH_CHARS || path.contains('\0') {
        return Err("not a usable file path".into());
    }
    let p = PathBuf::from(path);
    let name = file_name(&p);
    if !p.is_absolute() {
        return Err(format!("{name}: not a full file path"));
    }
    let meta = std::fs::metadata(&p).map_err(|e| format!("{name}: cannot read the file: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{name} is a folder. Add audio files, not folders."));
    }
    if !meta.is_file() {
        return Err(format!("{name}: not a regular file"));
    }
    Ok(p)
}

/// Queues files from this machine, one at a time, in the order given. Returns one readable line per
/// file that did not queue, so an empty list means all did. The paths stay on this machine.
#[tauri::command]
pub async fn enqueue_files(state: State<'_, AppState>, paths: Vec<String>) -> Res<Vec<String>> {
    enqueue_paths(&state, paths).await
}

async fn enqueue_paths(state: &AppState, paths: Vec<String>) -> Res<Vec<String>> {
    enqueue_items(state, paths.into_iter().map(Item::Path).collect(), None).await
}

/// Queues library entries, one at a time, in the order given, like files. Returns one readable
/// line per entry that did not queue.
pub(crate) async fn enqueue_library(
    state: &AppState,
    library: &Library,
    ids: Vec<u64>,
) -> Res<Vec<String>> {
    let items = ids.into_iter().map(Item::Library).collect();
    enqueue_items(state, items, Some(library)).await
}

/// What a batch queues: a file the local user picked, or a library entry.
enum Item {
    Path(String),
    Library(u64),
}

/// Stops once the user leaves the room, the queue or the user's share of it is full, or the host
/// fails to list an entry, and reports each item left as not added. Otherwise a dead room would
/// hold the batch for 5 s per item, and the old session would go on queuing in a room the user
/// already left.
async fn enqueue_items(
    state: &AppState,
    items: Vec<Item>,
    library: Option<&Library>,
) -> Res<Vec<String>> {
    if items.len() > MAX_QUEUE {
        return Err(format!("Add at most {MAX_QUEUE} songs at a time."));
    }
    let (session, _) = current(state).await?;
    // The library's lock can wait on a save, so its titles come in one blocking call.
    let ids: Vec<u64> = items
        .iter()
        .filter_map(|i| match i {
            Item::Library(id) => Some(*id),
            Item::Path(_) => None,
        })
        .collect();
    let titles = match library {
        Some(l) if !ids.is_empty() => {
            let l = l.clone();
            blocking(move || l.titles(&ids)).await?
        }
        _ => std::collections::HashMap::new(),
    };
    let name_of = |item: &Item| match item {
        Item::Path(p) => file_name(Path::new(p)),
        Item::Library(id) => titles.get(id).cloned().unwrap_or_else(|| "A song".into()),
    };
    let not_added = |item: &Item| format!("{}: not added", name_of(item));
    let mut failed = Vec::new();
    let mut rest = items.into_iter();
    for item in rest.by_ref() {
        // Leave and a lost connection take this session out of the slot.
        let here = state
            .0
            .lock()
            .await
            .as_ref()
            .is_some_and(|a| Arc::ptr_eq(&a.session, &session));
        if !here {
            failed.push(not_added(&item));
            break;
        }
        let name = name_of(&item);
        let queued = match item {
            Item::Path(path) => match blocking(move || local_file(&path)).await? {
                Ok(p) => Ok(session.enqueue(p).await),
                Err(msg) => Err(msg),
            },
            Item::Library(id) => {
                let lib = library.ok_or("no library")?.clone();
                match blocking(move || lib.track(id)).await? {
                    Ok(track) => Ok(session.enqueue_kept(track).await.map(drop)),
                    Err(msg) => Err(msg),
                }
            }
        };
        let outcome = match queued {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err((
                format!("{name}: {}", cause(&e)),
                e.is::<NotListed>() || e.is::<Reject>(),
            )),
            Err(msg) => Err((msg, false)),
        };
        if let Err((line, stop)) = outcome {
            failed.push(line);
            if stop {
                break;
            }
        }
    }
    failed.extend(rest.map(|i| not_added(&i)));
    Ok(failed)
}

/// The cause alone: `enqueue` wraps it in "cannot queue <what>".
fn cause(e: &anyhow::Error) -> String {
    e.chain()
        .nth(1)
        .map_or_else(|| e.to_string(), ToString::to_string)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchProgressView {
    title: Option<String>,
    bytes: u64,
}

/// The paste box updates this often while a link downloads, not at every chunk.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
static NEXT_FETCH: AtomicU64 = AtomicU64::new(0);

/// Queues a pasted link. Only this machine fetches it, and the URL never goes on the wire: the
/// track downloads and is queued like a local file. A link the library already holds queues its
/// kept file with no download. With "Save every download to my library" on, a new download
/// goes into the library, else it is temporary. Returns its title.
#[tauri::command]
pub async fn enqueue_url(
    app: AppHandle,
    state: State<'_, AppState>,
    tools: State<'_, crate::tools::ManagedTools>,
    library: State<'_, Library>,
    url: String,
) -> Res<String> {
    queue_link(&app, &state, &tools, &library, &url).await
}

/// What `enqueue_url` does, for a link the paste box or a favorite names: progress goes out as
/// `queue://fetch`.
pub(crate) async fn queue_link(
    app: &AppHandle,
    state: &AppState,
    tools: &crate::tools::ManagedTools,
    library: &Library,
    url: &str,
) -> Res<String> {
    let page = MediaUrl::parse(url).is_ok_and(|u| u.route() == Route::Site);
    let emitter = app.clone();
    let report = move |p: FetchProgressView| {
        let _ = emitter.emit("queue://fetch", p);
    };
    let settings = app.state::<crate::settings::SettingsStore>().get();
    let links = Links {
        library: Some(library),
        keep: settings.keep_downloads,
    };
    let opts = FetchOptions {
        sign_in: settings.sign_in(),
        ..tools.fetch_options()
    };
    let queued = enqueue_link(state, url, &opts, links, report).await;
    if queued.is_ok() {
        // The room view that listed the entry went out before the queue mapped it: send its key.
        if let Ok(session) = current_session(state).await {
            emit_room(app, &session);
        }
    }
    // A link to a page used yt-dlp, maybe AudioMosh's: check for a newer one while nothing runs.
    if page {
        tools.check_for_updates(app);
    }
    queued
}

/// Stops the link being fetched. Nothing has been queued yet, so nothing is left behind.
#[tauri::command]
pub async fn cancel_url(state: State<'_, AppState>) -> Res<()> {
    cancel_link(&state).await;
    Ok(())
}

async fn cancel_link(state: &AppState) {
    if let Some(f) = state.0.lock().await.as_mut().and_then(|a| a.fetch.take()) {
        let _ = f.cancel.send(());
    }
}

/// Where a link's download goes: the library to look in first, and whether to keep it there.
#[derive(Clone, Copy, Default)]
struct Links<'a> {
    library: Option<&'a Library>,
    keep: bool,
}

/// One link at a time per room. The download is the slow part, so it runs before the entry is
/// queued: only the member who pasted waits, and the room never waits on a server mid-track. A
/// link the library holds skips the download.
async fn enqueue_link(
    state: &AppState,
    url: &str,
    opts: &FetchOptions,
    links: Links<'_>,
    mut report: impl FnMut(FetchProgressView) + Send,
) -> Res<String> {
    let url = MediaUrl::parse(url).map_err(err)?;
    if let Some(lib) = links.library {
        let session = current_session(state).await?;
        let (lib, u) = (lib.clone(), url.clone());
        if let Some(track) = blocking(move || lib.find_link(&u)).await? {
            return session.enqueue_kept(track).await.map_err(|e| cause(&e));
        }
    }
    let id = NEXT_FETCH.fetch_add(1, Ordering::Relaxed);
    let (tx, cancelled) = oneshot::channel();
    let session = {
        let mut g = state.0.lock().await;
        let a = g.as_mut().ok_or("You are not in a room.")?;
        if a.fetch.as_ref().is_some_and(|f| !f.cancel.is_closed()) {
            return Err("A link is still being added. Wait for it, or cancel it.".into());
        }
        // The queue would refuse the track, so do not download it first.
        let room = a.session.room();
        may_enqueue(&room.state().borrow(), room.me()).map_err(|r| reject_text(&r))?;
        a.fetch = Some(Fetching { id, cancel: tx });
        a.session.clone()
    };
    let mut last: Option<(Instant, Option<String>)> = None;
    let progress = |p: &Progress| {
        let now = Instant::now();
        let due = last.as_ref().is_none_or(|(at, title)| {
            *title != p.title || now.duration_since(*at) >= PROGRESS_EVERY
        });
        if due {
            last = Some((now, p.title.clone()));
            report(FetchProgressView {
                title: p.title.clone(),
                bytes: p.bytes,
            });
        }
    };
    let fetched = tokio::select! {
        r = fetch(&url, opts, progress) => r.map_err(err),
        // A send is the cancel button. A dropped sender is the room closing.
        c = cancelled => Err(if c.is_ok() { "Cancelled." } else { "You left the room." }.into()),
    };
    let here = {
        let mut g = state.0.lock().await;
        match g.as_mut() {
            Some(a) if Arc::ptr_eq(&a.session, &session) => {
                if a.fetch.as_ref().is_some_and(|f| f.id == id) {
                    a.fetch = None;
                }
                true
            }
            _ => false,
        }
    };
    let fetched = fetched?;
    if !here {
        return Err("You left the room.".into());
    }
    let kept = match links.library.filter(|_| links.keep) {
        Some(lib) => {
            let (lib, u) = (lib.clone(), url.clone());
            blocking(move || lib.keep(fetched, &u, crate::recent::now_ms())).await?
        }
        None => Kept::Temporary(fetched),
    };
    match kept {
        Kept::Track(track) => session.enqueue_kept(track).await,
        Kept::Temporary(fetched) => session.enqueue_fetched(fetched).await,
        Kept::Failed(why) => return Err(why),
    }
    .map_err(|e| cause(&e))
}

/// Sets this device's level for the stage, in every mode, 0 to 200 percent, and keeps it in
/// settings. It plays at once and never goes on the wire.
#[tauri::command]
pub async fn set_stage_level(
    app: AppHandle,
    store: State<'_, crate::settings::SettingsStore>,
    level: u16,
) -> Res<()> {
    let mut settings = store.get();
    settings.stage_level = u32::from(level);
    store.set(settings)?;
    apply_stage_level(&app);
    Ok(())
}

/// Moves what this member hears of the stage, in ms, and keeps it in settings. A command of its
/// own, like [`set_stage_level`], because the slider sends it while it moves.
#[tauri::command]
pub async fn set_nudge(
    app: AppHandle,
    store: State<'_, crate::settings::SettingsStore>,
    ms: crate::settings::Nudge,
) -> Res<()> {
    let mut settings = store.get();
    settings.nudge_ms = ms;
    store.set(settings)?;
    apply_network(&app);
    Ok(())
}

#[tauri::command]
pub async fn set_output(state: State<'_, AppState>, device: Option<String>) -> Res<()> {
    let out = output(device)?;
    let (session, _) = current(&state).await?;
    session.set_output(out).await.map_err(err)
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum IntentSpec {
    /// Every mode but round robin, which starts with `SetTurns`. Any member's, until the host
    /// locks the mode.
    SetMode {
        mode: RoomMode,
    },
    /// Host only: whether the host alone changes the mode.
    SetModeLock {
        locked: bool,
    },
    TakeStage {
        member: u8,
        source: u8,
    },
    Vote {
        key: Option<KeyView>,
    },
    Skip {
        id: u32,
    },
    /// Host only: who takes over when the host leaves. `None` goes back to join order.
    SetHeir {
        member: Option<u8>,
    },
    RemoveQueued {
        id: u32,
    },
    /// The host, or the entry's owner onto one of their own entries, on a host from
    /// `audiomosh/29`: entry `id` takes the place entry `to` holds.
    MoveQueued {
        id: u32,
        to: u32,
    },
    /// The entry's owner or the host: whether it plays again.
    SetRepeat {
        id: u32,
        repeat: RepeatView,
    },
    /// How it sounds. Every member for an entry that plays now, its owner or the host for one
    /// that waits.
    SetEffects {
        id: u32,
        effects: EffectsView,
    },
    /// Multi: the seat's member or the host takes the seat off stage.
    LeaveStage {
        member: u8,
        source: u8,
    },
    /// Multi: any member sets a seat's level, which everyone hears, 0 to 100.
    SetSeatLevel {
        member: u8,
        source: u8,
        level: u8,
    },
    /// Round robin plays `rule`, from the next round when it already does. Any member's, until
    /// the host locks the mode.
    SetTurns {
        rule: RuleView,
    },
    /// The member on turn, or the host, ends the turn.
    PassTurn,
}

fn turn_rule(rule: RuleView, session: &Session) -> Res<TurnRule> {
    let rule = TurnRule::from(rule);
    let members: Vec<MemberIdx> = session
        .room()
        .state()
        .borrow()
        .members
        .keys()
        .copied()
        .collect();
    rule.check(&members)
        .map_err(|_| reject_text(&Reject::BadTurns))?;
    Ok(rule)
}

#[tauri::command]
pub async fn room_intent(state: State<'_, AppState>, intent: IntentSpec) -> Res<()> {
    let intent = match intent {
        IntentSpec::SetMode { mode } => Intent::SetMode(mode.kind()?),
        IntentSpec::SetModeLock { locked } => Intent::SetModeLock(locked),
        IntentSpec::TakeStage { member, source } => {
            Intent::TakeStage(KeyView { member, source }.into())
        }
        IntentSpec::Vote { key } => Intent::Vote(key.map(Into::into)),
        IntentSpec::Skip { id } => Intent::Skip(id),
        IntentSpec::RemoveQueued { id } => Intent::RemoveQueued(id),
        IntentSpec::MoveQueued { id, to } => Intent::MoveQueued { id, to },
        IntentSpec::SetHeir { member } => Intent::SetHeir(member.map(MemberIdx)),
        IntentSpec::SetRepeat { id, repeat } => {
            let repeat = Repeat::from(repeat);
            if !repeat.is_valid() {
                return Err(reject_text(&Reject::BadRepeat));
            }
            Intent::SetRepeat { id, repeat }
        }
        IntentSpec::SetEffects { id, effects } => {
            let effects = Effects::from(effects);
            if !effects.is_valid() {
                return Err(reject_text(&Reject::BadEffects));
            }
            Intent::SetEffects { id, effects }
        }
        IntentSpec::SetTurns { rule } => {
            let (session, _) = current(&state).await?;
            let rule = turn_rule(rule, &session)?;
            session.room().set_turns(rule);
            return Ok(());
        }
        IntentSpec::PassTurn => Intent::PassTurn,
        IntentSpec::LeaveStage { member, source } => {
            Intent::LeaveStage(KeyView { member, source }.into())
        }
        IntentSpec::SetSeatLevel {
            member,
            source,
            level,
        } => Intent::SetSeatLevel {
            key: KeyView { member, source }.into(),
            level: level.min(MAX_SEAT_LEVEL),
        },
    };
    let (session, _) = current(&state).await?;
    session.room().intent(intent);
    Ok(())
}

#[tauri::command]
pub async fn kick(state: State<'_, AppState>, member: u8) -> Res<()> {
    let (session, _) = current(&state).await?;
    session.room().kick(MemberIdx(member)).map_err(err)
}

#[tauri::command]
pub async fn transfer_host(state: State<'_, AppState>, member: u8) -> Res<()> {
    let (session, _) = current(&state).await?;
    let (room, to) = (session.room(), MemberIdx(member));
    let name = room
        .state()
        .borrow()
        .members
        .get(&to)
        .map(|m| m.name.clone());
    room.transfer(to)
        .await
        .map_err(|e| match e.downcast_ref::<TransferError>() {
            Some(t) => {
                let away = room.state().borrow().members.get(&to).map(|m| m.is_away());
                transfer_text(t, name.as_deref(), away)
            }
            None => err(e),
        })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatsView {
    member: u8,
    source: u8,
    received: u64,
    lost: u64,
    late: u64,
    underruns: u64,
    error_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DropsView {
    malformed: u64,
    unpublished: u64,
    rate_limited: u64,
    send_failed: u64,
    local_full: u64,
    intents_rate_limited: u64,
    bubbles_hushed: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsView {
    packets_sent: u64,
    packets_received: u64,
    underruns: u64,
    streams: Vec<StreamStatsView>,
    drops: DropsView,
}

#[tauri::command]
pub async fn stats(state: State<'_, AppState>) -> Res<StatsView> {
    let (session, _) = current(&state).await?;
    let s = session.stats();
    let streams: Vec<StreamStatsView> = s
        .streams
        .iter()
        .map(|(k, st)| StreamStatsView {
            member: k.member.0,
            source: k.source.0,
            received: st.jitter.received,
            lost: st.jitter.lost,
            late: st.jitter.late,
            underruns: st.underruns,
            error_ms: st.error_ms,
        })
        .collect();
    Ok(StatsView {
        packets_sent: s.packets_sent,
        packets_received: s.packets_received,
        underruns: s.device_underruns + streams.iter().map(|x| x.underruns).sum::<u64>(),
        streams,
        drops: DropsView {
            malformed: s.drops.malformed,
            unpublished: s.drops.unpublished,
            rate_limited: s.drops.rate_limited,
            send_failed: s.drops.send_failed,
            local_full: s.drops.local_full,
            intents_rate_limited: s.drops.intents_rate_limited,
            bubbles_hushed: s.drops.bubbles_hushed,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_offered_only_browsers_yt_dlp_reads_here() {
        let list = youtube_browsers();
        assert_eq!(
            list[0],
            BrowserView {
                id: Browser::Firefox,
                label: "Firefox"
            }
        );
        assert_eq!(
            serde_json::to_value(&list[0]).unwrap(),
            serde_json::json!({ "id": "firefox", "label": "Firefox" })
        );
        assert_eq!(
            list.iter().any(|b| b.id == Browser::Safari),
            cfg!(target_os = "macos")
        );
    }

    async fn ask_host() -> (Room, mosh_engine::RoomTicket) {
        let host = Room::host(ep().await.unwrap(), "host".into())
            .await
            .unwrap();
        let ask = InvitePolicy {
            approval: true,
            ..InvitePolicy::OPEN
        };
        let (_, ticket) = host.invite(ask, None).await.unwrap();
        (host, ticket)
    }

    async fn ep() -> anyhow::Result<mosh_engine::Endpoint> {
        bind(mosh_engine::SecretKey::generate(), Relays::Disabled).await
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn my_queued_track_is_found_on_any_seat_and_only_mine() {
        use mosh_core::ids::{PeerAddr, StreamKey};
        use mosh_core::room::{Intent, ModeKind, SourceInfo, SourceKind, apply, join};
        let mut s = mosh_core::room::RoomState::default();
        let host = join(&mut s, PeerId([9; 32]), "host".into(), PeerAddr::default()).unwrap();
        let ada = join(&mut s, PeerId([1; 32]), "ada".into(), PeerAddr::default()).unwrap();
        let bo = join(&mut s, PeerId([2; 32]), "bo".into(), PeerAddr::default()).unwrap();
        apply(&mut s, host, Intent::SetMode(ModeKind::Multi), 0).unwrap();
        let info = |label: &str| SourceInfo {
            label: label.into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        apply(&mut s, ada, Intent::Publish(SourceId(0), info("tone")), 0).unwrap();
        let title = "song".to_string();
        let enqueue = Intent::Enqueue {
            title,
            duration_ms: Some(60_000),
        };
        apply(&mut s, bo, enqueue, 0).unwrap();
        let queue = SourceId::QUEUE;
        apply(&mut s, bo, Intent::Publish(queue, info("queue")), 0).unwrap();
        let seat = StreamKey {
            member: bo,
            source: queue,
        };
        if !s.on_stage(seat) {
            apply(&mut s, bo, Intent::TakeStage(seat), 0).unwrap();
        }
        let entry = s.queue[0].id;
        let view = |me| {
            room_view(
                &s,
                me,
                &mosh_engine::LooksTable::new(),
                mosh_core::wire::Version::NEWEST,
            )
        };
        let mine = view(bo);
        assert_eq!(mine.seats.len(), 2);
        assert_ne!(mine.seats[0].playing.key, seat.into(), "not the first seat");
        assert_eq!(my_queued_entry(&mine), Some(entry));
        assert_eq!(my_queued_entry(&view(ada)), None, "another member's track");
        assert_eq!(my_queued_entry(&view(host)), None);
    }

    #[test]
    fn a_room_the_host_ended_or_was_removed_from_leaves_recent_rooms() {
        assert!(EndReason::Ended.forgets_room(), "the host ended the room");
        assert!(EndReason::Kicked.forgets_room());
        assert!(
            !EndReason::Disconnected.forgets_room(),
            "a lost room may come back"
        );
        let page = |r| {
            serde_json::to_value(Ended {
                reason: r,
                detail: String::new(),
            })
            .unwrap()
        };
        assert_eq!(page(EndReason::Ended)["reason"], "ended");
        assert_eq!(page(EndReason::Kicked)["reason"], "kicked");
        assert_eq!(page(EndReason::Disconnected)["reason"], "disconnected");
    }

    #[test]
    fn one_join_at_a_time_and_a_cancel_reaches_it() {
        let j = Joining::default();
        let (a, mut heard) = j.start().unwrap();
        assert!(j.start().is_err(), "a second join");
        assert!(j.cancel());
        assert!(heard.try_recv().is_ok(), "the join hears the cancel");
        assert!(!j.cancel(), "nothing left to cancel");
        assert!(!j.finish(a), "a cancelled join does not enter the room");
        let (b, _heard) = j.start().unwrap();
        assert_ne!(a, b);
        assert!(!j.finish(a), "the old join cannot end the new one");
        assert!(j.start().is_err(), "the new one is still pending");
        assert!(j.finish(b));
        assert!(j.start().is_ok());
    }

    #[tokio::test]
    async fn the_silencing_test_never_waits_for_a_room_that_opens() {
        let (state, joining) = (AppState::default(), Joining::default());
        assert_eq!(outside_room(&state, &joining, || Ok(7)), Ok(7));
        let _opening = state.0.lock().await;
        let refused = outside_room(&state, &joining, || -> Res<()> {
            panic!("a room is opening")
        });
        assert!(refused.is_err());
    }

    /// A join waits outside the room slot, for up to 2 minutes on a knock.
    #[test]
    fn the_silencing_test_never_runs_beside_a_join() {
        let (state, joining) = (AppState::default(), Joining::default());
        let _join = joining.start().unwrap();
        assert!(outside_room(&state, &joining, || Ok(())).is_err());
        joining.cancel();
        assert!(outside_room(&state, &joining, || Ok(())).is_ok());
    }

    #[tokio::test]
    async fn a_cancel_while_the_room_opens_still_wins() {
        let j = Joining::default();
        let (id, _heard) = j.start().unwrap();
        assert!(j.is(id));
        // The host's welcome came, and Cancel lands while the room opens.
        let opened = open_pending(&j, id, async {
            assert!(j.cancel(), "the join is still pending while it opens");
            Ok("room")
        })
        .await
        .unwrap();
        assert_eq!(opened, None, "the caller must close the room");
        let (id, _heard) = j.start().unwrap();
        let opened = open_pending(&j, id, async { Ok("room") }).await.unwrap();
        assert_eq!(opened, Some("room"));
        assert!(!j.cancel(), "a Cancel after the room opened finds nothing");
        let (id, _heard) = j.start().unwrap();
        let failed = open_pending(&j, id, async { Err::<(), _>("no output".to_string()) }).await;
        assert!(failed.is_err());
        assert!(
            j.is(id),
            "the caller's guard ends a join that failed to open"
        );
    }

    #[tokio::test]
    async fn a_cancel_while_the_last_room_still_closes_wins() {
        let j = Joining::default();
        let slot = tokio::sync::Mutex::new(());
        let (_, mut cancelled) = j.start().unwrap();
        // A room the user gave up on holds the slot while it says goodbye.
        let closing = slot.lock().await;
        let waited = async { or_cancel(slot.lock(), &mut cancelled).await.map(drop) };
        let cancel = async {
            tokio::task::yield_now().await;
            assert!(j.cancel(), "the join is pending while it waits");
        };
        let (waited, ()) = tokio::join!(waited, cancel);
        assert_eq!(waited, Err(CANCELLED.to_string()));
        drop(closing);
        let (_, mut cancelled) = j.start().unwrap();
        assert!(or_cancel(slot.lock(), &mut cancelled).await.is_ok());
    }

    #[tokio::test]
    async fn a_knocking_join_says_so_and_a_cancel_takes_the_knock_away() {
        let (host, ticket) = ask_host().await;
        let (knocked_tx, knocked) = oneshot::channel();
        let (cancel, cancelled) = oneshot::channel();
        let join = tokio::spawn(async move {
            let on_knock = move || {
                let _ = knocked_tx.send(());
            };
            let ep = ep().await.unwrap();
            join_or_cancel(ep, &ticket, "ann".into(), on_knock, cancelled, join_failed)
                .await
                .map(|_| ())
        });
        tokio::time::timeout(WAIT, knocked)
            .await
            .expect("never told it was knocking")
            .unwrap();
        let mut gate = host.gate().unwrap();
        assert_eq!(gate.borrow().knocks.len(), 1);
        cancel.send(()).unwrap();
        let joined = tokio::time::timeout(WAIT, join).await.unwrap().unwrap();
        assert_eq!(joined.unwrap_err().message, CANCELLED);
        tokio::time::timeout(WAIT, gate.wait_for(|g| g.knocks.is_empty()))
            .await
            .expect("the knock stayed")
            .unwrap();
        assert_eq!(host.state().borrow().members.len(), 1);
    }

    #[tokio::test]
    async fn a_walk_in_that_fails_says_so_without_naming_the_host() {
        let walk_in = async |door: &mosh_engine::RoomTicket| {
            let (_cancel, cancelled) = oneshot::channel();
            let ep = ep().await.unwrap();
            let knock = || panic!("a walk-in never knocks");
            let joined = join_or_cancel(ep, door, "bix".into(), knock, cancelled, walk_in_failed);
            let joined = tokio::time::timeout(WAIT, joined)
                .await
                .expect("the walk-in ended");
            joined.err().expect("no walk-in").message
        };
        // A host that lets nobody walk in closes on the key without a word.
        let (_host, ticket) = ask_host().await;
        let shut = mosh_engine::RoomTicket {
            invite: mosh_core::invite::InviteToken([0; 16]),
            ..ticket
        };
        assert_eq!(
            walk_in(&shut).await,
            "That room is not letting friends in right now. Ask for an invite link."
        );
        // Nobody there: the transport's own words name the key, and are not passed on.
        let gone = PeerId(*mosh_engine::SecretKey::generate().public().as_bytes());
        assert_eq!(
            walk_in(&mosh_engine::RoomTicket::on_key(gone).unwrap()).await,
            "Could not reach that room. Try again in a moment."
        );
    }

    #[tokio::test]
    async fn an_invite_is_used_up_once_the_host_lets_this_member_in_and_not_before() {
        let used = std::sync::atomic::AtomicUsize::new(0);
        let join = async |door: &mosh_engine::RoomTicket| {
            let (_cancel, cancelled) = oneshot::channel();
            let ep = ep().await.unwrap();
            let count = || {
                used.fetch_add(1, Ordering::Relaxed);
            };
            let knock = || panic!("a walk-in never knocks");
            let joined = join_invited(ep, door, "bix".into(), knock, cancelled, count);
            tokio::time::timeout(WAIT, joined)
                .await
                .expect("the join ended")
        };
        let host = Room::host(ep().await.unwrap(), "host".into())
            .await
            .unwrap();
        let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
        // The invite is gone at the host: it closes on the key without a word.
        let gone = mosh_engine::RoomTicket {
            invite: mosh_core::invite::InviteToken([0; 16]),
            ..ticket.clone()
        };
        let turned_away = join(&gone).await.err().expect("no way in");
        assert_eq!(
            turned_away.message,
            "That invite is no longer good. Ask for a new one."
        );
        assert_eq!(used.load(Ordering::Relaxed), 0, "the card stays");

        // Used before the room opens here, where a bad output device would fail.
        let _room = join(&ticket).await.expect("let in");
        assert_eq!(used.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn an_admitted_knock_joins() {
        let (host, ticket) = ask_host().await;
        let (_cancel, cancelled) = oneshot::channel();
        let join = tokio::spawn(async move {
            let ep = ep().await.unwrap();
            join_or_cancel(ep, &ticket, "ann".into(), || {}, cancelled, join_failed).await
        });
        let mut gate = host.gate().unwrap();
        let knock = tokio::time::timeout(WAIT, gate.wait_for(|g| !g.knocks.is_empty()))
            .await
            .expect("no knock")
            .unwrap()
            .knocks[0]
            .id;
        host.admit(knock).unwrap();
        let room = tokio::time::timeout(WAIT, join)
            .await
            .expect("the join never ended")
            .unwrap()
            .expect("admitted");
        assert_eq!(room.state().borrow().members.len(), 2);
    }

    #[test]
    fn app_lists_have_one_entry_per_name() {
        let app = |name: &str, binary: Option<&str>| capture::AppInfo {
            node: 0,
            name: name.into(),
            node_name: String::new(),
            binary: binary.map(Into::into),
            pid: None,
        };
        let list = dedupe(vec![
            app("Firefox", Some("firefox")),
            app("firefox", None),
            app("mpv", Some("mpv")),
        ]);
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "mpv"]);
        assert!(list.iter().all(|e| !e.known_player));
        let spotify = dedupe(vec![app("Spotify Free", Some("spotify"))]);
        assert!(spotify[0].known_player);
        // The Apple Music app on Windows plays through a helper, named for its package.
        let apple = dedupe(vec![app("Apple Music", Some("AMPLibraryAgent"))]);
        assert!(apple[0].known_player);
        assert!(!dedupe(vec![app("AMPLibraryAgent", Some("AMPLibraryAgent"))])[0].known_player);
        assert_eq!(
            serde_json::to_string(&spotify[0]).unwrap(),
            r#"{"name":"Spotify Free","binary":"spotify","knownPlayer":true}"#
        );
    }

    fn pick(name: &str, binary: Option<&str>) -> AppPick {
        AppPick {
            name: name.into(),
            binary: binary.map(Into::into),
        }
    }

    #[test]
    fn an_app_matches_by_name_and_by_a_real_binary_only() {
        let matches = app_matches(vec![
            pick("Firefox", Some("firefox")),
            pick("mpv", None),
            pick("Spotify", Some("")),
        ])
        .unwrap();
        assert_eq!(
            matches,
            [
                AppMatch::Name("Firefox".into()),
                AppMatch::Binary("firefox".into()),
                AppMatch::Name("mpv".into()),
                AppMatch::Name("Spotify".into()),
            ]
        );
    }

    #[test]
    fn share_arguments_are_checked() {
        let bad = [
            ShareSpec::Apps { apps: vec![] },
            ShareSpec::Apps {
                apps: vec![pick("", None)],
            },
            ShareSpec::Apps {
                apps: vec![pick("a\u{1b}b", None)],
            },
            ShareSpec::Apps {
                apps: vec![pick("mpv", Some("a\u{1b}b"))],
            },
            ShareSpec::Apps {
                apps: (0..=MAX_APPS).map(|_| pick("x", None)).collect(),
            },
            ShareSpec::Device {
                device: Some(String::new()),
            },
            ShareSpec::Tone { hz: f32::NAN },
            ShareSpec::Tone { hz: 0.0 },
            ShareSpec::Tone { hz: 30_000.0 },
        ];
        for spec in bad {
            assert!(spec.input().is_err());
        }
        assert!(ShareSpec::Tone { hz: 440.0 }.input().is_ok());
        assert!(ShareSpec::Everything.input().is_ok());
    }

    #[test]
    fn whats_playing_starts_on_only_for_music_players() {
        let apps = |picks: Vec<AppPick>| ShareSpec::Apps { apps: picks };
        assert!(apps(vec![pick("Spotify", Some("spotify"))]).shows_playing());
        // A name the player list does not know, with a binary it does.
        assert!(apps(vec![pick("Spotify Premium", Some("spotify"))]).shows_playing());
        assert!(apps(vec![pick("Music", None), pick("Cider", Some("cider"))]).shows_playing());
        assert!(
            !apps(vec![
                pick("Spotify", None),
                pick("Firefox", Some("firefox"))
            ])
            .shows_playing()
        );
        assert!(!apps(vec![pick("mpv", Some("mpv"))]).shows_playing());
        assert!(!apps(vec![]).shows_playing());
        assert!(!ShareSpec::Everything.shows_playing());
        assert!(!ShareSpec::Device { device: None }.shows_playing());
        assert!(!ShareSpec::Tone { hz: 440.0 }.shows_playing());
    }

    #[test]
    fn the_ui_payloads_parse() {
        let spec: ShareSpec =
            serde_json::from_str(r#"{"kind":"apps","apps":[{"name":"mpv","binary":null}]}"#)
                .unwrap();
        assert!(matches!(spec, ShareSpec::Apps { .. }));
        let intent: IntentSpec =
            serde_json::from_str(r#"{"kind":"setMode","mode":"queue"}"#).unwrap();
        assert!(matches!(
            intent,
            IntentSpec::SetMode {
                mode: RoomMode::Queue
            }
        ));
        let lock: IntentSpec =
            serde_json::from_str(r#"{"kind":"setModeLock","locked":true}"#).unwrap();
        assert!(matches!(lock, IntentSpec::SetModeLock { locked: true }));
        let skip: IntentSpec = serde_json::from_str(r#"{"kind":"skip","id":7}"#).unwrap();
        assert!(matches!(skip, IntentSpec::Skip { id: 7 }));
        let vote: IntentSpec = serde_json::from_str(r#"{"kind":"vote","key":null}"#).unwrap();
        assert!(matches!(vote, IntentSpec::Vote { key: None }));
        let repeat: IntentSpec =
            serde_json::from_str(r#"{"kind":"setRepeat","id":4,"repeat":{"kind":"loop"}}"#)
                .unwrap();
        assert!(matches!(
            repeat,
            IntentSpec::SetRepeat {
                id: 4,
                repeat: RepeatView::Loop
            }
        ));
        let fx: IntentSpec = serde_json::from_str(
            r#"{"kind":"setEffects","id":4,"effects":{"speed":85,"pitch":null,"bassDb":0,"reverb":40}}"#,
        )
        .unwrap();
        assert!(matches!(
            fx,
            IntentSpec::SetEffects {
                id: 4,
                effects: EffectsView {
                    speed: 85,
                    pitch: None,
                    bass_db: 0,
                    reverb: 40
                }
            }
        ));
        let apart: IntentSpec = serde_json::from_str(
            r#"{"kind":"setEffects","id":4,"effects":{"speed":100,"pitch":-5,"bassDb":0,"reverb":0}}"#,
        )
        .unwrap();
        assert!(matches!(
            apart,
            IntentSpec::SetEffects {
                effects: EffectsView {
                    pitch: Some(-5),
                    ..
                },
                ..
            }
        ));
        let multi: IntentSpec =
            serde_json::from_str(r#"{"kind":"setMode","mode":"multi"}"#).unwrap();
        assert!(matches!(
            multi,
            IntentSpec::SetMode {
                mode: RoomMode::Multi
            }
        ));
        let leave: IntentSpec =
            serde_json::from_str(r#"{"kind":"leaveStage","member":2,"source":0}"#).unwrap();
        assert!(matches!(
            leave,
            IntentSpec::LeaveStage {
                member: 2,
                source: 0
            }
        ));
        let level: IntentSpec =
            serde_json::from_str(r#"{"kind":"setSeatLevel","member":2,"source":255,"level":40}"#)
                .unwrap();
        assert!(matches!(
            level,
            IntentSpec::SetSeatLevel {
                member: 2,
                source: 255,
                level: 40
            }
        ));
    }

    #[test]
    fn only_full_paths_to_files_are_queued() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert!(local_file(file).is_ok());
        let folder = local_file(env!("CARGO_MANIFEST_DIR")).unwrap_err();
        assert!(folder.contains("folder"), "{folder}");
        for bad in ["", "song.wav", "a\0b", "/no/such/file.wav"] {
            assert!(local_file(bad).is_err(), "{bad:?}");
        }
    }

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A folder holding `n` paths to one 0.1 s WAV of silence.
    fn wavs(test: &str, n: usize) -> (Dir, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("mosh-app-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.wav");
        std::fs::write(&path, silence()).unwrap();
        (Dir(dir), vec![path.display().to_string(); n])
    }

    /// 0.1 s of mono silence as a WAV.
    fn silence() -> Vec<u8> {
        let data = [0u8; 9600];
        let mut wav = Vec::new();
        for part in [
            b"RIFF".as_slice(),
            &(36 + data.len() as u32).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
            &1u16.to_le_bytes(), // PCM
            &1u16.to_le_bytes(), // mono
            &48_000u32.to_le_bytes(),
            &96_000u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            &16u16.to_le_bytes(),
            b"data",
            &(data.len() as u32).to_le_bytes(),
            &data,
        ] {
            wav.extend_from_slice(part);
        }
        wav
    }

    /// The host's room, and the app's slot holding a guest session in it. No audio device opens.
    async fn guest_in_slot(dir: &Dir) -> (Room, AppState) {
        let ep = |key: &str| {
            bind(
                load_or_create_identity(&dir.0.join(key)).unwrap(),
                Relays::Disabled,
            )
        };
        let host = Room::host(ep("host.key").await.unwrap(), "host".into())
            .await
            .unwrap();
        let (_, ticket) = host.invite(InvitePolicy::OPEN, None).await.unwrap();
        let guest = Room::join(ep("guest.key").await.unwrap(), &ticket, "guest".into())
            .await
            .unwrap();
        let state = AppState::default();
        let session = Session::start(guest, Output::None).await.unwrap();
        // Nothing is shared, so the hand-off never acts.
        let (handoff, _) = mosh_engine::handoff::Handoff::start(
            session.handoff_me(),
            session.room().state(),
            Arc::new(mosh_engine::handoff::System),
            mosh_engine::handoff::Journal::in_memory(),
        );
        let watcher = crate::playing::start(&session);
        *state.0.lock().await = Some(Active {
            session: Arc::new(session),
            share_lock: Arc::default(),
            handoff: Arc::new(handoff),
            watcher,
            tasks: Vec::new(),
            fetch: None,
            hold: None,
        });
        (host, state)
    }

    #[tokio::test]
    async fn a_batch_stops_at_the_first_entry_the_host_never_lists() {
        let (dir, paths) = wavs("unlisted", 3);
        let (host, state) = guest_in_slot(&dir).await;
        // Leaving would hand the room to the guest, which then lists its own entries.
        host.end().await;
        let start = std::time::Instant::now();
        let failed = enqueue_paths(&state, paths).await.unwrap();
        assert!(failed[0].contains("did not list"), "{failed:?}");
        assert_eq!(failed[1..], ["song.wav: not added", "song.wav: not added"]);
        // One 5 s wait, not one per file.
        assert!(start.elapsed().as_secs() < 8, "{:?}", start.elapsed());
    }

    #[tokio::test]
    async fn a_batch_stops_at_the_members_share_of_the_queue() {
        let (dir, paths) = wavs("share", 103);
        let (host, state) = guest_in_slot(&dir).await;
        let failed = enqueue_paths(&state, paths).await.unwrap();
        // Two members, so the guest's share is 100 entries.
        assert_eq!(host.state().borrow().queue.len(), 100);
        assert!(failed[0].contains("share"), "{failed:?}");
        assert_eq!(failed[1..], ["song.wav: not added", "song.wav: not added"]);
        host.leave().await;
    }

    #[tokio::test]
    async fn a_batch_stops_once_the_user_leaves_the_room() {
        let (dir, paths) = wavs("left", 50);
        let (host, state) = guest_in_slot(&dir).await;
        let leave = async {
            let mut rx = host.state();
            rx.wait_for(|s| !s.queue.is_empty()).await.unwrap();
            // Leave takes the session out of the slot first, as `close_room` does.
            drop(state.0.lock().await.take());
        };
        let (failed, ()) = tokio::join!(enqueue_paths(&state, paths), leave);
        let failed = failed.unwrap();
        let queued = host.state().borrow().queue.len();
        assert!(
            !failed.is_empty() && failed.iter().all(|l| l == "song.wav: not added"),
            "{failed:?}"
        );
        assert_eq!(queued + failed.len(), 50);
        host.leave().await;
    }

    /// A local web server: `/slow.wav` sends part of a file and stalls, `/junk.wav` sends bytes
    /// that do not play, any other path is `silence()`. Nothing reaches the internet.
    async fn serve() -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                spawn(async move {
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => req.extend_from_slice(&buf[..n]),
                        }
                    }
                    let wav = if req.starts_with(b"GET /junk.wav") {
                        b"not audio at all".to_vec()
                    } else {
                        silence()
                    };
                    let slow = req.starts_with(b"GET /slow.wav");
                    let len = if slow { 1 << 20 } else { wav.len() };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(&wav).await;
                    if slow {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                });
            }
        });
        base
    }

    fn offline() -> FetchOptions {
        FetchOptions {
            ytdlp: mosh_engine::fetch::YtDlp::Off,
            proxy: false,
            ..FetchOptions::default()
        }
    }

    #[tokio::test]
    async fn a_link_is_checked_before_anything_is_fetched() {
        let none = AppState::default();
        let opts = offline();
        for (bad, why) in [
            ("file:///etc/passwd", "http"),
            ("/home/me/song.mp3", "http"),
            ("https://example.com/a.mp3", "not in a room"),
        ] {
            let e = enqueue_link(&none, bad, &opts, Links::default(), |_| {})
                .await
                .unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    #[tokio::test]
    async fn a_pasted_link_queues_one_at_a_time_and_can_be_cancelled() {
        let base = serve().await;
        let (dir, _) = wavs("link", 0);
        let (host, state) = guest_in_slot(&dir).await;
        let opts = offline();
        let seen = Arc::new(AtomicU64::new(0));
        let report = {
            let seen = seen.clone();
            move |p: FetchProgressView| seen.store(p.bytes, Ordering::Relaxed)
        };
        let slow_url = format!("{base}/slow.wav?k=1");
        let slow = enqueue_link(&state, &slow_url, &opts, Links::default(), report);
        let other = async {
            while seen.load(Ordering::Relaxed) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let busy = enqueue_link(
                &state,
                &format!("{base}/b.wav"),
                &opts,
                Links::default(),
                |_| {},
            )
            .await;
            cancel_link(&state).await;
            busy
        };
        let (slow, busy) = tokio::join!(slow, other);
        assert_eq!(slow.unwrap_err(), "Cancelled.");
        assert!(busy.unwrap_err().contains("still being added"));
        assert!(host.state().borrow().queue.is_empty());

        let link = format!("{base}/My%20Song.wav?k=2");
        let title = enqueue_link(
            &state,
            &format!("{link}#t=1"),
            &opts,
            Links::default(),
            |_| {},
        )
        .await;
        assert_eq!(title.unwrap(), "My Song");
        let entry = host.state().borrow().queue[0].clone();
        assert_eq!(entry.title, "My Song");
        // Only this machine knows the link, without its fragment, for a favorite.
        let session = current_session(&state).await.unwrap();
        assert_eq!(session.entry_origin(entry.id), Some(link));
        host.leave().await;
    }

    async fn fetched(link: &str) -> (mosh_engine::fetch::Fetched, MediaUrl) {
        let url = MediaUrl::parse(link).unwrap();
        let f = mosh_engine::fetch::fetch(&url, &offline(), |_| {})
            .await
            .unwrap();
        (f, url)
    }

    fn files_in(d: &Path) -> usize {
        std::fs::read_dir(d).map_or(0, |r| r.count())
    }

    #[tokio::test]
    async fn a_queued_download_is_kept_by_its_owner_and_its_temporary_file_still_goes() {
        use crate::library::DownloadToKeep;
        let base = serve().await;
        let (dir, paths) = wavs("keep-queued", 1);
        let (host, state) = guest_in_slot(&dir).await;
        let lib_dir = crate::library::tests::dir("keep-queued-link");
        let lib = crate::library::tests::open(&lib_dir, 1);
        let link = format!("{base}/Queued%20Song.wav?token=s3cret");
        enqueue_link(&state, &link, &offline(), Links::default(), |_| {})
            .await
            .unwrap();
        assert!(enqueue_paths(&state, paths).await.unwrap().is_empty());
        let session = current_session(&state).await.unwrap();
        let ids = |title: &str| {
            let s = host.state();
            let s = s.borrow();
            s.queue.iter().find(|e| e.title == title).map(|e| e.id)
        };
        let (id, local) = (ids("Queued Song").unwrap(), ids("song").unwrap());
        // The queue maps an entry to its file when it reads the state that lists it.
        let held = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(d) = session.queued_download(id) {
                    return d;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the queue maps the download");
        assert!(session.queued_download(local).is_none(), "a local file");
        assert!(session.queued_download(id + 100).is_none(), "a gone entry");
        let key = crate::favorites::link_key(&link);
        let room = with_links(
            room_view(
                &host.state().borrow(),
                session.room().me(),
                &host.looks().borrow(),
                session.room().host_speaks(),
            ),
            &session,
        );
        let keys: Vec<_> = room
            .queue
            .iter()
            .map(|q| (q.id, q.keep_key.clone()))
            .collect();
        assert_eq!(keys, [(id, Some(key.clone())), (local, None)]);
        let cache = held.path().to_owned();
        let playing = std::fs::File::open(&cache).unwrap();
        playing.lock_shared().unwrap();
        let keep = || DownloadToKeep {
            path: held.path(),
            ext: held.ext(),
            origin: held.origin(),
            title: &held.title,
            artist: held.artist(),
            duration_ms: held.duration_ms,
        };
        lib.keep_queued(&keep(), 1).unwrap();
        lib.keep_queued(&keep(), 2).unwrap();
        let view = lib.list();
        assert_eq!(view.entries.len(), 1, "kept twice, listed once");
        let e = &view.entries[0];
        assert_eq!(
            (e.title.as_str(), e.link_key.as_ref()),
            ("Queued Song", Some(&key))
        );
        let kept = files_in(&lib_dir.0.join("library"));
        assert_eq!(kept, 1);
        assert_eq!(std::fs::read(&cache).unwrap(), silence());
        // The entry leaves the queue: the file stays while anyone holds it, then goes. The copy
        // stays.
        host.intent(Intent::RemoveQueued(id));
        let mut rx = host.state();
        rx.wait_for(|s| s.queue.iter().all(|e| e.id != id))
            .await
            .unwrap();
        drop(playing);
        assert!(cache.exists(), "the copy in progress holds it");
        drop(held);
        tokio::time::timeout(Duration::from_secs(5), async {
            while cache.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the temporary file is deleted once the last handle lets go");
        assert_eq!(files_in(&lib_dir.0.join("library")), 1);
        assert!(!lib.list().entries[0].missing);
        host.leave().await;
    }

    #[tokio::test]
    async fn a_download_that_does_not_play_is_deleted_not_kept() {
        let base = serve().await;
        let d = crate::library::tests::dir("keep-junk");
        let lib = crate::library::tests::open(&d, 1);
        let (f, url) = fetched(&format!("{base}/junk.wav")).await;
        assert!(matches!(lib.keep(f, &url, 1), Kept::Failed(_)));
        assert_eq!(files_in(&d.0.join("library")), 0);
        assert!(lib.list().entries.is_empty());
    }

    #[tokio::test]
    async fn a_download_the_index_cannot_save_plays_once_then_goes() {
        let base = serve().await;
        let d = crate::library::tests::dir("keep-unsaved");
        let lib = crate::library::tests::open(&d, 1);
        // A folder where the index goes: every save fails.
        std::fs::create_dir(d.0.join("library.json")).unwrap();
        let (f, url) = fetched(&format!("{base}/a.wav")).await;
        let Kept::Track(track) = lib.keep(f, &url, 1) else {
            panic!("still queued")
        };
        assert!(track.path.exists());
        let view = lib.list();
        assert!(view.entries.is_empty());
        assert!(view.notice.unwrap().contains("was not kept"));
        drop(track);
        assert_eq!(
            files_in(&d.0.join("library")),
            0,
            "deleted once the queue lets go"
        );
    }

    #[tokio::test]
    async fn a_link_saved_twice_lists_once() {
        let base = serve().await;
        let d = crate::library::tests::dir("keep-twice");
        let lib = crate::library::tests::open(&d, 1);
        let link = format!("{base}/Twice.wav");
        let (a, url) = fetched(&link).await;
        let (b, _) = fetched(&link).await;
        let Kept::Track(first) = lib.keep(a, &url, 1) else {
            panic!("kept")
        };
        let Kept::Track(second) = lib.keep(b, &url, 2) else {
            panic!("kept")
        };
        assert_eq!(second.path, first.path, "the second queues the listed file");
        assert_eq!(lib.list().entries.len(), 1);
        assert_eq!(files_in(&d.0.join("library")), 1);
    }

    #[tokio::test]
    async fn a_link_too_long_to_store_stays_temporary() {
        let base = serve().await;
        let d = crate::library::tests::dir("keep-long");
        let lib = crate::library::tests::open(&d, 1);
        // Short enough to paste, too long once percent-encoded.
        let (f, url) = fetched(&format!("{base}/{}.wav", "é".repeat(1500))).await;
        assert!(matches!(lib.keep(f, &url, 1), Kept::Temporary(_)));
        assert_eq!(files_in(&d.0.join("library")), 0);
        assert!(lib.list().entries.is_empty());
    }

    #[tokio::test]
    async fn a_saved_link_queues_again_from_the_library_with_no_download() {
        let base = serve().await;
        let (dir, _) = wavs("saved", 0);
        let (host, state) = guest_in_slot(&dir).await;
        let lib_dir = crate::library::tests::dir("saved-link");
        let lib = crate::library::tests::open(&lib_dir, 1);
        let opts = offline();
        let fetches = Arc::new(AtomicU64::new(0));
        let report = || {
            let fetches = fetches.clone();
            move |_: FetchProgressView| {
                fetches.fetch_add(1, Ordering::Relaxed);
            }
        };
        let save = Links {
            library: Some(&lib),
            keep: true,
        };
        let link = format!("{base}/Kept%20Song.wav?token=s3cret");
        let title = enqueue_link(&state, &link, &opts, save, report()).await;
        assert_eq!(title.unwrap(), "Kept Song");
        assert!(
            fetches.load(Ordering::Relaxed) > 0,
            "the first paste downloads"
        );
        let view = lib.list();
        assert_eq!(view.entries.len(), 1);
        let e = &view.entries[0];
        assert_eq!(
            (e.title.as_str(), e.kind, e.source.as_str(), e.missing),
            ("Kept Song", "download", "127.0.0.1", false)
        );
        assert_eq!(e.bytes, silence().len() as u64);
        // The kept file has a media extension and outlives its queue entry and the session.
        let kept: Vec<PathBuf> = std::fs::read_dir(lib_dir.0.join("library"))
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].extension().unwrap(), "wav");
        let first = host.state().borrow().queue[0].id;
        // A favorite of a saved download's entry finds its link, as one of a fresh paste does.
        let session = current_session(&state).await.unwrap();
        assert_eq!(session.entry_origin(first), Some(link.clone()));
        // Save every download kept it, so its row says Kept.
        let me = session.room().me();
        let row = with_links(
            room_view(
                &session.room().state().borrow(),
                me,
                &session.room().looks().borrow(),
                session.room().host_speaks(),
            ),
            &session,
        );
        assert!(e.link_key.is_some());
        assert_eq!(row.queue[0].keep_key, e.link_key);
        host.intent(Intent::RemoveQueued(first));
        let mut rx = host.state();
        rx.wait_for(|s| s.queue.is_empty()).await.unwrap();
        // The same song by another form of its link, with the switch off now: no download.
        fetches.store(0, Ordering::Relaxed);
        let again = format!("{base}/Kept%20Song.wav?token=s3cret#t=3");
        let off = Links {
            library: Some(&lib),
            keep: false,
        };
        let title = enqueue_link(&state, &again, &opts, off, report()).await;
        assert_eq!(title.unwrap(), "Kept Song");
        assert_eq!(
            fetches.load(Ordering::Relaxed),
            0,
            "queued from the library"
        );
        rx.wait_for(|s| s.queue.len() == 1).await.unwrap();
        let from_library = host.state().borrow().queue[0].id;
        assert_eq!(session.entry_origin(from_library), Some(link.clone()));
        // A new link with the switch off downloads to a temporary file the library never names.
        let title = enqueue_link(&state, &format!("{base}/Other.wav"), &opts, off, report()).await;
        assert_eq!(title.unwrap(), "Other");
        assert_eq!(lib.list().entries.len(), 1);
        assert_eq!(
            std::fs::read_dir(lib_dir.0.join("library"))
                .unwrap()
                .count(),
            1
        );
        // The link stays on this machine, in the index only: never in a view.
        let shown = serde_json::to_string(&lib.list()).unwrap();
        assert!(
            !shown.contains("s3cret") && !shown.contains(&base),
            "{shown}"
        );
        drop(state.0.lock().await.take());
        host.leave().await;
        assert!(kept[0].exists(), "the session closed, the kept file stays");
    }

    #[tokio::test]
    async fn library_entries_queue_through_the_same_batch_as_files() {
        let (dir, paths) = wavs("lib-batch", 1);
        let (host, state) = guest_in_slot(&dir).await;
        let lib_dir = crate::library::tests::dir("batch");
        let lib = crate::library::tests::open(&lib_dir, 1);
        assert!(lib.add_files(paths.clone(), 1).unwrap().is_empty());
        let id = lib.list().entries[0].id;
        let failed = enqueue_library(&state, &lib, vec![id, 999, id])
            .await
            .unwrap();
        assert_eq!(failed, ["That song is no longer in your library."]);
        let titles: Vec<String> = host
            .state()
            .borrow()
            .queue
            .iter()
            .map(|e| e.title.clone())
            .collect();
        assert_eq!(titles, ["song", "song"]);
        // A file that went missing is reported by its title, never its path.
        std::fs::remove_file(&paths[0]).unwrap();
        let failed = enqueue_library(&state, &lib, vec![id]).await.unwrap();
        assert_eq!(failed, ["song: the file is missing."]);
        // Out of the room, nothing queues.
        drop(state.0.lock().await.take());
        let e = enqueue_library(&state, &lib, vec![id]).await.unwrap_err();
        assert!(e.contains("not in a room"), "{e}");
        host.leave().await;
    }

    #[tokio::test]
    async fn a_link_the_queue_would_refuse_is_not_downloaded() {
        let (dir, paths) = wavs("link-full", 100);
        let (host, state) = guest_in_slot(&dir).await;
        // Two members, so the guest's share is 100 entries.
        assert_eq!(
            enqueue_paths(&state, paths).await.unwrap(),
            Vec::<String>::new()
        );
        // Nothing listens on port 9, so a fetch would fail with another message.
        let e = enqueue_link(
            &state,
            "http://127.0.0.1:9/a.mp3",
            &offline(),
            Links::default(),
            |_| {},
        )
        .await;
        assert_eq!(e.unwrap_err(), reject_text(&Reject::QueueShareFull));
        assert_eq!(host.state().borrow().queue.len(), 100);
        host.leave().await;
    }

    #[tokio::test]
    async fn leaving_the_room_stops_the_download() {
        let base = serve().await;
        let (dir, _) = wavs("link-leave", 0);
        let (host, state) = guest_in_slot(&dir).await;
        let opts = offline();
        let started = Arc::new(AtomicU64::new(0));
        let report = {
            let started = started.clone();
            move |p: FetchProgressView| started.store(p.bytes, Ordering::Relaxed)
        };
        let slow_url = format!("{base}/slow.wav");
        let slow = enqueue_link(&state, &slow_url, &opts, Links::default(), report);
        let leave = async {
            while started.load(Ordering::Relaxed) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            drop(state.0.lock().await.take());
        };
        let (slow, ()) = tokio::join!(slow, leave);
        assert_eq!(slow.unwrap_err(), "You left the room.");
        host.leave().await;
    }

    #[test]
    fn names_are_checked() {
        assert!(name("  ada ").is_ok_and(|n| n == "ada"));
        assert!(name("").is_err());
        assert!(name(&"x".repeat(MAX_NAME_CHARS + 1)).is_err());
        assert!(name("a\u{202e}b").is_err());
    }

    /// A player that always plays one song.
    struct Spotify;

    impl mosh_engine::playing::Reader for Spotify {
        fn read(
            &self,
            _: &Target,
        ) -> Result<Option<mosh_engine::playing::Found>, mosh_engine::playing::PlayingError>
        {
            Ok(Some(mosh_engine::playing::Found {
                title: "Spotify song".into(),
                artist: "Ann".into(),
                art: None,
                paused: false,
            }))
        }
        fn load_art(
            &self,
            _: &mosh_engine::playing::ArtRef,
        ) -> Result<Vec<u8>, mosh_engine::playing::PlayingError> {
            Err(mosh_engine::playing::PlayingError::Unsupported)
        }
        fn fetch(
            &self,
            _: String,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, String>> + Send>>
        {
            Box::pin(async { Err("no network in tests".into()) })
        }
    }

    /// The slot's watcher, swapped for one that reads [`Spotify`].
    async fn spotify_watcher(state: &AppState) -> (Arc<Session>, Arc<Watcher>, Arc<Mutex<()>>) {
        let mut g = state.0.lock().await;
        let a = g.as_mut().unwrap();
        a.watcher.close();
        a.watcher = Arc::new(Watcher::new(
            Arc::new(Spotify),
            a.session.announce_playing(),
        ));
        (a.session.clone(), a.watcher.clone(), a.share_lock.clone())
    }

    fn spotify_target() -> Target {
        Target::Apps(vec![AppMatch::Binary("spotify".into())])
    }

    /// A press that could not leave says why, in the words of `Room::press`'s errors.
    #[test]
    fn a_press_that_could_not_leave_says_why() {
        assert_eq!(
            press_error("the room is busy"),
            "The room is busy. Try again in a moment."
        );
        assert_eq!(press_error("the room closed"), "You are not in a room.");
        assert_eq!(
            press_error("the room is reconnecting"),
            "Reconnecting. Try again in a moment."
        );
    }

    /// A busy room drops a change of a share's guest choice. Keeping guests out tries until it
    /// takes, letting them in gives up, and no try holds the share lock while it waits.
    #[tokio::test(flavor = "multi_thread")]
    async fn keeping_guests_out_never_gives_up_and_never_holds_the_share_lock_while_it_waits() {
        use std::sync::atomic::AtomicBool;
        let busy = |grant| Try::Busy {
            grant,
            error: "the room is busy",
        };
        let lock = Arc::new(Mutex::new(()));
        let busy_for = GRANT_TRIES + 30;
        let mut tries = 0;
        let out = keep_trying(&lock, Duration::ZERO, || {
            tries += 1;
            if tries <= busy_for {
                busy(false)
            } else {
                Try::Done
            }
        })
        .await;
        assert_eq!((out, tries), (Ok(()), busy_for + 1));
        let mut tries = 0;
        let r#in = keep_trying(&lock, Duration::ZERO, || {
            tries += 1;
            busy(true)
        })
        .await;
        assert_eq!((r#in, tries), (Err("the room is busy"), GRANT_TRIES));

        // A room that stays busy: Stop and a new share get the lock at once while the task waits
        // out a long retry. A guard held across even one wait would hold them for that second.
        let stop = Arc::new(AtomicBool::new(false));
        let tried = Arc::new(tokio::sync::Notify::new());
        let task = tokio::spawn({
            let (lock, stop, tried) = (lock.clone(), stop.clone(), tried.clone());
            async move {
                let step = || {
                    tried.notify_one();
                    match stop.load(Ordering::SeqCst) {
                        true => Try::Done,
                        false => busy(false),
                    }
                };
                keep_trying(&lock, Duration::from_secs(1), step).await
            }
        });
        for _ in 0..2 {
            tried.notified().await;
            let held = tokio::time::timeout(Duration::from_millis(200), lock.lock()).await;
            assert!(held.is_ok(), "the share lock waited on a busy room");
            drop(held);
        }
        stop.store(true, Ordering::SeqCst);
        assert_eq!(task.await.unwrap(), Ok(()));

        // A session that ended has nothing left to change.
        assert_eq!(
            apply_room_control_in(Weak::new(), &lock, || false).await,
            Ok(())
        );
    }

    /// "Let the room control my player" reaches a share as it starts, and a change reaches every
    /// live share after, at this member and at the host. Turning it off is what keeps guests out.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_room_control_setting_reaches_a_new_share_and_every_live_one_after() {
        let dir = Dir(std::env::temp_dir().join(format!("mosh-control-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let (host, state) = guest_in_slot(&dir).await;
        let id = share_in(
            &state,
            ShareSpec::Tone { hz: 440.0 },
            "Tone".into(),
            None,
            None,
            || true,
        )
        .await
        .unwrap();
        let (session, lock) = current(&state).await.unwrap();
        let room = session.room();
        let source = SourceId(id);
        let me = room.me();
        let at_host = || {
            host.state()
                .borrow()
                .members
                .get(&me)
                .and_then(|m| m.sources.get(&source))
                .map(|i| i.remote.guests)
        };
        let host_says = |want: bool| async move {
            for _ in 0..50 {
                if at_host() == Some(want) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            false
        };
        assert_eq!(room.remote(source).map(|r| r.guests), Some(true));
        assert!(host_says(true).await, "the host lists {:?}", at_host());
        // The task holds no session of its own while it tries, so a leave can end the session.
        let (probe, held) = (Arc::downgrade(&session), Arc::strong_count(&session));
        let counts = std::sync::Mutex::new(Vec::new());
        let off = || {
            counts.lock().unwrap().push(probe.strong_count());
            false
        };
        assert_eq!(
            apply_room_control_on(session.clone(), &lock, off).await,
            Ok(())
        );
        let counts = counts.into_inner().unwrap();
        assert!(
            !counts.is_empty() && counts.iter().all(|&c| c <= held),
            "the task held the session: {counts:?} past {held}"
        );
        assert_eq!(room.remote(source).map(|r| r.guests), Some(false));
        assert!(host_says(false).await, "the host lists {:?}", at_host());
        assert_eq!(
            apply_room_control_in(Arc::downgrade(&session), &lock, || true).await,
            Ok(())
        );
        assert!(host_says(true).await, "the host lists {:?}", at_host());
        close_room(&state).await;
        host.end().await;
    }

    /// A share of Spotify stopped on its own and its reading lingers. The next share takes its id,
    /// here a tone with no player at all, and must never carry Spotify's song.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_share_never_carries_the_song_of_a_stopped_one_with_its_id() {
        let dir = Dir(std::env::temp_dir().join(format!("mosh-reuse-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let (host, state) = guest_in_slot(&dir).await;
        let (session, watcher, _) = spotify_watcher(&state).await;
        watcher.track(SourceId(0), spotify_target(), true);
        let id = share_in(
            &state,
            ShareSpec::Tone { hz: 440.0 },
            "Tone".into(),
            None,
            None,
            || false,
        )
        .await
        .unwrap();
        assert_eq!(id, 0);
        assert_eq!(watcher.show(SourceId(0)), None, "the old reading is gone");
        // Longer than a poll, so a lingering reading would have spoken.
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        let k = mosh_core::ids::StreamKey {
            member: session.room().me(),
            source: SourceId(0),
        };
        assert!(host.state().borrow().is_published(k));
        assert!(
            !host.playing().borrow().contains_key(&k),
            "a song on the tone"
        );
        close_room(&state).await;
        host.end().await;
    }

    /// The room drops a stopped share by its member's peer id, whatever the member's index. After
    /// I join again under a new index, a new share that took the id keeps its reading, though the
    /// newcomer at my old index lists no such source.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_share_is_looked_for_under_its_members_new_index() {
        use mosh_core::ids::{PeerAddr, PeerId};
        use mosh_core::room::{Intent, apply, away, join, tick};
        let me = PeerId([1; 32]);
        let id = SourceId(3);
        let info = || SourceInfo {
            label: "Spotify".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        let mut s = RoomState::default();
        join(&mut s, PeerId([0; 32]), "host".into(), PeerAddr::default()).unwrap();
        join(&mut s, me, "me".into(), PeerAddr::default()).unwrap();
        let old = MemberIdx(1);
        apply(&mut s, old, Intent::Publish(id, info()), 0).unwrap();
        let (tx, rx) = watch::channel(s);
        let announce: mosh_engine::playing::Announce = Arc::new(|_, _| Ok(()));
        let watcher = Arc::new(Watcher::new(Arc::new(Spotify), announce));
        watcher.track(id, spotify_target(), true);
        let lock = Arc::new(Mutex::new(()));
        let untrack = spawn(untrack_stopped(rx, me, id, watcher.clone(), lock));
        tokio::time::sleep(Duration::from_millis(100)).await;
        // The host dropped me and a newcomer took my index. I joined again, and a new share took
        // the id.
        tx.send_modify(|s| {
            away(s, old, 0);
            tick(s, 1);
            let newcomer = join(s, PeerId([9; 32]), "new".into(), PeerAddr::default()).unwrap();
            assert_eq!(newcomer, old);
            let moved = join(s, me, "me".into(), PeerAddr::default()).unwrap();
            apply(s, moved, Intent::Publish(id, info()), 0).unwrap();
        });
        drop(tx);
        untrack.await.unwrap();
        assert_eq!(watcher.show(id), Some(true), "the new share's reading");
        watcher.close();
    }

    /// A share whose capture stopped is no longer read once the room drops it, unless a new share
    /// took its id first.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_share_is_no_longer_read_unless_its_id_was_taken_again() {
        let dir = Dir(std::env::temp_dir().join(format!("mosh-stopped-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let (host, state) = guest_in_slot(&dir).await;
        let (session, watcher, lock) = spotify_watcher(&state).await;
        let me = session.room().me();
        let tone = || SourceInput::Tone { hz: 440.0 };
        let info = || SourceInfo {
            label: "Tone".into(),
            kind: SourceKind::Apps,
            remote: Default::default(),
        };
        let listed = |id: u8| {
            let k = mosh_core::ids::StreamKey {
                member: me,
                source: SourceId(id),
            };
            move |s: &RoomState| s.is_published(k)
        };

        // Stopped, and nothing took the id: the reading ends.
        session.publish(SourceId(1), info(), tone()).await.unwrap();
        watcher.track(SourceId(1), spotify_target(), true);
        let untrack = spawn(untrack_stopped(
            session.room().state(),
            session.room().peer(),
            SourceId(1),
            watcher.clone(),
            lock.clone(),
        ));
        session.unpublish(SourceId(1)).await.unwrap();
        untrack.await.unwrap();
        assert_eq!(watcher.show(SourceId(1)), None);

        // Stopped, and a new share took the id while the share lock was held: it keeps its reading.
        session.publish(SourceId(2), info(), tone()).await.unwrap();
        watcher.track(SourceId(2), spotify_target(), true);
        let held = lock.lock().await;
        let untrack = spawn(untrack_stopped(
            session.room().state(),
            session.room().peer(),
            SourceId(2),
            watcher.clone(),
            lock.clone(),
        ));
        session.unpublish(SourceId(2)).await.unwrap();
        let mut rx = session.room().state();
        tokio::time::timeout(WAIT, rx.wait_for(|s| !listed(2)(s)))
            .await
            .unwrap()
            .unwrap();
        session.publish(SourceId(2), info(), tone()).await.unwrap();
        watcher.track(SourceId(2), spotify_target(), false);
        drop(held);
        untrack.await.unwrap();
        assert_eq!(
            watcher.show(SourceId(2)),
            Some(false),
            "the new share's reading"
        );
        close_room(&state).await;
        host.end().await;
    }
}
