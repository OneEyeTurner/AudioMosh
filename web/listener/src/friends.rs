//! The friends list: each listed device is asked over the friend link whether its owner is in a
//! room (`docs/design/friend-directory.md`, The web page). `mosh-core` judges every answer and
//! settles the answers into rooms, as in the app.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointAddr};
use mosh_core::directory::MAX_ANSWERED;
use mosh_core::friend::{self, Heard, HostTag, MAX_FRAME, Msg, Seen, SeenRoom};
use mosh_core::ids::PeerId;
use mosh_core::pass::{Pass, ServiceKey};
use n0_future::time::timeout;
use serde_json::{Value, json};

/// How many asks are out at once.
const AT_ONCE: usize = 32;
/// A device that is not there never fails early, so the wait is what it costs.
const ASK_TIMEOUT: Duration = Duration::from_secs(4);
/// A friend's app answers one device 4 times and then once in 15 s, so a device keeps its last
/// answer through this many rounds without one.
const MISSES_KEPT: u32 = 3;

/// What a round asks with, and whose answers it believes.
pub(crate) struct Asker<'a> {
    pub(crate) pass: Pass,
    pub(crate) keys: &'a [ServiceKey],
    /// The Discord ids of the friends the directory listed.
    pub(crate) friends: BTreeSet<u64>,
    pub(crate) now_ms: u64,
}

/// Asks the first [`MAX_ANSWERED`] of `targets`, in order, [`AT_ONCE`] at a time. `done` gets each
/// device as soon as it has answered or run out of time.
pub(crate) async fn round(
    endpoint: &Endpoint,
    targets: Vec<EndpointAddr>,
    asker: &Asker<'_>,
    mut done: impl FnMut(PeerId, Option<Heard>),
) {
    let ask = |addr: EndpointAddr| async move {
        let device = PeerId(*addr.id.as_bytes());
        let heard = timeout(ASK_TIMEOUT, ask_one(endpoint, addr, asker)).await;
        (device, heard.ok().flatten())
    };
    let mut waiting = targets.into_iter().take(MAX_ANSWERED);
    let mut asking: FuturesUnordered<_> = waiting.by_ref().take(AT_ONCE).map(ask).collect();
    while let Some((device, heard)) = asking.next().await {
        asking.extend(waiting.next().map(ask));
        done(device, heard);
    }
}

/// One ask: a stream, the frame with the page's pass, one frame back.
async fn ask_one(endpoint: &Endpoint, addr: EndpointAddr, asker: &Asker<'_>) -> Option<Heard> {
    let device = PeerId(*addr.id.as_bytes());
    let conn = endpoint.connect(addr, friend::ALPN).await.ok()?;
    let frame = answer_frame(&conn, asker.pass).await;
    conn.close(0u32.into(), b"");
    let is_friend = |id: mosh_core::pass::DiscordId| asker.friends.contains(&id.get());
    friend::hear_answer(&frame?, &device, asker.keys, is_friend, asker.now_ms).ok()
}

async fn answer_frame(conn: &Connection, pass: Pass) -> Option<Vec<u8>> {
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    let ask = Msg::Ask { pass }.to_bytes();
    let len = u16::try_from(ask.len()).ok()?;
    send.write_all(&len.to_be_bytes()).await.ok()?;
    send.write_all(&ask).await.ok()?;
    send.finish().ok()?;
    let mut len = [0; 2];
    recv.read_exact(&mut len).await.ok()?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_FRAME {
        return None;
    }
    let mut frame = vec![0; len];
    recv.read_exact(&mut frame).await.ok()?;
    Some(frame)
}

/// The answers the page holds from one round to the next.
#[derive(Default)]
pub(crate) struct Roster {
    /// Each device that answered, with the rounds it has been silent since.
    answers: BTreeMap<PeerId, (Heard, u32)>,
}

impl Roster {
    /// Forgets the devices and the friends the page no longer holds.
    pub(crate) fn keep_only(&mut self, devices: &BTreeSet<PeerId>, friends: &BTreeSet<u64>) {
        self.answers.retain(|device, (heard, _)| {
            devices.contains(device) && friends.contains(&heard.who.discord().get())
        });
    }

    /// What one round heard from `device`.
    pub(crate) fn hear(&mut self, device: PeerId, heard: Option<Heard>) {
        if let Some(heard) = heard {
            self.answers.insert(device, (heard, 0));
            return;
        }
        if let Some((_, silent)) = self.answers.get_mut(&device) {
            *silent += 1;
            if *silent > MISSES_KEPT {
                self.answers.remove(&device);
            }
        }
    }

