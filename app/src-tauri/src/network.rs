//! The Network settings' "Right now": how this member's sound travels, as the engine reads it once a
//! second. A figure the engine does not have goes as `null`, and the page says why.

use std::sync::Arc;

use mosh_engine::{HostLink, HostPath, NetworkNow, Session};
use serde::Serialize;
use tauri::async_runtime::{JoinHandle, spawn};
use tauri::{AppHandle, Emitter};

/// The payload of `room://network`, `NetworkNow` in `network.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    trip: TripView,
    heard: Option<HeardView>,
    output_ms: Option<u16>,
    wireless: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum TripView {
    Hosting,
    Down,
    Direct { rtt_ms: u16 },
    Relay { rtt_ms: u16, name: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct HeardView {
    loss: Option<LossView>,
    buffer_ms: u16,
    target_ms: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct LossView {
    lost_pct: f64,
    late_pct: f64,
}

impl From<&NetworkNow> for NetworkView {
    fn from(now: &NetworkNow) -> Self {
        NetworkView {
            trip: match &now.link {
                HostLink::Hosting => TripView::Hosting,
                HostLink::Down => TripView::Down,
                &HostLink::Guest { rtt_ms, ref path } => match path {
                    HostPath::Direct => TripView::Direct { rtt_ms },
                    HostPath::Relay(name) => TripView::Relay {
                        rtt_ms,
                        name: name.clone(),
                    },
                },
            },
            heard: now.heard.map(|h| HeardView {
                loss: h.loss.map(|l| LossView {
                    lost_pct: l.lost_pct,
                    late_pct: l.late_pct,
                }),
                buffer_ms: h.buffer_ms,
                target_ms: h.target_ms,
            }),
            output_ms: now.output_ms,
            wireless: now.wireless,
        }
    }
}

/// While `session` is open, sends the UI `room://network` each second.
pub fn forward(app: &AppHandle, session: &Arc<Session>) -> JoinHandle<()> {
    let (app, mut now) = (app.clone(), session.network_now());
    spawn(async move {
        loop {
            let view = NetworkView::from(&*now.borrow_and_update());
            let _ = app.emit("room://network", view);
            if now.changed().await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use mosh_engine::Heard;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_figure_the_engine_does_not_have_reaches_the_page_as_null() {
        let view = |now: &NetworkNow| serde_json::to_value(NetworkView::from(now)).unwrap();
        let mut now = NetworkNow {
            link: HostLink::Hosting,
            ..NetworkNow::default()
        };
        assert_eq!(
            view(&now),
            json!({"trip": {"kind": "hosting"}, "heard": null, "outputMs": null, "wireless": null})
        );
        now = NetworkNow {
            link: HostLink::Guest {
                rtt_ms: 48,
                path: HostPath::Relay("euw1.example".into()),
            },
            heard: Some(Heard {
                loss: None,
                buffer_ms: 204,
                target_ms: 200,
            }),
            output_ms: Some(38),
            wireless: Some(true),
        };
        assert_eq!(
            view(&now),
            json!({
                "trip": {"kind": "relay", "rttMs": 48, "name": "euw1.example"},
                "heard": {"loss": null, "bufferMs": 204, "targetMs": 200},
                "outputMs": 38,
                "wireless": true,
            })
        );
    }
}
