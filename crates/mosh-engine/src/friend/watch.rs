//! The watch: a friend who asks stays connected, and this app tells it each change. It is a
//! protocol of its own beside the ask, on `mosh_core::friend::WATCH_ALPN` or, between two apps
//! that read a member's invite, `WATCH2_ALPN`, or `WATCH3_ALPN` between two that also read a
//! guest's word that it holds its host's code.
//!
//! The answering side is [`Watched`] and [`push`]. The watching side is [`Watches`], which the
//! lobby's round keeps, and which outlives each round.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use iroh::Endpoint;
use iroh::endpoint::{Connection, ReadExactError, RecvStream, SendStream};
use mosh_core::friend::{
    AskLimiter, Heard, Msg, RoomNow, WATCH2_ALPN, WATCH3_ALPN, WatchMsg, hear_answer, hear_now,
    hear_watch,
};
use mosh_core::ids::PeerId;
use mosh_core::pass::{DiscordId, VerifiedPass};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::{
    ASK_DEADLINE, CLOSE_WAIT, FriendLink, Inner, is_watch, mono_ms, read_frame, unix_ms, unrevoked,
    write_frame, write_open,
};
use crate::net;

/// How often the answerer looks for a change, and checks that the watcher may still hear one.
const TICK: Duration = Duration::from_secs(1);
/// Ticks without a change after which the answerer repeats what it last said.
const HEARTBEAT_TICKS: u32 = 3;
/// One frame's write. A watcher that stops reading loses its watch.
const WRITE_DEADLINE: Duration = Duration::from_secs(2);
/// The longest one watch lives before the watcher proves its pass again.
const MAX_WATCH: Duration = Duration::from_secs(600);
/// The longest the watcher reads one watch. The friend's app ends it first, unless it lies.
const MAX_READ: Duration = MAX_WATCH.saturating_add(Duration::from_secs(30));
/// Watches this app answers at once, and how many of them one account may hold.
const MAX_WATCHERS: usize = 64;
const MAX_WATCHERS_PER_FRIEND: usize = 4;

