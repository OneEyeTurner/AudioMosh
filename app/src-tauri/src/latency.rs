use std::collections::HashMap;
use std::sync::Arc;

use mosh_core::latency::Level;
use mosh_engine::{Delays, Session};
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter};

/// One member's delay to the host, as `room://latency` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatencyView {
    pub member: u8,
    /// How long after the host sends audio the member hears it, in ms: `network_ms` plus
    /// `own_ms`, or `network_ms` alone from a member that reports no own delay.
    pub heard_ms: u16,
    pub level: Level,
    /// The way out: half the round trip the host measured.
    pub network_ms: u16,
    /// The member's own buffer and output, or `None` from a member that reports none.
    pub own_ms: Option<u16>,
}

/// The rows for `delays`. `shown` holds the level each member last showed, so a figure on an
/// edge keeps its color, and forgets a member the table drops.
pub fn latency_views(delays: &Delays, shown: &mut HashMap<u8, Level>) -> Vec<LatencyView> {
    shown.retain(|m, _| delays.iter().any(|(d, _)| d.0 == *m));
    delays
        .iter()
        .map(|(m, d)| {
            let heard = d.heard();
            let level = heard.level_after(shown.get(&m.0).copied());
            shown.insert(m.0, level);
            LatencyView {
                member: m.0,
                heard_ms: heard.ms(),
                level,
                network_ms: d.one_way_ms(),
                own_ms: d.own_ms,
            }
        })
        .collect()
}

/// While `session` is open, sends the UI the host's table as `room://latency` each time it
/// changes.
pub fn forward(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, session) = (app.clone(), session.clone());
    spawn(async move {
        let mut delays = session.room().delays();
        let mut shown = HashMap::new();
        loop {
            let views = latency_views(&delays.borrow_and_update(), &mut shown);
            let _ = app.emit("room://latency", views);
            if delays.changed().await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use mosh_core::ids::MemberIdx;
    use mosh_core::latency::Delay;

    use super::*;

    #[test]
    fn a_row_shows_what_the_member_hears_and_a_row_without_its_own_delay_the_network() {
        let delays = vec![
            (
                MemberIdx(1),
                Delay {
                    rtt_ms: 49,
                    own_ms: Some(288),
                },
            ),
            (
                MemberIdx(2),
                Delay {
                    rtt_ms: 280,
                    own_ms: None,
                },
            ),
        ];
        let json = serde_json::to_value(latency_views(&delays, &mut HashMap::new())).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                { "member": 1, "heardMs": 313, "level": "good", "networkMs": 25, "ownMs": 288 },
                { "member": 2, "heardMs": 140, "level": "fair", "networkMs": 140, "ownMs": null },
            ])
        );
    }

    #[test]
    fn a_row_keeps_its_level_on_an_edge_until_the_member_leaves() {
        let at = |own| {
            vec![(
                MemberIdx(1),
                Delay {
                    rtt_ms: 20,
                    own_ms: Some(own),
                },
            )]
        };
        let level = |views: Vec<LatencyView>| views[0].level;
        let mut shown = HashMap::new();
        assert_eq!(level(latency_views(&at(320), &mut shown)), Level::Good);
        assert_eq!(level(latency_views(&at(350), &mut shown)), Level::Good);
        assert_eq!(level(latency_views(&at(380), &mut shown)), Level::Fair);
        assert_eq!(level(latency_views(&at(330), &mut shown)), Level::Fair);
        latency_views(&Vec::new(), &mut shown);
        assert_eq!(level(latency_views(&at(330), &mut shown)), Level::Good);
    }
}
