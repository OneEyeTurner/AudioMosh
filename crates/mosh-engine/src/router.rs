//! The host's forwarding table. One code path serves remote guests and the host's own member.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use bytes::Bytes;
use iroh::endpoint::Connection;
use mosh_core::ids::{MemberIdx, SourceId, StreamKey};
use mosh_core::playing::Shown;
use mosh_core::room::RoomState;
use mosh_core::shot::Shot;
use mosh_core::wire::{
    AudioHeader, DATAGRAM_HEADER_LEN, HostMsg, ProfileJoinCode, encode_datagram,
};
use tokio::sync::{broadcast, mpsc, watch};

use crate::{AtWork, AudioIn, Bubble, Delays, LooksTable, Progresses};

pub(crate) const RATE_PER_SEC: f64 = 100.0;
pub(crate) const BURST: f64 = 20.0;

/// Token bucket for one sender: `per_sec` tokens a second, banked up to `burst`.
pub(crate) struct Bucket {
    per_sec: f64,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub(crate) fn new(per_sec: f64, burst: f64, now: Instant) -> Self {
        Self {
            per_sec,
            burst,
            tokens: burst,
            last: now,
        }
    }

    pub(crate) fn take(&mut self, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.per_sec).min(self.burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

pub(crate) enum Out {
    Conn(Connection),
    Local(mpsc::Sender<AudioIn>),
}

pub(crate) struct Sink {
    pub out: Out,
    /// Control-stream side channel (rejections, kick). `None` for the host's own member.
    pub ctrl: Option<mpsc::Sender<HostMsg>>,
    pub subs: HashSet<StreamKey>,
    /// Distinguishes a reconnect of the same peer from its stale connection. Host-local is 0.
    pub session: u64,
}

/// Packets the router refused to forward, by reason, and guest intents the host dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DropStats {
    pub malformed: u64,
    pub unpublished: u64,
    pub rate_limited: u64,
    pub send_failed: u64,
    pub local_full: u64,
    /// Guest intents over the host's per-member intent limit.
    pub intents_rate_limited: u64,
    /// Bubbles the host's floor kept from the room (see `mosh_core::chatter::Floor`).
    pub bubbles_hushed: u64,
}

#[derive(Default)]
struct Counters {
    malformed: AtomicU64,
    unpublished: AtomicU64,
    rate_limited: AtomicU64,
    send_failed: AtomicU64,
    local_full: AtomicU64,
    intents_rate_limited: AtomicU64,
    bubbles_hushed: AtomicU64,
}

pub(crate) struct Router {
    pub state: watch::Sender<RoomState>,
    /// What each share plays, as the host's board shows it.
    pub playing: watch::Sender<Shown>,
    /// How far each share has played, as the host's progress board shows it.
    pub progress: watch::Sender<Progresses>,
    /// The bubbles the room shows. Each guest's writer sends them on.
    pub bubbles: broadcast::Sender<Bubble>,
    /// The members' looks, as the host's table holds them. Each guest's writer sends them on.
    pub looks: watch::Sender<LooksTable>,
    /// The room's lasers, as the host's volley releases them. Each guest's writer sends them on.
    pub shots: broadcast::Sender<Shot>,
    /// Who works in which menu, as the host's board shows it.
    pub at_work: watch::Sender<AtWork>,
    pub delays: watch::Sender<Delays>,
    /// The join code this host shares with its members. This host's own channel: the room handle
    /// shows a guest the code another host sent, never its own.
    pub profile_join: watch::Sender<Option<ProfileJoinCode>>,
    /// The join code this host shares for its members' friends to knock with.
    pub member_invite: watch::Sender<Option<ProfileJoinCode>>,
    pub sinks: RwLock<HashMap<MemberIdx, Sink>>,
    buckets: Mutex<HashMap<StreamKey, Bucket>>,
    drops: Counters,
}

impl Router {
    /// Every channel passed in is the room handle's own, so every host the handle runs publishes
    /// to the same receivers.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        state: watch::Sender<RoomState>,
        playing: watch::Sender<Shown>,
        progress: watch::Sender<Progresses>,
        bubbles: broadcast::Sender<Bubble>,
        looks: watch::Sender<LooksTable>,
        shots: broadcast::Sender<Shot>,
        at_work: watch::Sender<AtWork>,
        delays: watch::Sender<Delays>,
    ) -> Self {
        Self {
            state,
            playing,
            progress,
            bubbles,
            looks,
            shots,
            at_work,
            delays,
            profile_join: watch::channel(None).0,
            member_invite: watch::channel(None).0,
            sinks: RwLock::default(),
            buckets: Mutex::default(),
            drops: Counters::default(),
        }
    }