/// Watches this app holds at once. A device past that is asked each round.
const MAX_WATCHES: usize = 64;
/// A watch that says nothing for this long is lost: two heartbeats and a margin. QUIC's own idle
/// timeout can stretch far past its 8 s.
const SILENCE: Duration = Duration::from_secs(8);
/// How long a friend whose watch was lost still shows.
const GRACE: Duration = Duration::from_secs(5);
/// When the watcher dials again after a loss. A friend's app that moves between its lobby and a
/// room refuses dials for a moment.
const REDIAL_AT: [Duration; 4] = [
    Duration::from_millis(300),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// The least time between two frames the watcher reads, so a peer cannot make it work faster.
const READ_PACE: Duration = Duration::from_millis(250);

/// Who watches this device. The limiters count watches apart from asks, so a watcher that dials
/// again spends none of the tokens its asks and invites need.
#[derive(Default)]
pub(super) struct Watched {
    limiter: Mutex<AskLimiter>,
    stranger_limiter: Mutex<AskLimiter>,
    watchers: Mutex<HashMap<PeerId, Watcher>>,
}

struct Watcher {
    discord: DiscordId,
    /// Dropping it ends the watch. It is closed once the watch has ended.
    end: oneshot::Sender<()>,
}

impl Watched {
    pub(super) fn limiter(&self, in_book: bool) -> &Mutex<AskLimiter> {
        match in_book {
            true => &self.limiter,
            false => &self.stranger_limiter,
        }
    }

    /// A place for a watch from `who`, which ends the one its device had. `None` past a cap.
    fn admit(&self, who: &VerifiedPass) -> Option<oneshot::Receiver<()>> {
        let mut watchers = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        watchers.retain(|device, w| *device != who.device() && !w.end.is_closed());
        let discord = who.discord();
        let same = watchers.values().filter(|w| w.discord == discord).count();
        if watchers.len() >= MAX_WATCHERS || same >= MAX_WATCHERS_PER_FRIEND {
            return None;
        }
        let (end, ended) = oneshot::channel();
        watchers.insert(who.device(), Watcher { discord, end });
        Some(ended)
    }
}

impl FriendLink {
    /// Answers one watch as an ask is answered, then keeps telling the watcher in a task of its
    /// own, which holds this link only weakly.
    pub(super) async fn answer_watch(
        &self,
        conn: &Connection,
        mut send: SendStream,
        recv: RecvStream,
        frame: &[u8],
    ) -> Option<()> {
        let peer = PeerId(*conn.remote_id().as_bytes());
        if self.revoked() {
            return None;
        }
        let _slot = self.answer_slot(peer)?;
        let is_friend = |id| self.0.book.borrow().knows(id);
        let who = hear_watch(frame, &peer, &self.0.keys, is_friend, unix_ms()).ok()?;
        if self.revoked() {
            return None;
        }
        self.learn(who.discord(), peer);
        let reads_code = conn.alpn() == WATCH3_ALPN;
        let room = self.room(peer, reads_code);
        let answer = Msg::Answer {
            pass: self.0.pass,
            room,
        }
        .to_bytes();
        let Some(ended) = self.0.watched.admit(&who) else {
            // The end of the stream right after the Answer tells the watcher it was only asked.
            write_frame(&mut send, &answer).await?;
            let _ = timeout(CLOSE_WAIT, conn.closed()).await;
            return Some(());
        };
        write_open(&mut send, &answer).await?;
        let link = Arc::downgrade(&self.0);
        let told = Told { room, reads_code };
        tokio::spawn(push(link, conn.clone(), send, recv, who, told, ended));
        Some(())
    }

    /// What this app would answer `who` now. `None` once it would not answer at all.
    fn would_tell(&self, who: &VerifiedPass, reads_code: bool) -> Option<Option<RoomNow>> {
        let entitled =
            !self.revoked() && self.0.book.borrow().knows(who.discord()) && who.in_date(unix_ms());
        entitled.then(|| self.room(who.device(), reads_code))
    }
}

/// What one watcher was told last, and whether its connection reads a guest's word on the code.
struct Told {
    room: Option<RoomNow>,
    reads_code: bool,
}

/// Runs one watch to its end, then closes its connection.
async fn push(
    link: Weak<Inner>,
    conn: Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    who: VerifiedPass,
    told: Told,
    ended: oneshot::Receiver<()>,
) {
    tokio::select! {
        _ = tell(&link, &mut send, &who, told) => {}
        _ = ended => {}
        () = sleep(MAX_WATCH) => {}
        () = said_more(&mut recv) => {}
        _ = conn.closed() => {}
    }
    // Before the stream drops, which would end it as an answered ask's ends.
    conn.close(0u32.into(), b"");
}

/// Tells one watcher each change after `told`, and the same again as a heartbeat. Returns when it
/// may hear no more, or stopped reading.
async fn tell(
    link: &Weak<Inner>,
    send: &mut SendStream,
    who: &VerifiedPass,
    Told {
        room: mut told,
        reads_code,
    }: Told,
) -> Option<Infallible> {
    let mut quiet = 0;
    loop {
        sleep(TICK).await;
        let now = FriendLink(link.upgrade()?).would_tell(who, reads_code)?;
        quiet += 1;
        if now == told && quiet < HEARTBEAT_TICKS {
            continue;
        }
        let frame = WatchMsg::Now { room: now }.to_bytes();
        let written = timeout(WRITE_DEADLINE, write_open(send, &frame)).await;
        written.ok()??;
        (told, quiet) = (now, 0);
    }
}

/// Returns once the watcher sends anything after its Watch. Ending its stream there is fine.
async fn said_more(recv: &mut RecvStream) {
    if let Ok(None) = recv.read(&mut [0]).await {
        std::future::pending().await
    }
}

/// A friend's checked answer, with the watch when its app speaks that.
pub(super) struct Reply {
    pub(super) heard: Heard,
    watch: Option<Open>,
}

/// One live watch, as the watcher holds it.
struct Open {
    /// Dropping it closes the watch.
    _conn: Connection,
    recv: RecvStream,
    /// What the friend said last.
    heard: Heard,
    /// Whether a Now has come.
    told: bool,
    /// When it is lost, whatever the friend still says.
    until: Instant,
    place: OwnedSemaphorePermit,
}

/// How reading a watch came to a stop.
enum Read {
    Changed,
    /// The friend's app answered and holds no watch for this one, as when it holds too many.
    OnlyAsked,
    Lost,
}

enum Done {
    Read(Open, Read),
    Redialed(Option<Reply>),
}

/// What [`Watches::next`] found out about one device.
pub(super) enum Event {
    Heard(Heard),
    /// Its watch is gone, and the round may dial it if it has not yet.
    Due,
    /// Its grace ran out.
    Gone,
}

/// The watches this app holds on its friends' devices.
pub(super) struct Watches {
    link: Weak<Inner>,
    endpoint: Endpoint,
    places: Arc<Semaphore>,
    /// The one task of each device here: it reads the device's watch, or dials again after a
    /// loss.
    tasks: HashMap<PeerId, AbortHandle>,
    running: JoinSet<(PeerId, Done)>,
    /// When each friend whose watch was lost stops showing.
    fading: HashMap<PeerId, Instant>,
    /// Counts each device's watches with the numbers the friend's app counts them by: one for a
    /// watch the round began, and one for each loss that dials again at once. Past them the
    /// friend's app would likely answer with silence, so the device is left to the round. The
    /// friend's app counts each connection, and one loss can open more than one.
    quick: AskLimiter,
}

impl Watches {
    pub(super) fn new(link: Weak<Inner>, endpoint: Endpoint) -> Self {
        Self {
            link,
            endpoint,
            places: Arc::new(Semaphore::new(MAX_WATCHES)),
            tasks: HashMap::new(),
            running: JoinSet::new(),
            fading: HashMap::new(),
            quick: AskLimiter::default(),
        }
    }

    /// Whether `device` is watched or being dialed again, so a round leaves it alone.
    pub(super) fn holds(&self, device: PeerId) -> bool {
        self.tasks.contains_key(&device)
    }

    /// Ends the watches of every device `keep` refuses.
    pub(super) fn retain(&mut self, keep: impl Fn(PeerId) -> bool) {
        self.tasks.retain(|device, task| {
            let kept = keep(*device);
            if !kept {
                task.abort();
            }
            kept
        });
        self.fading.retain(|device, _| keep(*device));
    }

    /// Asks `device` once, offering the watch while there is a place for one.
    pub(super) fn ask(&self, device: PeerId) -> impl Future<Output = Option<Reply>> + use<> {
        let (link, endpoint) = (self.link.clone(), self.endpoint.clone());
        let places = self.places.clone();
        async move {
            let asked = async {
                let mut place = places.try_acquire_owned().ok();
                let conn = dial(&link, &endpoint, device, place.is_some()).await?;
                talk(&link, conn, &mut place).await
            };
            timeout(ASK_DEADLINE, asked).await.ok()?
        }
    }

    /// Takes a device's answer to [`Watches::ask`], and keeps its watch.
    pub(super) fn take(&mut self, device: PeerId, reply: Reply) -> Heard {
        if reply.watch.is_some() {
            self.quick.allow(device, mono_ms());
        }
        self.keep(device, reply)
    }

    fn keep(&mut self, device: PeerId, reply: Reply) -> Heard {
        self.fading.remove(&device);
        if let Some(open) = reply.watch {
            self.read(device, open);
        }
        reply.heard
    }

    /// The next thing any watch says. Dropping the future loses nothing.
    pub(super) async fn next(&mut self) -> (PeerId, Event) {
        loop {
            let fades = self.fading.iter().min_by_key(|(_, at)| **at);
            let fades = fades.map(|(device, at)| (*device, *at));
            tokio::select! {
                Some(ran) = self.running.join_next_with_id() => {
                    let (id, (device, done)) = match ran {
                        Ok(ran) => ran,
                        Err(ended) => {
                            self.tasks.retain(|_, task| task.id() != ended.id());
                            continue;
                        }
                    };
                    // A task that finished as its device was dropped speaks for nobody.
                    if self.tasks.get(&device).is_none_or(|task| task.id() != id) {
                        continue;
                    }
                    self.tasks.remove(&device);
                    if let Some(event) = self.finished(device, done) {
                        return (device, event);
                    }
                }
                Some(device) = async {
                    let (device, at) = fades?;
                    sleep_until(at).await;
                    Some(device)
                } => {
                    self.fading.remove(&device);
                    return (device, Event::Gone);
                }
                else => std::future::pending().await,
            }
        }
    }

    fn finished(&mut self, device: PeerId, done: Done) -> Option<Event> {
        match done {
            Done::Read(open, Read::Changed) => {
                let heard = open.heard;
                self.read(device, open);
                Some(Event::Heard(heard))
            }
            Done::Read(_, Read::OnlyAsked) => None,
            Done::Read(Open { place, .. }, Read::Lost) => {
                self.fading.insert(device, Instant::now() + GRACE);
                if !self.quick.allow(device, mono_ms()) {
                    return Some(Event::Due);
                }
                let (link, endpoint) = (self.link.clone(), self.endpoint.clone());
                self.run(device, async move {
                    let dialed = timeout(GRACE, redial(link, endpoint, device, place)).await;
                    Done::Redialed(dialed.ok().flatten())
                });
                None
            }
            Done::Redialed(Some(reply)) => Some(Event::Heard(self.keep(device, reply))),
            Done::Redialed(None) => Some(Event::Due),
        }
    }

    fn read(&mut self, device: PeerId, mut open: Open) {
        let link = self.link.clone();
        self.run(device, async move {
            let read = open.read(&link).await;
            Done::Read(open, read)
        });
    }

    fn run(&mut self, device: PeerId, task: impl Future<Output = Done> + Send + 'static) {
        let task = self.running.spawn(async move { (device, task.await) });
        if let Some(old) = self.tasks.insert(device, task) {
            old.abort();
        }
    }
}

impl Open {
    /// Reads until the friend says something new or the watch ends.
    async fn read(&mut self, link: &Weak<Inner>) -> Read {
        loop {
            if self.told {
                sleep(READ_PACE).await;
            }
            let Ok(frame) = timeout(SILENCE, read_next(&mut self.recv)).await else {
                return Read::Lost;
            };
            let frame = match frame {
                Next::Frame(frame) => frame,
                Next::End if !self.told => return Read::OnlyAsked,
                Next::End | Next::Bad => return Read::Lost,
            };
            let (Ok(mut now), Some(link)) = (hear_now(&frame, self.heard.who), unrevoked(link))
            else {
                return Read::Lost;
            };
            // The connection says it, not the frame.
            now.member_invites = self.heard.member_invites;
            if Instant::now() >= self.until || !now.who.in_date(unix_ms()) {
                return Read::Lost;
            }
            self.told = true;
            link.withdraw_closed(&now);
            if now != self.heard {
                self.heard = now;
                return Read::Changed;
            }
        }
    }
}

enum Next {
    Frame(Vec<u8>),
    /// The stream ended between two frames.
    End,
    Bad,
}

async fn read_next(recv: &mut RecvStream) -> Next {
    let mut len = [0; 2];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(ReadExactError::FinishedEarly(0)) => return Next::End,
        Err(_) => return Next::Bad,
    }
    match super::read_body(recv, len).await {
        Some(frame) => Next::Frame(frame),
        None => Next::Bad,
    }
}

