//! Looking for the room after the host was lost or handed it on. `mosh_core::migrate::Search`
//! decides whom to dial and when this member may host; this module dials and accepts. See
//! "Fail-over" in `docs/design/host-migration.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use iroh::Endpoint;
use iroh::endpoint::Accepting;
use mosh_core::ids::{MemberIdx, PeerId};
use mosh_core::migrate::{Answer, DIAL_MS, Search, accepts};
use mosh_core::room::{Profile, Reject, RoomState};
use mosh_core::wire::HostMsg;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::guest::{self, Connected};
use crate::host::{
    CLOSE_LEFT, CLOSE_PROTOCOL, First, Greeted, HELLO_DEADLINE, Slots, answer_once, first,
};
use crate::room::ON_KEY;
use crate::{RoomEvent, addr};

/// How soon a member that did not answer, or answered `NotHosting`, is dialed again within its
/// turn.
const RETRY: Duration = Duration::from_millis(250);
const DIAL: Duration = Duration::from_millis(DIAL_MS);

/// How a search ended.
pub(crate) enum Found {
    /// A Welcome that passed `accepts`.
    Joined(Box<Connected>),
    /// A member behind this one dialed, and this one may host: promote, and admit it first.
    Host(Box<Greeted>),
    /// The search ran out of time.
    Lost,
    /// The room handle left.
    Stopped,
}

pub(crate) struct Searcher<'a> {
    pub endpoint: &'a Endpoint,
    /// What this member says about itself in each `Hello`.
    pub me_as: &'a Profile,
    pub me: MemberIdx,
    pub trusted: &'a RoomState,
    /// The host handed the room on: the search starts with the new host, and only says it is
    /// reconnecting once that host's turn is up.
    pub handed_off: bool,
    pub events: &'a mpsc::Sender<RoomEvent>,
}

impl Searcher<'_> {
    pub(crate) async fn run(self, stop: &mut oneshot::Receiver<()>) -> Found {
        let started = Instant::now();
        let now = || started.elapsed().as_millis() as u64;
        let mut search = match self.handed_off {
            true => Search::handed_off(self.trusted, self.me, 0),
            false => Search::new(self.trusted, self.me, 0),
        };
        let my_key = PeerId(*self.endpoint.id().as_bytes());
        // Only these keys may reach a searcher: every member it knows, but itself.
        let members: Arc<HashMap<PeerId, MemberIdx>> = Arc::new(
            self.trusted
                .members
                .iter()
                .filter(|(i, _)| **i != self.me)
                .map(|(i, m)| (m.peer, *i))
                .collect(),
        );
        let mut dials = Dials(JoinSet::new());
        let mut dialing: BTreeSet<MemberIdx> = BTreeSet::new();
        let mut retry_at: BTreeMap<MemberIdx, Instant> = BTreeMap::new();
        let (hello_tx, mut hello_rx) = mpsc::channel::<(MemberIdx, Box<Greeted>)>(16);
        let mut slots = Slots::default();
        let mut announced = false;
        loop {
            let t = now();
            search.tick(t);
            if search.expired(t) {
                return Found::Lost;
            }
            if !announced && (!self.handed_off || t >= DIAL_MS) {
                let _ = self.events.try_send(RoomEvent::Reconnecting);
                announced = true;
            }
            let wall = Instant::now();
            for who in search.targets() {
                if dialing.contains(&who) || retry_at.get(&who).is_some_and(|&at| at > wall) {
                    continue;
                }
                let Some(at) = self
                    .trusted
                    .members
                    .get(&who)
                    .and_then(|m| addr::dial_addr(self.endpoint, m.peer, &m.addr))
                else {
                    continue;
                };
                dialing.insert(who);
                let (endpoint, me) = (self.endpoint.clone(), self.me_as.clone());
                dials.0.spawn(async move {
                    // Members come back on their keys: no invite.
                    let dialed = guest::dial(&endpoint, at, ON_KEY, me, DIAL, None);
                    let r = tokio::time::timeout(DIAL, dialed).await;
                    (who, r.unwrap_or_else(|_| Err(anyhow!("timed out"))))
                });
            }
            let turn_end = started + Duration::from_millis(search.turn_end());
            let wake = retry_at
                .values()
                .copied()
                .filter(|&at| at > wall)
                .fold(turn_end, Instant::min);
            tokio::select! {
                _ = &mut *stop => return Found::Stopped,
                Some(done) = dials.0.join_next() => {
                    let Ok((who, dialed)) = done else { continue };
                    dialing.remove(&who);
                    retry_at.insert(who, Instant::now() + RETRY);
                    let key = self.trusted.members.get(&who).map(|m| m.peer);
                    match dialed {
                        Ok(c) if key.is_some_and(|k| accepts(self.trusted, k, my_key, c.me, &c.state)) => {
                            return Found::Joined(Box::new(c));
                        }
                        Ok(c) => {
                            // That member let us in already: leave, so it keeps no ghost.
                            c.conn.close(CLOSE_LEFT.into(), b"not the room");
                            search.answer(who, Answer::Failed, now());
                        }
                        Err(e) => search.answer(who, guest::answer_of(&e), now()),
                    }
                }
                incoming = self.endpoint.accept() => {
                    let Some(incoming) = incoming else { return Found::Lost };
                    let Ok(accepting) = incoming.accept() else { continue };
                    tokio::spawn(greet(
                        my_key,
                        accepting,
                        members.clone(),
                        hello_tx.clone(),
                        slots.take(),
                    ));
                }
                Some((who, greeted)) = hello_rx.recv() => {
                    if search.may_promote(who, now()) {
                        return Found::Host(greeted);
                    }
                    let Greeted { conn, send, .. } = *greeted;
                    let not_hosting = HostMsg::Rejected(Reject::NotHosting);
                    tokio::spawn(answer_once(conn, send, not_hosting, CLOSE_PROTOCOL));
                }
                _ = tokio::time::sleep_until(wake) => {}
            }
        }
    }
}

