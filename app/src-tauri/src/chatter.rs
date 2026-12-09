//! Speech bubbles on this screen: what each alien says, as the UI shows it, and the commands
//! that make this member's alien say something. The rules live in `mosh_core::chatter`, and
//! `mosh_engine::chatter` runs this member's own alien. Nothing here logs what anyone typed.

use std::collections::BTreeMap;
use std::sync::Arc;

use mosh_core::chatter::{Cue, Feeling, MAX_WORDS_GRAPHEMES, Reaction, Say, Words};
use mosh_core::ids::MemberIdx;
use mosh_core::temper::Temperament;
use mosh_engine::{Bubble, Session};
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
    /// How the bubble feels, by name: `plain` for a reaction, a line's own feeling for a quip or
    /// an answer, and what its sender picked for typed words.
    pub feeling: &'static str,
    #[serde(flatten)]
    pub body: BubbleBody,
}

/// What member `me` sees of `bubble`, or `None` when its settings hide it. Hiding bubbles hides
/// words, quips and answers; a silent temperament (chatty 0) hides the other aliens' quips and
/// answers. Reactions always show.
pub fn view(
    bubble: &Bubble,
    me: MemberIdx,
    temper: &Temperament,
    bubbles: bool,
) -> Option<BubbleView> {
    let said = &bubble.said;
    let body = match &said.say {
        Say::React(r) => BubbleBody::React { reaction: *r },
        _ if !bubbles => return None,
        Say::Typed(w) => BubbleBody::Words {
            text: w.as_str().to_owned(),
        },
        Say::Quip(_) | Say::Reply(_) if temper.silent() && said.from != me => return None,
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
        feeling: bubble.feeling.name(),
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
        let show = |bubble: &Bubble| {
            let s = settings();
            if let Some(v) = view(bubble, session.room().me(), &s.temperament, s.bubbles) {
                let _ = app.emit("room://bubble", v);
            }
        };
        let temper = || settings().temperament;
        mosh_engine::chatter::run(session.room(), session.as_ref(), temper, roller(), show).await;
    })
}

const WORDS_RULE: &str = "Say something short: 1 to 40 characters on one line.";
const _: () = assert!(MAX_WORDS_GRAPHEMES == 40);

/// Has this member's alien say `text` in `feeling` (`plain` for none), cleaned as the host will
/// clean it. The host shows it unless this member spoke less than 5 s ago, and a host on an older
/// version shows the words plainly.
#[tauri::command]
pub async fn say(state: State<'_, AppState>, text: String, feeling: String) -> Res<()> {
    let words = Words::new(&text).ok_or(WORDS_RULE)?;
    let feeling = Feeling::named(&feeling).ok_or("That is not a feeling.")?;
    current_session(&state)
        .await?
        .room()
        .say(Say::Typed(words), feeling);
    Ok(())
}

/// What the temperament sheet shows of a temperament: how a new song's quips split by feeling,
/// and one of them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    /// Each feeling with lines about a new song, by name, and its share; they add up to one.
    shares: BTreeMap<&'static str, f64>,
    line: Line,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Line {
    text: &'static str,
    feeling: &'static str,
}

fn preview(temper: &Temperament, draw: u32) -> Preview {
    let quip = Cue::SongChange.sample(temper, draw);
    Preview {
        shares: Cue::SongChange
            .shares(temper)
            .into_iter()
            .map(|(f, s)| (f.name(), s))
            .collect(),
        line: Line {
            text: quip.text(),
            feeling: quip.feeling().name(),
        },
    }
}

/// How an alien of `temperament` would talk about a new song, with a fresh line each call. It
/// says nothing to the room.
#[tauri::command]
pub fn temper_preview(temperament: Temperament) -> Preview {
    preview(&temperament, rand::random())
}

/// Pops `reaction` over this member's alien. The host shows 3 at once, then one every 2 s.
#[tauri::command]
pub async fn react(state: State<'_, AppState>, reaction: Reaction) -> Res<()> {
    current_session(&state)
        .await?
        .room()
        .say(Say::React(reaction), Feeling::Plain);
    Ok(())
}

#[cfg(test)]
mod tests {
    use mosh_core::chatter::{Chatter, Quip, Reply, Said};

    use super::*;

    const ME: MemberIdx = MemberIdx(1);
    const THEM: MemberIdx = MemberIdx(2);

    fn said(from: MemberIdx, say: Say) -> Bubble {
        let feeling = mosh_core::chatter::feeling_of(&say, Feeling::Confused);
        Bubble {
            said: Said { id: 4, from, say },
            feeling,
        }
    }

    fn all(from: MemberIdx) -> [Bubble; 4] {
        [
            said(from, Say::Typed(Words::new("hi").unwrap())),
            said(from, Say::Quip(Quip::new(Cue::SongChange, 0).unwrap())),
            said(from, Say::Reply(Reply::new(3, 0).unwrap())),
            said(from, Say::React(Reaction::TractorBeam)),
        ]
    }

    fn kinds(from: MemberIdx, chatter: Chatter, bubbles: bool) -> Vec<&'static str> {
        let temper = Temperament::from_chatter(chatter);
        all(from)
            .iter()
            .filter_map(|b| view(b, ME, &temper, bubbles))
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
        let [words, quip, reply, react] = all(THEM).map(|b| {
            serde_json::to_value(view(&b, ME, &Temperament::default(), true).unwrap()).unwrap()
        });
        assert_eq!(
            words,
            serde_json::json!({ "id": 4, "from": 2, "auto": false, "feeling": "confused", "kind": "words", "text": "hi" })
        );
        // A line shows the feeling it was written in, whatever its sender claimed.
        assert_eq!(
            quip["feeling"],
            Quip::new(Cue::SongChange, 0).unwrap().feeling().name()
        );
        assert_eq!(reply["feeling"], Reply::new(3, 0).unwrap().feeling().name());
        assert_eq!(quip["text"], "New song! Recalibrating my antennae.");
        assert_eq!(
            (&quip["kind"], &quip["auto"]),
            (&"quip".into(), &true.into())
        );
        assert_eq!((&reply["kind"], &reply["to"]), (&"reply".into(), &3.into()));
        assert_eq!(
            react,
            serde_json::json!({ "id": 4, "from": 2, "auto": false, "feeling": "plain", "kind": "react", "reaction": "tractorBeam" })
        );
    }

    /// The sheet reads `{ shares: { excited: 0.3, ... }, line: { text, feeling } }`.
    #[test]
    fn a_preview_names_the_feelings_and_draws_a_line_about_a_new_song() {
        let p = serde_json::to_value(preview(&Temperament::default(), 7)).unwrap();
        let shares = p["shares"].as_object().unwrap();
        assert!(
            shares
                .keys()
                .all(|k| Feeling::named(k).is_some_and(|f| f != Feeling::Plain))
        );
        let sum: f64 = shares.values().map(|v| v.as_f64().unwrap()).sum();
        assert!((sum - 1.0).abs() < 1e-9, "{sum}");
        let line = Cue::SongChange.sample(&Temperament::default(), 7);
        assert_eq!(p["line"]["text"], line.text());
        assert_eq!(p["line"]["feeling"], line.feeling().name());
        assert!(shares.contains_key(line.feeling().name()));
    }
}
