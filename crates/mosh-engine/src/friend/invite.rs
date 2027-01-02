//! Friend invites over the friend link: a host or a member of its room sends one, a friend's app
//! keeps the ones it believes, and joining on a member's fetches the host's code from that member.
//! The rules are `mosh_core::friend_invite`.

use std::sync::{Arc, Mutex, Once, Weak};
use std::time::Duration;

use iroh::{Endpoint, EndpointAddr};
use mosh_core::friend::{
    ALPN, Heard, HostTag, Invite, MemberCode, MemberInvite, Msg, Seen, hear_code, hear_invite,
    hear_member_invite,
};
use mosh_core::friend_invite::{Inbox, Pending, Via};
use mosh_core::ids::{PeerAddr, PeerId};
use mosh_core::pass::DiscordId;
use tokio::sync::watch;
use tokio::task::JoinSet;

use super::{
    ASK_DEADLINE, CLOSE_WAIT, Device, FriendLink, Inner, local, mono_ms, poll, read_frame, unix_ms,
    watching, write_frame,
};
use crate::ticket::RoomTicket;

/// The lobby's asking, run on a room's endpoint. Dropping it stops it. It does not keep its link
/// alive: it ends when the link does.
pub(crate) struct Asking {
    link: Weak<Inner>,
    pub(crate) seen: watch::Receiver<Vec<Seen>>,
    _task: JoinSet<()>,
}

impl Asking {
    /// Whether this asks from `link`, and not from one that came before it.
    pub(crate) fn asks_for(&self, link: &FriendLink) -> bool {
        std::ptr::eq(self.link.as_ptr(), Arc::as_ptr(&link.0))
    }
}

/// The invites a link holds. Their times are on [`mono_ms`], so a change to the system clock
/// moves no invite's end.
#[derive(Default)]
pub(super) struct Invites {
    inbox: Mutex<Inbox>,
    /// The invites that stand, changed only under `inbox`'s lock.
    shown: watch::Sender<Vec<Pending>>,
    expiring: Once,
}

impl FriendLink {
    /// The link that answers for `device`, while one is alive.
    pub(crate) fn of(device: PeerId) -> Option<Self> {
        local(device, |l| l.link.upgrade()).map(Self)
    }

    /// The invites friends sent this app that still stand, the one received longest ago first.
    pub fn invites(&self) -> watch::Receiver<Vec<Pending>> {
        self.0.invites.shown.subscribe()
    }

    /// Removes and returns `from`'s invite, to join its room.
    pub fn take_invite(&self, from: DiscordId) -> Option<Pending> {
        self.with_inbox(|inbox, now| inbox.take(from, now))
    }

    /// Removes `from`'s invite, unanswered. The sender is not told.
    pub fn dismiss_invite(&self, from: DiscordId) {
        self.with_inbox(|inbox, _| inbox.dismiss(from));
    }

    /// How long `invite` still stands. Its `expires_at_ms` is on this process's own monotonic
    /// clock, which means nothing outside the engine.
    pub fn invite_time_left(&self, invite: &Pending) -> Duration {
        left(invite.expires_at_ms)
    }

    /// Sends `invite` to the device at `addr`. `true` once the frame is written: the link has no
    /// reply, so this does not say that the device shows it.
    pub async fn send_invite(
        &self,
        endpoint: &Endpoint,
        addr: EndpointAddr,
        invite: Invite,
    ) -> bool {
        let pass = self.0.pass;
        self.send(endpoint, addr, Msg::Invite { pass, invite })
            .await
    }

    /// Sends `msg`, a frame with no reply, to the device at `addr`.
    async fn send(&self, endpoint: &Endpoint, addr: EndpointAddr, msg: Msg) -> bool {
        let sent = async {
            let conn = endpoint.connect(addr, ALPN).await.ok()?;
            let (mut send, _recv) = conn.open_bi().await.ok()?;
            // Signed out while this dialed: the pass stays here.
            if self.revoked() {
                return None;
            }
            write_frame(&mut send, &msg.to_bytes()).await?;
            Some(conn)
        };
        let Ok(Some(conn)) = tokio::time::timeout(ASK_DEADLINE, sent).await else {
            return false;
        };
        // The device closes once it has read the frame. Closing first could lose it.
        let _ = tokio::time::timeout(CLOSE_WAIT, conn.closed()).await;
        conn.close(0u32.into(), b"");
        true
    }

    /// Sends a host's `invite` to each of `friend`'s devices at once. `true` as soon as one
    /// send wrote its frame; the others finish on their own.
    pub(crate) async fn send_invite_to_friend(
        &self,
        endpoint: &Endpoint,
        devices: &[(PeerId, PeerAddr)],
        invite: Invite,
    ) -> bool {
        let pass = self.0.pass;
        let msg = |_| Msg::Invite { pass, invite };
        self.send_to_friend(endpoint, devices, msg).await
    }

