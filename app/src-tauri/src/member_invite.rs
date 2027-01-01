//! "Members' friends can ask to join": while this member hosts with the setting on, the room keeps
//! one invite labelled [`LABEL`] and hands its code to the members, whose own friends knock with
//! it. It is kept as the Discord invite is (`presence/offer.rs`): everyone who uses it knocks, it
//! lasts 15 minutes, a fresh one replaces it after 10, and a kick replaces it at once. The host's
//! own friend walks in with it while "Friends can walk in" is on. See
//! `docs/design/invite-friends.md`.

use std::sync::Arc;

use mosh_core::invite::InviteInfo;
use mosh_engine::{Room, Session};
use tauri::{AppHandle, Manager};
use tokio::sync::watch;

use crate::presence::offer::{Kept, labelled};
use crate::presence::{OFFERING, Offering, sleep_until_some};

/// The label of the invites this module keeps. No link from the invite panel may take it.
pub const LABEL: &str = "Member invite";

/// Whether `invite` is one of them.
pub fn is_member_invite(invite: &InviteInfo) -> bool {
    labelled(invite, LABEL)
}

#[derive(Clone, Copy, Default)]
struct Setting {
    on: bool,
    /// Grows each time it turns on, so a follower that missed a quick off and on still starts
    /// afresh.
    generation: u64,
}

/// The setting, for the whole run of the app. Off until it is set.
#[derive(Default)]
pub struct MemberInvites(watch::Sender<Setting>);

impl MemberInvites {
    pub fn set(&self, on: bool) {
        self.0.send_if_modified(|s| {
            let changed = s.on != on;
            if changed && on {
                s.generation = s.generation.wrapping_add(1);
            }
            s.on = on;
            changed
        });
    }
}

/// Keeps the invite of the room of `session`, in a new room or after a host change, until the
/// room closes.
pub async fn follow(app: AppHandle, session: Arc<Session>) {
    let setting = app.state::<MemberInvites>().0.subscribe();
    follow_room(session.room(), setting, OFFERING).await;
}

async fn follow_room(room: &Room, mut setting: watch::Receiver<Setting>, offering: Offering) {
    let mut gate = room.gate_watch();
    let mut invite = Kept::new(LABEL, offering, setting.borrow().generation);
    let mut seen_kicks = gate.borrow().kicks;
    loop {
        let Setting { on, generation } = *setting.borrow_and_update();
        let view = gate.borrow_and_update().clone();
        // As for the Discord invite: the gate says `hosting` once the room takes host commands.
        let want = on && view.hosting && room.is_host();
        // Members hold the code, and a kicked one keeps it.
        if want && view.kicks > seen_kicks {
            invite.rotate_now();
        }
        seen_kicks = view.kicks;
        // Before the step, so a code is out of the members' hands before its invite goes. The
        // room sends on only a change. A guest has none to hand out, and the room says so.
        let _ = room.set_member_invite(invite.shared(&view.invites, want));
        let wake = invite
            .step(room, &mut gate, want, generation, &view, |_| {})
            .await;
        tokio::select! {
            changed = gate.changed() => if changed.is_err() { return },
            changed = setting.changed() => if changed.is_err() { return },
            () = sleep_until_some(wake) => {}
        }
    }
}

#[cfg(test)]
mod tests;
