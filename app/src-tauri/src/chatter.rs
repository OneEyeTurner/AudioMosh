//! Speech bubbles on this screen: what each alien says, as the UI shows it, and the commands
//! that make this member's alien say something. The rules live in `mosh_core::chatter`, and
//! `mosh_engine::chatter` runs this member's own alien. Nothing here logs what anyone typed.

use std::sync::Arc;

use mosh_core::chatter::{Chatter, MAX_WORDS_GRAPHEMES, Reaction, Said, Say, Words};
use mosh_core::ids::MemberIdx;
use mosh_engine::Session;
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{AppState, Res, current_session};
use crate::settings::SettingsStore;

/// What a bubble says, for the UI. Text is plain: the UI shows it isolated (`<bdi>`), never as
/// markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BubbleBody {
    /// Words a member typed, cleaned by the host.
    Words { text: String },
    /// A canned line from this build's table, about what the stage did.
    Quip { text: String },
    /// A canned answer to bubble `to`.
    Reply { text: String, to: u64 },
    /// A reaction the UI draws over the alien.
    React { reaction: Reaction },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BubbleView {
    pub id: u64,
    pub from: u8,
    /// A quip or an answer, which the alien said on its own.
    pub auto: bool,
    #[serde(flatten)]
    pub body: BubbleBody,
}

/// What member `me` sees of `said`, or `None` when its settings hide it. Hiding bubbles hides
/// words, quips and answers; Off hides the other aliens' quips and answers. Reactions always show.
pub fn view(said: &Said, me: MemberIdx, chatter: Chatter, bubbles: bool) -> Option<BubbleView> {
    let body = match &said.say {
        Say::React(r) => BubbleBody::React { reaction: *r },
        _ if !bubbles => return None,
        Say::Typed(w) => BubbleBody::Words {
            text: w.as_str().to_owned(),
        },
        Say::Quip(_) | Say::Reply(_) if chatter == Chatter::Off && said.from != me => return None,
        Say::Quip(q) => BubbleBody::Quip {
            text: q.text().to_owned(),
        },
        Say::Reply(r) => BubbleBody::Reply {
            text: r.text().to_owned(),
            to: r.to(),
        },
    };
    Some(BubbleView {
        id: said.id,
        from: said.from.0,
        auto: said.say.is_automatic(),
        body,
    })
}

/// The draws this member's alien makes its choices with. A debug build takes a fixed one from
/// `MOSH_E2E_ROLL`, so the proof journey's aliens always speak and always answer.
fn roller() -> Box<dyn FnMut() -> u32 + Send> {
    #[cfg(debug_assertions)]
    if let Some(r) = crate::e2e::roll_override() {
        return Box::new(move || r);
    }
    Box::new(rand::random)
}

/// Runs this member's alien while `session` is open, and hands the UI each bubble it may show.
pub fn follow(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    spawn(async move {
        let settings = || app.state::<SettingsStore>().get();
        let show = |said: &Said| {
            let s = settings();
            if let Some(v) = view(said, session.room().me(), s.chatter, s.bubbles) {
                let _ = app.emit("room://bubble", v);
            }
        };
        let level = || settings().chatter;
        mosh_engine::chatter::run(session.room(), level, roller(), show).await;
    })
}

const WORDS_RULE: &str = "Say something short: 1 to 40 characters on one line.";
const _: () = assert!(MAX_WORDS_GRAPHEMES == 40);

/// Has this member's alien say `text`, cleaned as the host will clean it. The host shows it
/// unless this member spoke less than 5 s ago.
#[tauri::command]
pub async fn say(state: State<'_, AppState>, text: String) -> Res<()> {
    let words = Words::new(&text).ok_or(WORDS_RULE)?;
    current_session(&state).await?.room().say(Say::Typed(words));
    Ok(())
}

/// Pops `reaction` over this member's alien. The host shows 3 at once, then one every 2 s.
#[tauri::command]
pub async fn react(state: State<'_, AppState>, reaction: Reaction) -> Res<()> {
    current_session(&state)
        .await?
        .room()
        .say(Say::React(reaction));
    Ok(())
}

#[cfg(test)]
mod tests {
    use mosh_core::chatter::{Cue, Quip, Reply};

    use super::*;

    const ME: MemberIdx = MemberIdx(1);
    const THEM: MemberIdx = MemberIdx(2);

    fn said(from: MemberIdx, say: Say) -> Said {
        Said { id: 4, from, say }
    }

    fn all(from: MemberIdx) -> [Said; 4] {
        [
            said(from, Say::Typed(Words::new("hi").unwrap())),
            said(from, Say::Quip(Quip::new(Cue::SongChange, 0).unwrap())),
            said(from, Say::Reply(Reply::new(3, 0).unwrap())),
            said(from, Say::React(Reaction::TractorBeam)),
        ]
    }

    fn kinds(from: MemberIdx, chatter: Chatter, bubbles: bool) -> Vec<&'static str> {
        all(from)
            .iter()
            .filter_map(|s| view(s, ME, chatter, bubbles))
            .map(|v| match v.body {
                BubbleBody::Words { .. } => "words",
                BubbleBody::Quip { .. } => "quip",
                BubbleBody::Reply { .. } => "reply",
                BubbleBody::React { .. } => "react",
            })
            .collect()
    }

    #[test]
    fn settings_hide_what_they_say_and_reactions_always_show() {
        let every = ["words", "quip", "reply", "react"];
        assert_eq!(kinds(THEM, Chatter::Rare, true), every);
        assert_eq!(kinds(THEM, Chatter::Lively, true), every);
        assert_eq!(kinds(THEM, Chatter::Off, true), ["words", "react"]);
        assert_eq!(kinds(ME, Chatter::Off, true), every, "your own still show");
        for chatter in [Chatter::Off, Chatter::Rare] {
            assert_eq!(kinds(THEM, chatter, false), ["react"]);
            assert_eq!(kinds(ME, chatter, false), ["react"]);
        }
    }

    #[test]
    fn the_ui_gets_text_from_this_build_and_ids_for_the_rest() {
        let [words, quip, reply, react] = all(THEM)
            .map(|s| serde_json::to_value(view(&s, ME, Chatter::Rare, true).unwrap()).unwrap());
        assert_eq!(
            words,
            serde_json::json!({ "id": 4, "from": 2, "auto": false, "kind": "words", "text": "hi" })
        );
        assert_eq!(quip["text"], "New song! Recalibrating my antennae.");
        assert_eq!(
            (&quip["kind"], &quip["auto"]),
            (&"quip".into(), &true.into())
        );
        assert_eq!((&reply["kind"], &reply["to"]), (&"reply".into(), &3.into()));
        assert_eq!(
            react,
            serde_json::json!({ "id": 4, "from": 2, "auto": false, "kind": "react", "reaction": "tractorBeam" })
        );
    }
}
