//! The stage hand-off in the app: each share's setting, the events behind its note, the journal
//! of mutes, and the room's presses on this member's players. See `docs/design/stage-handoff.md`
//! and the Room control section of `ARCHITECTURE.md`.

use std::path::PathBuf;
use std::sync::Arc;

use mosh_audio::control::{self, Target};
use mosh_core::ids::SourceId;
use mosh_core::wire::MAX_SOURCES_PER_MEMBER;
use mosh_engine::Session;
use mosh_engine::handoff::{
    Handoff, HandoffEvent, Held, Journal, Policy, Support, System, repair, serve,
};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::mpsc;

use crate::commands::{AppState, Res, current_handoff};

/// "When someone else takes the stage", as the UI names it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PolicyName {
    Pause,
    Mute,
    Off,
}

impl From<PolicyName> for Policy {
    fn from(p: PolicyName) -> Self {
        match p {
            PolicyName::Pause => Policy::Pause,
            PolicyName::Mute => Policy::Mute,
            PolicyName::Off => Policy::Off,
        }
    }
}

impl From<Policy> for PolicyName {
    fn from(p: Policy) -> Self {
        match p {
            Policy::Pause => PolicyName::Pause,
            Policy::Mute => PolicyName::Mute,
            Policy::Off => PolicyName::Off,
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HeldName {
    Nothing,
    Paused,
    Muted,
}

impl From<Held> for HeldName {
    fn from(h: Held) -> Self {
        match h {
            Held::Nothing => HeldName::Nothing,
            Held::Paused => HeldName::Paused,
            Held::Muted => HeldName::Muted,
        }
    }
}

/// What this system can do for one kind of share, and the setting a new one starts with.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SupportView {
    pause: bool,
    mute: bool,
    default: PolicyName,
}

impl From<Support> for SupportView {
    fn from(s: Support) -> Self {
        SupportView {
            pause: s.pause,
            mute: s.mute,
            default: s.default_policy().into(),
        }
    }
}

/// For the share sheet: what an app share and a share of everything allow here.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportByKind {
    apps: SupportView,
    everything: SupportView,
}

pub fn support() -> SupportByKind {
    SupportByKind {
        apps: control::support(&Target::Apps(Vec::new())).into(),
        everything: control::support(&Target::Everything { except: Vec::new() }).into(),
    }
}

/// The setting for a share: the one asked for, which this system must be able to do, or the
/// default.
pub fn policy_for(support: Support, asked: Option<PolicyName>) -> Res<Policy> {
    let policy = asked.map_or_else(|| support.default_policy(), Policy::from);
    match policy {
        Policy::Pause if !support.pause => {
            Err("This system cannot pause the player of this share.".into())
        }
        Policy::Mute if !support.mute => Err("This share cannot be muted on this system.".into()),
        p => Ok(p),
    }
}

/// One share's setting and what it holds, for a reloaded UI.
#[derive(Serialize)]
pub struct HandoffView {
    source: u8,
    policy: PolicyName,
    held: HeldName,
}

pub fn status(handoff: &Handoff) -> Vec<HandoffView> {
    let mut views: Vec<HandoffView> = handoff
        .status()
        .into_iter()
        .map(|(source, _, policy, held)| HandoffView {
            source: source.0,
            policy: policy.into(),
            held: held.into(),
        })
        .collect();
    views.sort_by_key(|v| v.source);
    views
}

#[derive(Serialize, Clone)]
struct HeldEvent {
    source: u8,
    held: HeldName,
    /// What to tell the person when the shared app may be silent.
    trouble: Option<String>,
}

/// The hand-off for a room the app just entered. It tells the room which keys each share's
/// player offers.
pub fn start(
    app: &AppHandle,
    session: &Session,
) -> (Arc<Handoff>, mpsc::UnboundedReceiver<HandoffEvent>) {
    let journal = app.state::<Journaled>().0.clone();
    let (handoff, events) = Handoff::start(
        session.handoff_me(),
        session.room().state(),
        Arc::new(System),
        journal,
    );
    (
        Arc::new(handoff.with_announce(session.announce_can())),
        events,
    )
}

/// Runs the room's presses on this member's shares, each in its share's hand-off task. `None`
/// when the room's presses are already served.
pub fn serve_presses(session: &Session, handoff: &Arc<Handoff>) -> Option<JoinHandle<()>> {
    let presses = session.take_presses()?;
    Some(spawn(serve(presses, handoff.clone())))
}

/// Sends each change of what a share holds to the UI as `share://handoff`.
pub fn forward(
    app: &AppHandle,
    mut events: mpsc::UnboundedReceiver<HandoffEvent>,
) -> JoinHandle<()> {
    let app = app.clone();
    spawn(async move {
        while let Some(e) = events.recv().await {
            let held = HeldEvent {
                source: e.source.0,
                held: e.held.into(),
                trouble: e.trouble,
            };
            let _ = app.emit("share://handoff", held);
        }
    })
}

/// The mute journal every room shares.
pub struct Journaled(Journal);

/// Beside the identity key, so two instances that each set `MOSH_IDENTITY` keep their own.
fn journal_path(app: &AppHandle) -> Option<PathBuf> {
    crate::files::beside_identity(
        app.path().app_config_dir(),
        mosh_engine::handoff::JOURNAL_FILE,
    )
}

/// Opens the journal and starts the repair of any mute a crash left behind.
pub fn setup(app: &AppHandle) {
    let journal = match journal_path(app) {
        Some(p) => Journal::open(p),
        None => {
            eprintln!("mosh: no config folder for the hand-off journal; mutes are not recorded");
            Journal::in_memory()
        }
    };
    spawn(repair(journal.clone(), Arc::new(System)));
    app.manage(Journaled(journal));
}

/// Changes "When someone else takes the stage" for a live share.
#[tauri::command]
pub async fn set_handoff(state: State<'_, AppState>, source: u8, policy: PolicyName) -> Res<()> {
    if usize::from(source) >= MAX_SOURCES_PER_MEMBER {
        return Err("No such source.".into());
    }
    let handoff = current_handoff(&state).await?;
    let source = SourceId(source);
    let target = handoff
        .status()
        .into_iter()
        .find(|s| s.0 == source)
        .map(|s| s.1)
        .ok_or("This share has nothing to pause or mute.")?;
    let policy = policy_for(handoff.support(&target), Some(policy))?;
    if !handoff.set_policy(source, policy) {
        return Err("This share has ended.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Support = Support {
        pause: true,
        mute: true,
    };
    const PAUSE_ONLY: Support = Support {
        pause: true,
        mute: false,
    };

    #[test]
    fn a_setting_must_be_one_this_system_can_do() {
        assert_eq!(policy_for(BOTH, None), Ok(Policy::Pause));
        assert_eq!(policy_for(Support::default(), None), Ok(Policy::Off));
        assert_eq!(policy_for(BOTH, Some(PolicyName::Mute)), Ok(Policy::Mute));
        assert!(policy_for(PAUSE_ONLY, Some(PolicyName::Mute)).is_err());
        assert!(policy_for(Support::default(), Some(PolicyName::Pause)).is_err());
        assert_eq!(
            policy_for(Support::default(), Some(PolicyName::Off)),
            Ok(Policy::Off)
        );
    }

    #[test]
    fn the_ui_names_parse_and_print() {
        let p: PolicyName = serde_json::from_str(r#""mute""#).unwrap();
        assert_eq!(p, PolicyName::Mute);
        assert!(serde_json::from_str::<PolicyName>(r#""Mute""#).is_err());
        assert_eq!(
            serde_json::to_string(&HeldName::from(Held::Paused)).unwrap(),
            r#""paused""#
        );
        let view = SupportView::from(PAUSE_ONLY);
        assert_eq!(
            serde_json::to_string(&view).unwrap(),
            r#"{"pause":true,"mute":false,"default":"pause"}"#
        );
    }
}
