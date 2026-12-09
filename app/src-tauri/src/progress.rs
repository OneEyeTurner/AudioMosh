//! How far each share in the room has played, for the stage's line, and the seek of my own
//! queued track. See `docs/design/song-progress.md`.
//!
//! Each time is heard time: the room's time at the track's speed, as the host shows it. The
//! page stamps each view with its own clock when it arrives and runs it on from there.

use mosh_core::progress::MAX_LENGTH_MS;
use mosh_engine::{Progresses, Session};
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter, State};

use crate::commands::{AppState, Res, current_session, err};

/// How far one share has played, as of now.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProgressView {
    pub member: u8,
    pub source: u8,
    pub at_ms: u32,
    pub length_ms: u32,
    pub paused: bool,
}

/// Every share's progress, run on to now.
pub fn views(all: &Progresses) -> Vec<ProgressView> {
    all.iter()
        .map(|(k, t)| {
            let p = t.now();
            ProgressView {
                member: k.member.0,
                source: k.source.0,
                at_ms: p.at_ms,
                length_ms: p.length_ms,
                paused: p.paused,
            }
        })
        .collect()
}

/// Sends every share's progress to the UI as `room://progress` each time one changes. The host
/// changes each at most every 2 s, so no gap is needed here.
pub fn forward(app: &AppHandle, session: &Session) -> JoinHandle<()> {
    let app = app.clone();
    let mut rx = session.room().progress();
    spawn(async move {
        loop {
            let all = views(&rx.borrow_and_update());
            let _ = app.emit("room://progress", all);
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
}

/// Moves my track on stage to `at_ms` of heard time, so at its speed. Everyone hears it from
/// there, and the line follows once the room's progress does.
#[tauri::command]
pub async fn seek_queue(state: State<'_, AppState>, at_ms: u32) -> Res<()> {
    if at_ms > MAX_LENGTH_MS {
        return Err("That point is past any track.".into());
    }
    current_session(&state)
        .await?
        .seek_queue(at_ms)
        .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
    use mosh_core::progress::Progress;
    use mosh_engine::Timed;
    use std::time::{Duration, Instant};

    #[test]
    fn a_playing_share_runs_on_to_now_and_a_paused_one_stays() {
        let at = Instant::now() - Duration::from_secs(3);
        let timed = |member, paused| {
            (
                StreamKey {
                    member: MemberIdx(member),
                    source: SourceId::QUEUE,
                },
                Timed {
                    progress: Progress {
                        at_ms: 10_000,
                        length_ms: 200_000,
                        paused,
                    },
                    at,
                },
            )
        };
        let v = views(&[timed(1, false), timed(2, true)].into_iter().collect());
        assert_eq!((v[0].member, v[0].source), (1, SourceId::QUEUE.0));
        assert!((13_000..14_000).contains(&v[0].at_ms), "{}", v[0].at_ms);
        assert_eq!((v[1].at_ms, v[1].paused), (10_000, true));
    }

    #[test]
    fn the_page_gets_camel_case_fields() {
        let v = ProgressView {
            member: 1,
            source: 255,
            at_ms: 2,
            length_ms: 3,
            paused: false,
        };
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"member":1,"source":255,"atMs":2,"lengthMs":3,"paused":false}"#
        );
    }
}