    /// What the list shows to the asker `me`: each friend once, in one room or open with none. A
    /// friend with several devices is in a room when any of them is, and then in one the page can
    /// walk into, if there is one. A Discord id is a string, as it is past JavaScript's numbers.
    pub(crate) fn view(&self, me: PeerId) -> Value {
        let heard: Vec<Heard> = self.answers.values().map(|(heard, _)| *heard).collect();
        let seen = friend::settle(&heard, me);
        let mut rooms = BTreeMap::new();
        for tag in seen.iter().filter_map(|s| s.room.map(|r| r.tag)) {
            rooms.entry(tag.0).or_insert_with(|| Room::of(tag, &seen));
        }
        let mut open = Vec::new();
        let friends: BTreeSet<u64> = seen.iter().map(|s| s.discord.get()).collect();
        for id in friends {
            let theirs = seen.iter().filter(|s| s.discord.get() == id);
            let best = theirs
                .filter_map(|s| s.room)
                .min_by_key(|r| (!rooms[&r.tag.0].walk_in, r.tag.0));
            match best.and_then(|r| rooms.get_mut(&r.tag.0)) {
                Some(room) => room.friends.push(id.to_string()),
                None => open.push(id.to_string()),
            }
        }
        let rooms: Vec<Value> = rooms
            .into_iter()
            .filter(|(_, room)| !room.friends.is_empty())
            .map(|(tag, room)| {
                json!({
                    "key": data_encoding::HEXLOWER.encode(&tag),
                    "host": room.host.map(|(id, device)| json!({
                        "friend": id.to_string(),
                        "device": data_encoding::HEXLOWER.encode(&device.0),
                    })),
                    "headcount": room.headcount,
                    "capacity": room.capacity,
                    "walkIn": room.walk_in,
                    "friends": room.friends,
                })
            })
            .collect();
        json!({ "rooms": rooms, "open": open })
    }
}

/// A room at least one friend is in.
struct Room {
    /// The host's account and device, when the host is a friend who answered.
    host: Option<(u64, PeerId)>,
    headcount: u8,
    capacity: u8,
    walk_in: bool,
    friends: Vec<String>,
}