    /// [`FriendLink::send_invite_to_friend`] from a guest of `host`, whose tag names it to each
    /// device apart.
    pub(crate) async fn send_member_invite_to_friend(
        &self,
        endpoint: &Endpoint,
        devices: &[(PeerId, PeerAddr)],
        host: PeerId,
        invite: Invite,
    ) -> bool {
        let pass = self.0.pass;
        let msg = |device| Msg::MemberInvite {
            pass,
            invite: MemberInvite {
                host: HostTag::of(host, device),
                headcount: invite.headcount,
                capacity: invite.capacity,
            },
        };
        self.send_to_friend(endpoint, devices, msg).await
    }

    async fn send_to_friend(
        &self,
        endpoint: &Endpoint,
        devices: &[(PeerId, PeerAddr)],
        msg: impl Fn(PeerId) -> Msg,
    ) -> bool {
        let mut sends = JoinSet::new();
        for (device, hint) in devices {
            let Some(addr) = crate::addr::dial_addr(endpoint, *device, hint) else {
                continue;
            };
            let (link, endpoint, msg) = (self.clone(), endpoint.clone(), msg(*device));
            sends.spawn(async move { link.send(&endpoint, addr, msg).await });
        }
        while let Some(sent) = sends.join_next().await {
            if matches!(sent, Ok(true)) {
                sends.detach_all();
                return true;
            }
        }
        false
    }

    /// Asks the member at `addr` for its host's code, on one connection. `None` unless the
    /// account `expected` gives one within the ask's deadline: a member that will not says no
    /// more. [`Lobby::fetch_code`] and [`Room::fetch_code`] also hold the code to the host the
    /// invite named, which this does not.
    ///
    /// [`Lobby::fetch_code`]: crate::Lobby::fetch_code
    /// [`Room::fetch_code`]: crate::Room::fetch_code
    pub async fn fetch_code(
        &self,
        endpoint: &Endpoint,
        addr: EndpointAddr,
        expected: DiscordId,
    ) -> Option<MemberCode> {
        let fetch = Msg::Fetch { pass: self.0.pass }.to_bytes();
        let fetched = async {
            let conn = endpoint.connect(addr, ALPN).await.ok()?;
            let (mut send, mut recv) = conn.open_bi().await.ok()?;
            // Signed out while this dialed: the pass stays here.
            if self.revoked() {
                return None;
            }
            write_frame(&mut send, &fetch).await?;
            let frame = read_frame(&mut recv).await?;
            let member = PeerId(*conn.remote_id().as_bytes());
            let code = hear_code(&frame, &member, &self.0.keys, expected, unix_ms()).ok();
            conn.close(0u32.into(), b"");
            code
        };
        tokio::time::timeout(ASK_DEADLINE, fetched).await.ok()?
    }

    /// The code for a member's `invite`. `None` for a host's, and for a code that names another
    /// host than the invite did.
    pub(crate) async fn fetch_for(
        &self,
        endpoint: &Endpoint,
        invite: &Pending,
    ) -> Option<MemberCode> {
        let Via::Member { tag } = invite.via else {
            return None;
        };
        self.fetch_tagged(endpoint, invite.host, invite.from, tag)
            .await
    }

    /// The code of the room a friend who answered is a guest in, when they said they hold one.
    /// `None` for a friend in no room, and for a code that names another host than their answer
    /// did.
    pub(crate) async fn fetch_seen(&self, endpoint: &Endpoint, seen: &Seen) -> Option<MemberCode> {
        let room = seen.room.filter(|room| room.gives_code)?;
        self.fetch_tagged(endpoint, seen.device, seen.discord, room.tag)
            .await
    }

    /// The code the member `from` gives on `device`, held to the host `tag` names for this
    /// device: the friend knocks at the host it was shown, or nowhere.
    async fn fetch_tagged(
        &self,
        endpoint: &Endpoint,
        device: PeerId,
        from: DiscordId,
        tag: HostTag,
    ) -> Option<MemberCode> {
        let addr = self.addr_of(endpoint, device)?;
        let code = self.fetch_code(endpoint, addr, from).await?;
        (HostTag::of(code.host, self.0.device) == tag).then_some(code)
    }

    /// Asks the host who sent `invite` once, and says whether it still hosts. An answer that
    /// says otherwise drops the invite, as any answer does. `false` for a member's invite.
    pub(crate) async fn host_invite_stands(&self, endpoint: &Endpoint, invite: &Pending) -> bool {
        if invite.via != Via::Host {
            return false;
        }
        let asked = async {
            let addr = self.addr_of(endpoint, invite.host)?;
            let conn = crate::net::dial_friend(endpoint, addr, false).await.ok()?;
            watching::talk(&Arc::downgrade(&self.0), conn, &mut None).await
        };
        let Ok(Some(reply)) = tokio::time::timeout(ASK_DEADLINE, asked).await else {
            return false;
        };
        let own = HostTag::of(invite.host, self.0.device);
        reply.heard.who.discord() == invite.from
            && reply.heard.room.is_some_and(|room| room.host == own)
    }

