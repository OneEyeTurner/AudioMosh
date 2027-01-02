//! How this member's sound travels right now, for the Network settings: read once a second off every
//! audio thread. Each figure is measured, or `None`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use mosh_audio::playback;
use mosh_audio::receive::StreamStats;
use mosh_core::ids::{MemberIdx, StreamKey};
use mosh_core::loss::{Loss, LossWindow};
use mosh_core::room::RoomState;
use tokio::sync::watch;

use super::Sink;
use super::monitor::{self, OwnCopy};
use crate::Room;
use crate::room::HostLink;

const EVERY: Duration = Duration::from_secs(1);
/// How often the output's bus is looked up: the session manager can move the sound to a headset that
/// connects, and tells no one here. The app asks PipeWire for a Discord share as often.
const WIRELESS_EVERY: Duration = Duration::from_secs(5);

/// [`super::Session::network_now`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkNow {
    pub link: HostLink,
    /// The stream on stage that sounds here, the first seat's when several do.
    pub heard: Option<Heard>,
    /// What the output adds, as [`playback::PlaybackHandle::output_ms`] has it. `None` for a WAV
    /// and for no output.
    pub output_ms: Option<u16>,
    /// Whether the output is a Bluetooth one, `None` when that is not known ([`playback::wireless`]).
    pub wireless: Option<bool>,
}

/// How a stream that sounds arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// Over the last [`mosh_core::loss::WINDOW_MS`], or `None` while it has just started.
    pub loss: Option<Loss>,
    /// The decoded audio that waits to play, smoothed over half a second.
    pub buffer_ms: u16,
    pub target_ms: u16,
}

type Streams = Vec<(StreamKey, StreamStats)>;

/// The first seat's stream that put sound into the mix since `before`. My own share's is my copy of
/// it, while one plays.
fn sounding<'a>(
    state: &RoomState,
    me: MemberIdx,
    copy: Option<OwnCopy>,
    before: &Streams,
    now: &'a Streams,
) -> Option<&'a (StreamKey, StreamStats)> {
    state.stage.iter().find_map(|seat| {
        let mine = seat.key.member == me && copy.is_some_and(|c| c.source == seat.key.source);
        let key = if mine { monitor::KEY } else { seat.key };
        let (_, was) = before.iter().find(|(k, _)| *k == key)?;
        now.iter().find(|(k, s)| *k == key && s.blocks > was.blocks)
    })
}

/// Reads the figures into `shown` until the session ends.
pub(super) async fn run(
    room: Arc<Room>,
    mut sink: watch::Receiver<Arc<Sink>>,
    copy: watch::Receiver<Option<OwnCopy>>,
    shown: watch::Sender<NetworkNow>,
) {
    let start = Instant::now();
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut before = Streams::new();
    let mut window: Option<(StreamKey, LossWindow)> = None;
    let mut wireless: Option<(Instant, Option<bool>)> = None;
    loop {
        tick.tick().await;
        let (switched, streams, output_ms) = {
            let switched = sink.has_changed().unwrap_or(false);
            let sink = sink.borrow_and_update();
            (switched, sink.streams(), sink.output_ms())
        };
        if switched || output_ms.is_none() {
            wireless = None;
        }
        if output_ms.is_some() && wireless.is_none_or(|(at, _)| at.elapsed() >= WIRELESS_EVERY) {
            let seen = tokio::task::spawn_blocking(playback::wireless).await;
            wireless = Some((Instant::now(), seen.unwrap_or(None)));
        }
        let heard = {
            let (state, copy) = (room.state(), *copy.borrow());
            let state = state.borrow();
            sounding(&state, room.me(), copy, &before, &streams).map(|&(key, stats)| {
                let window = match &mut window {
                    Some((k, window)) if *k == key => window,
                    other => &mut other.insert((key, LossWindow::default())).1,
                };
                Heard {
                    loss: window.read(start.elapsed().as_millis() as u64, stats.jitter),
                    buffer_ms: whole_ms(stats.target_ms + stats.error_ms),
                    target_ms: whole_ms(stats.target_ms),
                }
            })
        };
        before = streams;
        shown.send_replace(NetworkNow {
            link: room.host_link(),
            heard,
            output_ms: output_ms.map(whole_ms),
            wireless: wireless.and_then(|(_, w)| w),
        });
    }
}

fn whole_ms(ms: f64) -> u16 {
    ms.round().clamp(0.0, f64::from(u16::MAX)) as u16
}