/// The search's dials. Dropping it closes, as a leave, each dial that got a Welcome the search
/// did not take. A dial still running closes the same way when it is dropped (`guest::dial`).
struct Dials(JoinSet<(MemberIdx, Result<Connected>)>);

impl Drop for Dials {
    fn drop(&mut self) {
        self.0.abort_all();
        while let Some(done) = self.0.try_join_next() {
            if let Ok((_, Ok(c))) = done {
                c.conn.close(CLOSE_LEFT.into(), b"left");
            }
        }
    }
}

/// Greets a connection to a searcher. A key that is not a member of its trusted state is closed
/// before anything is read, so membership by key is the only gate: the TLS handshake proved it.
/// A probe hears `NotHosting`. A `Hello`, whatever token it brings, goes to the search, which
/// hosts for it or answers `NotHosting`.
async fn greet(
    me: PeerId,
    accepting: Accepting,
    members: Arc<HashMap<PeerId, MemberIdx>>,
    hellos: mpsc::Sender<(MemberIdx, Box<Greeted>)>,
    evicted: oneshot::Receiver<()>,
) {
    let allowed = |peer| members.contains_key(&peer);
    // As in the host's handshake: a friend-link connection leaves for its own answerer.
    let sorted = async {
        let accepting = crate::friend::sort(me, accepting).await?;
        Some(first(accepting, allowed).await)
    };
    let greeted = tokio::select! {
        _ = evicted => return,
        first = tokio::time::timeout(HELLO_DEADLINE, sorted) => first,
    };
    match greeted {
        Ok(Some(Ok(First::Hello(g)))) => {
            let Some(&who) = members.get(&g.peer) else {
                return;
            };
            // A search that ended drops the receiver, and with it the connection.
            let _ = hellos.send((who, g)).await;
        }
        Ok(Some(Ok(First::Probe { conn, send }))) => {
            let not_hosting = HostMsg::Rejected(Reject::NotHosting);
            answer_once(conn, send, not_hosting, CLOSE_PROTOCOL).await;
        }
        _ => {}
    }
}
