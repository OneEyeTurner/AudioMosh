//! "Hear it with the room" as the Network settings show it: whether this member hears its own app
//! share with the room, and why not. The engine decides (`mosh_core::monitor`).

use std::sync::Arc;

use mosh_core::monitor::{Blocked, Refusal, Status};
use mosh_engine::Session;
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter};

/// `HearBlock` in `network.ts`, without the ones the page tells from the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    DiscordShare,
    CannotMove,
    NotAnApp,
    /// The copy or the output is silent. The engine tries again by itself.
    NoSound,
    /// The player could not be silenced, for a reason with no sentence of its own.
    Failed,
}

/// The payload of `room://hearing`, `Hearing` in `network.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HearView {
    Idle,
    On { heard_ms: u16, at_floor: bool },
    Blocked { why: Why },
}

impl From<&Status> for HearView {
    fn from(status: &Status) -> Self {
        let why = match *status {
            Status::Idle => return HearView::Idle,
            Status::On { heard_ms, at_floor } => return HearView::On { heard_ms, at_floor },
            Status::Blocked(ref why) => match why {
                Blocked::NotAnApp => Why::NotAnApp,
                Blocked::NoOutput | Blocked::Dry => Why::NoSound,
                Blocked::Refused(Refusal::DiscordShare) => Why::DiscordShare,
                Blocked::Refused(Refusal::Fixed(_)) => Why::CannotMove,
                Blocked::Refused(Refusal::Other(_)) => Why::Failed,
            },
        };
        HearView::Blocked { why }
    }
}

/// While `session` is open, sends the UI `room://hearing` as the room opens and each time it
/// changes.
pub fn forward(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, mut status) = (app.clone(), session.hear_with_room());
    spawn(async move {
        loop {
            let view = HearView::from(&*status.borrow_and_update());
            let _ = app.emit("room://hearing", view);
            if status.changed().await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_status_reaches_the_page_as_it_reads_it() {
        let blocked =
            |why, view: &str| (Status::Blocked(why), json!({"kind":"blocked","why":view}));
        for (status, view) in [
            (Status::Idle, json!({"kind": "idle"})),
            (
                Status::On {
                    heard_ms: 320,
                    at_floor: true,
                },
                json!({"kind": "on", "heardMs": 320, "atFloor": true}),
            ),
            blocked(Blocked::NotAnApp, "notAnApp"),
            blocked(Blocked::NoOutput, "noSound"),
            blocked(Blocked::Dry, "noSound"),
            blocked(Blocked::Refused(Refusal::DiscordShare), "discordShare"),
            blocked(Blocked::Refused(Refusal::Fixed("mpv".into())), "cannotMove"),
            blocked(
                Blocked::Refused("no session manager is running".into()),
                "failed",
            ),
        ] {
            assert_eq!(
                serde_json::to_value(HearView::from(&status)).unwrap(),
                view,
                "{status:?}"
            );
        }
    }
}