/// Connects to `device`, offering the watch beside the ask when `watch` is set.
async fn dial(
    link: &Weak<Inner>,
    endpoint: &Endpoint,
    device: PeerId,
    watch: bool,
) -> Option<Connection> {
    let hint = unrevoked(link)?.0.book.borrow().hint(device)?;
    let addr = crate::addr::dial_addr(endpoint, device, &hint)?;
    net::dial_friend(endpoint, addr, watch).await.ok()
}

/// Watches over `conn` when the device's app picked the watch, or asks, and checks the answer.
/// `None` for no answer, or one that does not count. Only a watch takes `place`. The link is held
/// only to read it, never across a wait.
pub(super) async fn talk(
    link: &Weak<Inner>,
    conn: Connection,
    place: &mut Option<OwnedSemaphorePermit>,
) -> Option<Reply> {
    let watched = is_watch(conn.alpn());
    let member_invites = conn.alpn() == WATCH3_ALPN || conn.alpn() == WATCH2_ALPN;
    let peer = PeerId(*conn.remote_id().as_bytes());
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    let pass = unrevoked(link)?.0.pass;
    let frame = match watched {
        true => WatchMsg::Watch { pass }.to_bytes(),
        false => Msg::Ask { pass }.to_bytes(),
    };
    write_frame(&mut send, &frame).await?;
    let frame = read_frame(&mut recv).await?;
    if !watched {
        conn.close(0u32.into(), b"");
    }
    let link = FriendLink(link.upgrade()?);
    let is_friend = |id| link.0.book.borrow().knows(id);
    let mut heard = hear_answer(&frame, &peer, &link.0.keys, is_friend, unix_ms()).ok()?;
    heard.member_invites = member_invites;
    link.withdraw_closed(&heard);
    let place = place.take_if(|_| watched);
    let watch = place.map(|place| Open {
        _conn: conn,
        recv,
        heard,
        told: false,
        until: Instant::now() + MAX_READ,
        place,
    });
    Some(Reply { heard, watch })
}

/// Dials `device` at each of [`REDIAL_AT`] and takes the first answer. The dials overlap, since
/// one to an endpoint that just went runs for seconds. Only one connection at a time sends its
/// Watch: a second one would end the first. They share `place`, the lost watch's own.
async fn redial(
    link: Weak<Inner>,
    endpoint: Endpoint,
    device: PeerId,
    place: OwnedSemaphorePermit,
) -> Option<Reply> {
    let mut place = Some(place);
    let mut dials = JoinSet::new();
    for after in REDIAL_AT {
        let (link, endpoint) = (link.clone(), endpoint.clone());
        dials.spawn(async move {
            sleep(after).await;
            dial(&link, &endpoint, device, true).await
        });
    }
    while let Some(dialed) = dials.join_next().await {
        let Ok(Some(conn)) = dialed else {
            continue;
        };
        if let Some(reply) = talk(&link, conn, &mut place).await {
            return Some(reply);
        }
    }
    None
}