    pub fn drops(&self) -> DropStats {
        let c = &self.drops;
        DropStats {
            malformed: c.malformed.load(Relaxed),
            unpublished: c.unpublished.load(Relaxed),
            rate_limited: c.rate_limited.load(Relaxed),
            send_failed: c.send_failed.load(Relaxed),
            local_full: c.local_full.load(Relaxed),
            intents_rate_limited: c.intents_rate_limited.load(Relaxed),
            bubbles_hushed: c.bubbles_hushed.load(Relaxed),
        }
    }

    pub fn count_malformed(&self) {
        self.drops.malformed.fetch_add(1, Relaxed);
    }

    pub fn count_intent_limited(&self) {
        self.drops.intents_rate_limited.fetch_add(1, Relaxed);
    }

    pub fn count_hushed(&self) {
        self.drops.bubbles_hushed.fetch_add(1, Relaxed);
    }

    /// Whether `who` is a member now through `session`, and not one removed or replaced whose
    /// connection lingers.
    pub fn holds(&self, who: MemberIdx, session: u64) -> bool {
        let sinks = self.sinks.read().unwrap();
        sinks.get(&who).is_some_and(|s| s.session == session)
    }

    pub fn forget_member(&self, who: MemberIdx) {
        self.buckets.lock().unwrap().retain(|k, _| k.member != who);
    }

    /// Validates and forwards one packet from `from`. `from` is the sender's real index, taken from
    /// its connection and never from the datagram. Never blocks: every failure is a counted drop.
    pub fn forward(
        &self,
        from: MemberIdx,
        session: u64,
        source: SourceId,
        seq: u32,
        payload: &[u8],
    ) {
        let sinks = self.sinks.read().unwrap();
        if sinks.get(&from).is_none_or(|s| s.session != session) {
            return;
        }
        let key = StreamKey {
            member: from,
            source,
        };
        if !self.state.borrow().is_published(key) {
            self.drops.unpublished.fetch_add(1, Relaxed);
            return;
        }
        let allowed = self
            .buckets
            .lock()
            .unwrap()
            .entry(key)
            .or_insert_with(|| Bucket::new(RATE_PER_SEC, BURST, Instant::now()))
            .take(Instant::now());
        if !allowed {
            self.drops.rate_limited.fetch_add(1, Relaxed);
            return;
        }
        let header = AudioHeader {
            member: from,
            source,
            seq,
        };
        let mut buf = Vec::with_capacity(DATAGRAM_HEADER_LEN + payload.len());
        if encode_datagram(&header, payload, &mut buf).is_err() {
            self.drops.malformed.fetch_add(1, Relaxed);
            return;
        }
        let datagram = Bytes::from(buf);
        for (idx, sink) in sinks.iter() {
            if !key.audible_to(*idx) || !sink.subs.contains(&key) {
                continue;
            }
            match &sink.out {
                Out::Conn(conn) => {
                    if conn.send_datagram(datagram.clone()).is_err() {
                        self.drops.send_failed.fetch_add(1, Relaxed);
                    }
                }
                Out::Local(tx) => {
                    let audio = AudioIn {
                        stream: key,
                        seq,
                        payload: datagram.slice(DATAGRAM_HEADER_LEN..),
                    };
                    if tx.try_send(audio).is_err() {
                        self.drops.local_full.fetch_add(1, Relaxed);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bucket_allows_burst_then_rate() {
        let t0 = Instant::now();
        let mut b = Bucket::new(RATE_PER_SEC, BURST, t0);
        let burst = (0..500).filter(|_| b.take(t0)).count();
        assert_eq!(burst, BURST as usize);
        // 100 ms refills 10 tokens.
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!((0..50).filter(|_| b.take(t1)).count(), 10);
        // Idle time never banks more than the burst.
        let t2 = t1 + Duration::from_secs(60);
        assert_eq!((0..500).filter(|_| b.take(t2)).count(), BURST as usize);
    }
}