    /// `ticket`, which holds no address, with the one the friends book has for its host. The
    /// book holds one only in relay-less tests, which cannot find a device by its key.
    pub fn with_hint(&self, endpoint: &Endpoint, mut ticket: RoomTicket) -> RoomTicket {
        let host = PeerId(*ticket.addr.id.as_bytes());
        if ticket.addr.addrs.is_empty()
            && let Some(addr) = self.addr_of(endpoint, host)
        {
            ticket.addr = addr;
        }
        ticket
    }

    /// Where to dial `device`, by the book's hint when it holds one.
    fn addr_of(&self, endpoint: &Endpoint, device: PeerId) -> Option<EndpointAddr> {
        let hint = self.0.book.borrow().hint(device).unwrap_or_default();
        crate::addr::dial_addr(endpoint, device, &hint)
    }

    /// The devices the book holds for `friend`.
    pub(crate) fn devices_of(&self, friend: DiscordId) -> Vec<(PeerId, PeerAddr)> {
        let book = self.0.book.borrow();
        let devices = book.friends.get(&friend.get()).into_iter().flatten();
        devices.map(Device::to_dial).collect()
    }

    /// Runs the lobby's asking on a room's `endpoint`.
    pub(crate) fn ask_on(&self, endpoint: Endpoint) -> Asking {
        let (tx, seen) = watch::channel(Vec::new());
        let link = Arc::downgrade(&self.0);
        let mut task = JoinSet::new();
        task.spawn(poll(endpoint, link.clone(), tx));
        Asking {
            link,
            seen,
            _task: task,
        }
    }

    /// Drops what the inbox holds from anyone the book no longer counts as a friend.
    pub(super) fn drop_unfriended(&self) {
        let is_friend = |id| self.0.book.borrow().knows(id);
        self.with_inbox(|inbox, _| inbox.retain(is_friend));
    }

    /// The receiver's whole handling of one invite frame from `peer`. No frame goes back.
    pub(super) fn receive_invite(&self, frame: &[u8], peer: PeerId) -> Option<()> {
        let is_friend = |id| self.0.book.borrow().knows(id);
        let (keys, now) = (&self.0.keys, unix_ms());
        let (who, invite, via) = match Msg::parse(frame).ok()? {
            Msg::MemberInvite { .. } => {
                let (who, sent) = hear_member_invite(frame, &peer, keys, is_friend, now).ok()?;
                let invite = Invite {
                    headcount: sent.headcount,
                    capacity: sent.capacity,
                };
                (who, invite, Via::Member { tag: sent.host })
            }
            _ => {
                let (who, invite) = hear_invite(frame, &peer, keys, is_friend, now).ok()?;
                (who, invite, Via::Host)
            }
        };
        self.learn(who.discord(), peer);
        self.with_inbox(|inbox, now| inbox.receive(&who, invite, via, now))
            .ok()?;
        self.0.invites.expiring.call_once(|| {
            tokio::spawn(expire(Arc::downgrade(&self.0), self.invites()));
        });
        Some(())
    }

    /// Drops what an answer or Now ends: a host's invite once it no longer hosts, and a
    /// member's once it left the room it invited into.
    pub(super) fn withdraw_closed(&self, heard: &Heard) {
        let device = heard.who.device();
        // A host names itself in the tag it makes for this app, the asker.
        let own = HostTag::of(device, self.0.device);
        let room = heard.room.map(|room| room.host);
        self.with_inbox(|inbox, _| inbox.heard(&device, room, own));
    }

    /// Runs `f` on the inbox at this moment, then shows what stands.
    fn with_inbox<T>(&self, f: impl FnOnce(&mut Inbox, u64) -> T) -> T {
        let invites = &self.0.invites;
        let mut inbox = invites.inbox.lock().unwrap_or_else(|e| e.into_inner());
        let now = mono_ms();
        let out = f(&mut inbox, now);
        let pending = inbox.pending(now);
        invites.shown.send_if_modified(|shown| {
            let changed = *shown != pending;
            *shown = pending;
            changed
        });
        out
    }
}

fn left(expires_at_ms: u64) -> Duration {
    Duration::from_millis(expires_at_ms.saturating_sub(mono_ms()))
}

/// Takes each invite off the watch when it ends. Stops when the link drops, which drops the
/// watch's sender.
async fn expire(link: Weak<Inner>, mut shown: watch::Receiver<Vec<Pending>>) {
    loop {
        let next = shown
            .borrow_and_update()
            .iter()
            .map(|p| p.expires_at_ms)
            .min();
        tokio::select! {
            () = tokio::time::sleep(left(next.unwrap_or(0))), if next.is_some() => {
                let Some(link) = link.upgrade() else { return };
                FriendLink(link).with_inbox(|_, _| ());
            }
            changed = shown.changed() => if changed.is_err() { return },
        }
    }
}
