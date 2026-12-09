//! Action lasers and menu presence on this screen: each shot the room fires, who works in which
//! menu, and the command that tells the room which menu this member has open. The rules live in
//! `mosh_core::shot` and `mosh_core::busy`; the engine carries them.

use std::sync::{Arc, Mutex};

use mosh_core::busy::Menu;
use mosh_core::shot::Shot;
use mosh_engine::{AtWork, Session};
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::broadcast::error::RecvError;

use crate::commands::{AppState, Res, current_session};
use crate::settings::SettingsStore;

/// One laser, as `room://shot` carries it: who shot, and the `data-aim` of what it hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShotView {
    pub from: u8,
    pub aim: String,
}

pub fn shot_view(shot: &Shot) -> ShotView {
    ShotView {
        from: shot.from.0,
        aim: shot.target.to_string(),
    }
}

/// One member at work, as `room://busy` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusyView {
    pub member: u8,
    pub menu: &'static str,
}

pub fn busy_views(at_work: &AtWork) -> Vec<BusyView> {
    at_work
        .iter()
        .map(|(m, menu)| BusyView {
            member: m.0,
            menu: menu.name(),
        })
        .collect()
}

/// The menu this window has open, whether or not the room may know it.
#[derive(Default)]
pub struct OpenMenu(Mutex<Option<Menu>>);

impl OpenMenu {
    fn get(&self) -> Option<Menu> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, menu: Option<Menu>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = menu;
    }
}

/// What the room may know of this window's menu: none while "Show the room when I'm in a menu"
/// is off.
fn shown(app: &AppHandle) -> Option<Menu> {
    let on = app.state::<SettingsStore>().get().menu_presence;
    app.state::<OpenMenu>().get().filter(|_| on)
}

/// While `session` is open, sends the UI each shot as `room://shot` and the board as
/// `room://busy` each time it changes, and tells the room the menu this window has open.
pub fn forward(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    spawn(async move {
        let room = session.room();
        room.set_busy(shown(&app));
        let mut shots = room.shots();
        let mut at_work = room.at_work();
        let _ = app.emit("room://busy", busy_views(&at_work.borrow_and_update()));
        loop {
            tokio::select! {
                shot = shots.recv() => match shot {
                    Ok(shot) => {
                        let _ = app.emit("room://shot", shot_view(&shot));
                    }
                    // A late laser would point at something that changed again.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                },
                changed = at_work.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let views = busy_views(&at_work.borrow_and_update());
                    let _ = app.emit("room://busy", views);
                }
            }
        }
    })
}

/// Tells the room this window's menu again after "Show the room when I'm in a menu" changed, or
/// none while it is off. Runs on its own, like `commands::apply_room_control`.
pub(crate) fn apply_menu_presence(app: &AppHandle) {
    let app = app.clone();
    spawn(async move {
        if let Ok(session) = current_session(&app.state::<AppState>()).await {
            session.room().set_busy(shown(&app));
        }
    });
}

/// The menu this window opened, by the app's name (`settings`, `library`, `share`, `invite`,
/// `sequencer`, `temperament`; any other name is `other`), or `None` once it closed. The room
/// learns it while "Show the room when I'm in a menu" is on. Outside a room it is kept for the
/// next one.
#[tauri::command]
pub async fn set_menu(app: AppHandle, state: State<'_, AppState>, menu: Option<String>) -> Res<()> {
    let menu = menu.map(|m| Menu::from_name(&m).unwrap_or(Menu::Other));
    app.state::<OpenMenu>().set(menu);
    if let Ok(session) = current_session(&state).await {
        session.room().set_busy(shown(&app));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mosh_core::ids::MemberIdx;
    use mosh_core::remote::MediaAction;
    use mosh_core::shot::Target;

    use super::*;

    #[test]
    fn the_page_gets_the_aim_of_each_shot_and_the_name_of_each_menu() {
        let shot = Shot {
            from: MemberIdx(2),
            target: Target::Row(42),
        };
        assert_eq!(
            serde_json::to_value(shot_view(&shot)).unwrap(),
            serde_json::json!({ "from": 2, "aim": "queue-row:42" })
        );
        let key = Shot {
            from: MemberIdx(0),
            target: Target::Key(MediaAction::PlayPause),
        };
        assert_eq!(shot_view(&key).aim, "key:play-pause");
        let at_work = vec![(MemberIdx(1), Menu::Settings), (MemberIdx(3), Menu::Other)];
        assert_eq!(
            serde_json::to_value(busy_views(&at_work)).unwrap(),
            serde_json::json!([
                { "member": 1, "menu": "settings" },
                { "member": 3, "menu": "other" },
            ])
        );
    }
}