impl Room {
    fn of(tag: HostTag, seen: &[Seen]) -> Room {
        let reports = || {
            seen.iter()
                .filter_map(move |s| s.room.filter(|r| r.tag == tag).map(|r| (s, r)))
        };
        // `settle` names the host only when a friend answered that it hosts this room.
        let device = reports().find_map(|(_, r)| r.host);
        let host = reports().find(|(s, _)| Some(s.device) == device);
        // The host's own numbers, else the most any friend counted.
        let fullest = || reports().map(|(_, r)| r).max_by_key(|r| r.headcount);
        let numbers: Option<SeenRoom> = host.map(|(_, r)| r).or_else(fullest);
        Room {
            host: host.map(|(s, _)| (s.discord.get(), s.device)),
            headcount: numbers.map_or(0, |r| r.headcount),
            capacity: numbers.map_or(0, |r| r.capacity),
            walk_in: host.is_some_and(|(_, r)| r.walk_in),
            friends: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::presets;
    use iroh::{RelayMode, SecretKey};
    use mosh_core::friend::{RoomNow, WalkIn};
    use mosh_core::pass::{KeyId, PASS_LIFETIME_MS};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NOW: u64 = 1_800_000_000_000;
    const ADA: u64 = 80_351_110_224_678_912;
    const BIX: u64 = 80_351_110_224_678_913;
    const CY: u64 = 80_351_110_224_678_914;

    fn service() -> SecretKey {
        SecretKey::from_bytes(&[7; 32])
    }

    fn pinned() -> [ServiceKey; 1] {
        [ServiceKey {
            id: KeyId(1),
            public: *service().public().as_bytes(),
        }]
    }

    fn pass(discord: u64, device: PeerId) -> Pass {
        let until = NOW + PASS_LIFETIME_MS;
        Pass::sign_with(KeyId(1), discord, device, NOW, until, |m| {
            service().sign(m).to_bytes()
        })
        .unwrap()
    }

    fn device(n: u8) -> PeerId {
        PeerId(*SecretKey::from_bytes(&[n; 32]).public().as_bytes())
    }

    /// The asker in every test.
    fn me() -> PeerId {
        device(9)
    }

    async fn endpoint(alpns: &[&[u8]]) -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(alpns.iter().map(|a| a.to_vec()).collect())
            .bind()
            .await
            .unwrap()
    }

    fn local_addr(endpoint: &Endpoint) -> EndpointAddr {
        let port = endpoint.bound_sockets()[0].port();
        EndpointAddr::new(endpoint.id()).with_ip_addr(([127, 0, 0, 1], port).into())
    }

    fn id_of(endpoint: &Endpoint) -> PeerId {
        PeerId(*endpoint.id().as_bytes())
    }

    /// Answers every ask on `endpoint` with `frame`, or with nothing at all.
    fn answering(endpoint: Endpoint, frame: Option<Vec<u8>>) -> Arc<AtomicUsize> {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let (frame, count) = (frame.clone(), count.clone());
                tokio::spawn(async move {
                    let conn = incoming.await.unwrap();
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let ask = recv.read_to_end(512).await.unwrap();
                    assert!(matches!(Msg::parse(&ask[2..]), Ok(Msg::Ask { .. })));
                    count.fetch_add(1, Ordering::SeqCst);
                    if let Some(frame) = frame {
                        let len = (frame.len() as u16).to_be_bytes();
                        send.write_all(&len).await.unwrap();
                        send.write_all(&frame).await.unwrap();
                        send.finish().unwrap();
                    }
                    conn.closed().await;
                });
            }
        });
        asked
    }

    fn answer(discord: u64, device: PeerId, room: Option<RoomNow>) -> Vec<u8> {
        let pass = pass(discord, device);
        Msg::Answer { pass, room }.to_bytes()
    }

    async fn run(page: &Endpoint, targets: Vec<EndpointAddr>) -> Vec<(PeerId, Option<u64>)> {
        let keys = pinned();
        let asker = Asker {
            pass: pass(BIX, id_of(page)),
            keys: &keys,
            friends: [ADA].into(),
            now_ms: NOW,
        };
        let mut heard = Vec::new();
        round(page, targets, &asker, |device, answer| {
            heard.push((device, answer.map(|h| h.who.discord().get())));
        })
        .await;
        heard
    }

    #[tokio::test]
    async fn only_a_friends_answer_for_the_dialed_device_is_heard() {
        let page = endpoint(&[]).await;
        let mut targets = Vec::new();
        let mut expected = BTreeMap::new();
        for (said_by, for_itself, believed) in [
            (ADA, true, Some(ADA)),
            // A stranger to the page, and a friend's pass for another device.
            (CY, true, None),
            (ADA, false, None),
        ] {
            let friend = endpoint(&[friend::ALPN]).await;
            let named = if for_itself {
                id_of(&friend)
            } else {
                device(3)
            };
            targets.push(local_addr(&friend));
            expected.insert(id_of(&friend), believed);
            answering(friend, Some(answer(said_by, named, None)));
        }
        let junk = endpoint(&[friend::ALPN]).await;
        targets.push(local_addr(&junk));
        expected.insert(id_of(&junk), None);
        answering(junk, Some(vec![2; 40]));
        let heard: BTreeMap<_, _> = run(&page, targets).await.into_iter().collect();
        assert_eq!(heard, expected);
    }

    /// The silent ones must not be waited on one batch after another, and a quick answer must not
    /// wait on them at all.
    #[tokio::test]
    async fn a_round_asks_32_at_once_and_reports_each_answer_as_it_comes() {
        let page = endpoint(&[]).await;
        let mut targets = Vec::new();
        let mut counts = Vec::new();
        for _ in 0..AT_ONCE {
            let silent = endpoint(&[friend::ALPN]).await;
            targets.push(local_addr(&silent));
            counts.push(answering(silent, None));
        }
        let live = endpoint(&[friend::ALPN]).await;
        let quick = endpoint(&[friend::ALPN]).await;
        let quick_id = id_of(&quick);
        // The first of the 32 places goes to a friend who answers, and hands it on.
        targets.insert(0, local_addr(&quick));
        answering(quick, Some(answer(ADA, quick_id, None)));
        let last = id_of(&live);
        targets.push(local_addr(&live));
        answering(live, Some(answer(ADA, last, None)));
        let started = std::time::Instant::now();
        let heard = run(&page, targets).await;
        assert_eq!(heard[0], (quick_id, Some(ADA)), "before any silent one");
        assert!(counts.iter().all(|c| c.load(Ordering::SeqCst) == 1));
        // The 34th waited for the place the first 32 had freed, and no longer.
        assert_eq!(heard.iter().filter(|h| h.1.is_some()).count(), 2);
        assert!(
            started.elapsed() < ASK_TIMEOUT * 2,
            "{:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_round_asks_no_more_devices_than_the_directory_answers() {
        let page = endpoint(&[]).await;
        let friend = endpoint(&[friend::ALPN]).await;
        let addr = local_addr(&friend);
        let asked = answering(friend, Some(vec![0; 3]));
        run(&page, vec![addr; MAX_ANSWERED + 5]).await;
        assert_eq!(asked.load(Ordering::SeqCst), MAX_ANSWERED);
    }

    fn heard(discord: u64, n: u8, room: Option<RoomNow>) -> Heard {
        let frame = answer(discord, device(n), room);
        friend::hear_answer(&frame, &device(n), &pinned(), |_| true, NOW).unwrap()
    }

    fn in_room(host: u8, walk_in: WalkIn, headcount: u8) -> Option<RoomNow> {
        Some(RoomNow {
            host: HostTag::of(device(host), me()),
            headcount,
            capacity: 16,
            walk_in,
        })
    }

    #[test]
    fn a_silent_device_keeps_its_answer_for_three_rounds() {
        let mut roster = Roster::default();
        roster.hear(device(1), Some(heard(ADA, 1, None)));
        roster.hear(device(2), None);
        for _ in 0..MISSES_KEPT {
            roster.hear(device(1), None);
            assert_eq!(roster.view(me())["open"], json!([ADA.to_string()]));
        }
        roster.hear(device(1), Some(heard(ADA, 1, None)));
        for _ in 0..=MISSES_KEPT {
            roster.hear(device(1), None);
        }
        assert_eq!(roster.view(me()), json!({ "rooms": [], "open": [] }));
    }

    #[test]
    fn a_room_is_walked_into_only_on_its_hosts_own_yes() {
        let mut roster = Roster::default();
        roster.hear(
            device(2),
            Some(heard(BIX, 2, in_room(1, WalkIn::AskHost, 2))),
        );
        let room = &roster.view(me())["rooms"][0];
        assert_eq!(room["host"], Value::Null, "the host has not answered");
        assert_eq!(room["walkIn"], false);
        roster.hear(device(1), Some(heard(ADA, 1, in_room(1, WalkIn::Yes, 3))));
        let tag = HostTag::of(device(1), me());
        assert_eq!(
            roster.view(me()),
            json!({ "open": [], "rooms": [{
                "key": data_encoding::HEXLOWER.encode(&tag.0),
                "host": {
                    "friend": ADA.to_string(),
                    "device": data_encoding::HEXLOWER.encode(&device(1).0),
                },
                "headcount": 3,
                "capacity": 16,
                "walkIn": true,
                "friends": [ADA.to_string(), BIX.to_string()],
            }] })
        );
        roster.hear(device(1), Some(heard(ADA, 1, in_room(1, WalkIn::No, 3))));
        assert_eq!(roster.view(me())["rooms"][0]["walkIn"], false);
    }

    #[test]
    fn a_friend_with_two_devices_is_listed_once_in_the_room_it_can_join() {
        let mut roster = Roster::default();
        roster.hear(device(1), Some(heard(ADA, 1, None)));
        roster.hear(device(2), Some(heard(ADA, 2, in_room(2, WalkIn::No, 1))));
        roster.hear(device(3), Some(heard(ADA, 3, in_room(3, WalkIn::Yes, 1))));
        let view = roster.view(me());
        assert_eq!(view["open"], json!([]));
        let rooms = view["rooms"].as_array().unwrap();
        assert_eq!(rooms.len(), 1, "{view}");
        assert_eq!(rooms[0]["walkIn"], true);
    }

    #[test]
    fn a_device_or_a_friend_the_page_dropped_leaves_at_once() {
        let mut roster = Roster::default();
        roster.hear(device(1), Some(heard(ADA, 1, None)));
        roster.hear(device(2), Some(heard(BIX, 2, None)));
        roster.hear(device(3), Some(heard(CY, 3, None)));
        roster.keep_only(&[device(1), device(2)].into(), &[ADA, CY].into());
        assert_eq!(roster.view(me())["open"], json!([ADA.to_string()]));
    }
}
