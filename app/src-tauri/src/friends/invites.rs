//! Friend invites in the app: the friends the **Invite friends** modal lists, for a room's host
//! and members alike (`friends://invitable`), the cards of the invites friends sent, in the lobby
//! and in a room (`friends://invites`), and the commands behind their buttons
//! (`app/src/lib/friendInvites.ts`). A friend is named by the face key of [`view`], never by a
//! Discord id or a device.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use mosh_core::friend::{HostTag, MemberCode, Seen};
use mosh_core::friend_invite::{Pending, Via};
use mosh_core::friends::{Friend, FriendId, Friends};
use mosh_core::ids::PeerId;
use mosh_core::pass::DiscordId;
use mosh_core::wire::MAX_MEMBERS;
use mosh_engine::{FriendLink, Room, RoomTicket, Session};
use serde::Serialize;
use tauri::async_runtime::spawn;
use tauri::{AppHandle, Emitter, Manager, State, UserAttentionType};
use tokio::sync::watch;
use tokio::time::Instant;

use super::view::{self, FriendSeen, FriendsView, face_key, listed_key, name_of};
use super::{BoxFuture, Rail, World};
use crate::commands::{AppState, Res, current_session, err};
use crate::invites::Attention;
use crate::presence::sleep_until_some;

/// A join or a check for a card that is gone.
pub const NO_INVITE: &str = "That invite is no longer there.";
/// A member's invite to a friend whose app would show nothing of it.
pub const NEEDS_UPDATE: &str = "This friend's AudioMosh needs an update to take your invite.";
/// An invite that gets nobody in any more.
pub const DEAD_INVITE: &str = "That invite is no longer good. Ask for a new one.";
/// The room ended while this member asked from it whether an invite still stands.
pub const ROOM_ENDED: &str = "Your room ended first. Press Join again.";
/// How long a join on a member's invite waits for the lobby, which opens again a moment after
/// this member leaves a room.
const LOBBY_WAIT: Duration = Duration::from_secs(12);

/// Where a friend with AudioMosh open is.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Where {
    /// In no room.
    Open,
    /// In another room. `host` is None when its host is not a friend who answered.
    Room { host: Option<String> },
}

/// What an online friend's row offers.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Offer {
    Invite,
    /// An invite of this member's stands.
    Invited,
    /// Their app is too old to read a member's invite.
    Update,
}

/// Why nobody can be invited right now.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Blocked {
    Full,
    /// This member is a guest and holds no code: the host turned members' invites off, or runs an
    /// older app.
    Host,
}

/// A friend who has AudioMosh open and is not in this room.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OnlineFriend {
    #[serde(flatten)]
    pub face: FriendSeen,
    #[serde(rename = "where")]
    pub at: Where,
    pub offer: Offer,
}

/// What the modal lists.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InviteFriendsView {
    SignedOut,
    Friends {
        online: Vec<OnlineFriend>,
        /// Every other friend on the list who is not in this room.
        offline: Vec<FriendSeen>,
        blocked: Option<Blocked>,
        /// Nobody has answered yet, and an answer may still come.
        looking: bool,
    },
}

/// Whose room an invite is to.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InviteTo {
    /// The inviter hosts it.
    Own,
    /// The inviter is a guest there. `host` names its host when that is a friend who answered.
    Member { host: Option<String> },
}

/// An invite a friend sent.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FriendInviteView {
    pub from: FriendSeen,
    pub to: InviteTo,
    pub count: u8,
    pub cap: u8,
    /// Wall clock.
    pub expires_ms: u64,
}

/// What the page says of itself, and of what it did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Page {
    /// The invite friends modal shows.
    pub open: bool,
    /// Grows at each invite sent, so the follow looks again at whom its room has invited.
    pub sent: u64,
}

/// What the modal's follow waits on, set short in tests.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// How long a guest keeps asking its friends after the modal closes.
    pub linger: Duration,
    /// How long the modal says it is looking while nobody has answered.
    pub looking: Duration,
}

pub const PACE: Pace = Pace {
    linger: Duration::from_secs(60),
    looking: Duration::from_secs(8),
};

/// How often a guest's Invited chips are looked at again, since one lapses with no news.
const SENT_CHECK: Duration = Duration::from_secs(5);

/// The friends of the list, by name, whose pictures load besides those who answered, while the
/// modal shows. A list holds up to 1000, and each view carries every picture it has.
const PICTURED: usize = 32;

/// What each event last said, for a page that loads after it was said, and what the page said.
#[derive(Default)]
pub struct Said {
    invites: watch::Sender<Vec<FriendInviteView>>,
    invitable: watch::Sender<Option<InviteFriendsView>>,
    pub(super) page: watch::Sender<Page>,
}

impl Said {
    /// What `friends://invitable` last said.
    pub(super) fn invitable(&self) -> Option<InviteFriendsView> {
        self.invitable.borrow().clone()
    }

    fn set_open(&self, open: bool) {
        self.page
            .send_if_modified(|p| std::mem::replace(&mut p.open, open) != open);
    }
}

impl Rail {
    /// The link held now, and each one that takes its place.
    pub fn links(&self) -> watch::Receiver<Option<FriendLink>> {
        self.now().link.subscribe()
    }

    /// The friend the page names `key`, if `among` holds them and they are still on the list.
    /// Only a checked pass makes a [`DiscordId`], so the caller gives the ones it has heard from.
    pub fn friend(
        &self,
        key: &str,
        among: impl IntoIterator<Item = DiscordId>,
    ) -> Option<DiscordId> {
        let friends = self.0.friends.borrow();
        among
            .into_iter()
            .find(|&id| face_key(id) == key && friends.get(id).is_some())
    }

    /// The invite that stands from the friend the page names `key`, unless this user muted them:
    /// that one has no card. It stays standing.
    pub fn invite(&self, key: &str) -> Option<Pending> {
        let standing = self.link()?.invites().borrow().clone();
        let from = self.friend(key, standing.iter().map(|p| p.from))?;
        if self.0.friends.borrow().get(from)?.invites_muted() {
            return None;
        }
        standing.into_iter().find(|p| p.from == from)
    }

    /// Mutes the invites of the friend the page names `key`, or shows them again. A mute also
    /// drops the invite that stands. False when no friend goes by that key.
    pub async fn set_muted(&self, key: &str, muted: bool) -> bool {
        let friends = self.0.world.friends().unwrap_or_default();
        let Some(friend) = friends.iter().find(|f| listed_key(f.id) == key) else {
            return false;
        };
        if muted {
            self.dismiss_invite(key);
        }
        self.0.world.mute_invites(friend.id, muted);
        // The cards follow the list the rail holds.
        self.reconcile().await;
        true
    }

    /// The friends whose invites are muted, by name, with their pictures.
    pub async fn muted(&self) -> Vec<FriendSeen> {
        let friends = self.0.world.friends().unwrap_or_default();
        // All at once: each one that does not load can take 10 seconds to say so.
        let muted: Vec<_> = friends
            .iter()
            .filter(|f| f.invites_muted())
            .map(|f| {
                let picture = f.avatar.as_ref().map(|_| self.0.world.picture(f.id));
                (f, picture.map(spawn))
            })
            .collect();
        let mut faces = Vec::new();
        for (friend, picture) in muted {
            let picture = match picture {
                Some(loading) => loading.await.ok().flatten(),
                None => None,
            };
            faces.push(FriendSeen {
                key: listed_key(friend.id),
                name: name_of(Some(friend)),
                handle: String::new(),
                picture,
            });
        }
        faces.sort_by_cached_key(|f| (f.name.to_lowercase(), f.key.clone()));
        faces
    }

    /// Removes `invite`'s card, unless a newer invite has taken its place.
    pub fn drop_invite(&self, invite: &Pending) {
        if let Some(link) = self.link()
            && link.invites().borrow().contains(invite)
        {
            link.dismiss_invite(invite.from);
        }
    }

    /// The code a member's `invite` needs, fetched from that member by the lobby, once it is
    /// open. `None` when it does not open in time, `Some(None)` when the member gives no code.
    /// The fetch runs with nothing of the rail held, as in [`Rail::ticket_to_ask`].
    async fn lobby_fetch(&self, invite: &Pending) -> Option<Option<MemberCode>> {
        let fetched = async {
            loop {
                let fetch = {
                    let held = self.0.state.lock().await;
                    held.lobby.as_ref().map(|o| o.lobby.fetch_code(invite))
                };
                if let Some(fetch) = fetch {
                    return fetch.await;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(LOBBY_WAIT, fetched).await.ok()
    }

    /// Uses up `from`'s invite, once this member is in that room.
    pub fn take_invite(&self, from: DiscordId) {
        if let Some(link) = self.link() {
            link.take_invite(from);
        }
    }

    /// **Not now** on the card of the friend the page names `key`.
    pub fn dismiss_invite(&self, key: &str) {
        if let (Some(invite), Some(link)) = (self.invite(key), self.link()) {
            link.dismiss_invite(invite.from);
        }
    }
}

/// What a join on `invite` dials: a host's on the host's key, a member's with the code that
/// member gives now. An invite with nothing to dial drops its card.
pub async fn invite_ticket(rail: &Rail, invite: &Pending) -> Res<RoomTicket> {
    let ticket = match invite.via {
        Via::Host => RoomTicket::on_key(invite.host),
        Via::Member { .. } => {
            let fetched = rail.lobby_fetch(invite).await;
            // Signed out while the friend answered: the invite is nobody's now.
            rail.link().ok_or(NO_INVITE)?;
            fetched
                .ok_or("Could not reach this friend. Try again in a moment.")?
                .and_then(RoomTicket::of_member_code)
        }
    };
    ticket.ok_or_else(|| {
        rail.drop_invite(invite);
        DEAD_INVITE.into()
    })
}

/// Whether the invite on the card of the friend `key` still stands, asked from `room` before
/// this member leaves it. One that does not drops its card, so nobody leaves a room for it.
pub(super) async fn check_invite(rail: &Rail, room: &Room, key: &str) -> Res<()> {
    let invite = rail.invite(key).ok_or(NO_INVITE)?;
    let stands = match invite.via {
        Via::Host => room.host_invite_stands(&invite).await,
        Via::Member { .. } => room.fetch_code(&invite).await.is_some(),
    };
    if !stands {
        // A room that ended took its endpoint with it, so nobody was asked.
        if room.state().has_changed().is_err() {
            return Err(ROOM_ENDED.into());
        }
        rail.drop_invite(&invite);
        return Err(DEAD_INVITE.into());
    }
    Ok(())
}

#[tauri::command]
pub async fn check_friend_invite(
    state: State<'_, AppState>,
    rail: State<'_, Rail>,
    id: String,
) -> Res<()> {
    let session = current_session(&state).await?;
    check_invite(&rail, session.room(), &id).await
}

/// The pictures of the friends a list shows, loaded one at a time, each asked for once.
#[derive(Default)]
struct Pictures {
    loaded: HashMap<FriendId, String>,
    asked: HashSet<FriendId>,
    loading: Option<(FriendId, BoxFuture<Option<String>>)>,
}

impl Pictures {
    /// Starts on the next of `shown` with a picture not asked for, unless one is loading.
    fn load_next<'a>(&mut self, mut shown: impl Iterator<Item = &'a Friend>, world: &dyn World) {
        if self.loading.is_some() {
            return;
        }
        let next = shown
            .find(|f| f.avatar.is_some() && !self.asked.contains(&f.id))
            .map(|f| f.id);
        self.loading = next.map(|id| (id, world.picture(id)));
        self.asked.extend(next);
    }

    /// Resolves once the picture being loaded is in. Never, while none is.
    async fn arrives(&mut self) {
        let Some((id, picture)) = &mut self.loading else {
            return std::future::pending().await;
        };
        let (id, url) = (*id, picture.as_mut().await);
        self.loading = None;
        if let Some(url) = url {
            self.loaded.insert(id, url);
        }
    }
}

/// Resolves when `watch` has news. Never, without one or once its sender is gone.
async fn news<T>(watch: &mut Option<watch::Receiver<T>>) {
    if let Some(watch) = watch
        && watch.changed().await.is_ok()
    {
        return;
    }
    std::future::pending().await
}

/// The room as the member looking at the modal has it.
pub(super) struct Inside<'a> {
    /// Every member's device.
    pub members: &'a [PeerId],
    /// The tag this device's friends name the room by, to this device.
    pub tag: HostTag,
    pub hosting: bool,
    /// A guest holds the host's code, so it can invite.
    pub code: bool,
    /// Whom this member has invited: a host's gate notes them, a guest its room.
    pub invited: &'a [DiscordId],
}

/// Whether any device of `friend` that answered runs an app that reads a member's invite.
fn reads_member_invites(seen: &[Seen], friend: u64) -> bool {
    seen.iter()
        .any(|s| s.discord.get() == friend && s.member_invites)
}

/// Whom the member in `room` can invite: the friends who answered and are not in it, and the rest
/// of its list. `looking` says an answer may still come.
pub(super) fn invitable(
    room: &Inside,
    seen: &[Seen],
    friends: &Friends,
    pictures: &HashMap<FriendId, String>,
    looking: bool,
) -> InviteFriendsView {
    // A friend is in the room when any device of theirs is, one that answered or one on the list.
    let member = |device: &PeerId| room.members.contains(device);
    let answered_here = seen.iter().filter(|s| member(&s.device));
    let mut here: HashSet<u64> = answered_here.map(|s| s.discord.get()).collect();
    for friend in friends.iter() {
        let devices = friend.devices().iter().chain(friend.heard());
        if devices.chain(friend.listed()).any(member) {
            here.insert(friend.id.get());
        }
    }
    let others: Vec<Seen> = seen
        .iter()
        .filter(|s| !here.contains(&s.discord.get()))
        .copied()
        .collect();
    let listed: HashMap<String, &Friend> = friends.iter().map(|f| (listed_key(f.id), f)).collect();
    let picture = |face: &FriendSeen| {
        let id = listed.get(&face.key)?.id;
        pictures.get(&id).cloned()
    };
    let offer = |id: FriendId| {
        let theirs = |d: &DiscordId| d.get() == id.get();
        // A host's invite is read by any app that takes invites at all.
        let reads = room.hosting || reads_member_invites(seen, id.get());
        match (reads, room.invited.iter().any(theirs)) {
            (false, _) => Offer::Update,
            (true, true) => Offer::Invited,
            (true, false) => Offer::Invite,
        }
    };
    let (rooms, open) = match view::view(&others, friends, &HashMap::new()) {
        FriendsView::Friends { rooms, open } => (rooms, open),
        FriendsView::Off => Default::default(),
    };
    // A friend who answers that they are in this room, and is not, has just left it.
    let own = view::room_key(room.tag);
    let elsewhere = rooms.into_iter().flat_map(|r| {
        let at = match r.key == own {
            true => Where::Open,
            false => Where::Room { host: r.host_name },
        };
        r.friends.into_iter().map(move |face| (face, at.clone()))
    });
    let mut online: Vec<OnlineFriend> = open
        .into_iter()
        .map(|face| (face, Where::Open))
        .chain(elsewhere)
        .filter_map(|(mut face, at)| {
            let id = listed.get(&face.key)?.id;
            face.picture = picture(&face);
            Some(OnlineFriend {
                offer: offer(id),
                face,
                at,
            })
        })
        .collect();
    // By name alone, so a row does not move as its friend comes and goes from rooms.
    online.sort_by_cached_key(|f| (f.face.name.to_lowercase(), f.face.key.clone()));
    let shown: HashSet<&str> = online.iter().map(|f| f.face.key.as_str()).collect();
    let mut offline: Vec<FriendSeen> = friends
        .iter()
        .filter(|f| !here.contains(&f.id.get()))
        .map(|f| FriendSeen {
            key: listed_key(f.id),
            name: name_of(Some(f)),
            handle: String::new(),
            picture: pictures.get(&f.id).cloned(),
        })
        .filter(|face| !shown.contains(face.key.as_str()))
        .collect();
    offline.sort_by_cached_key(|f| (f.name.to_lowercase(), f.key.clone()));
    let blocked = match () {
        () if !room.hosting && !room.code => Some(Blocked::Host),
        () if room.members.len() >= MAX_MEMBERS => Some(Blocked::Full),
        () => None,
    };
    InviteFriendsView::Friends {
        looking: looking && online.is_empty(),
        online,
        offline,
        blocked,
    }
}

/// The cards for `pending`, each with the wall-clock time `ends_ms` gives it. `host_named` names
/// the host a member's invite tags, when that host is a friend who answered. A sender who is not
/// on the list, or whose invites this user muted, has no card.
pub(super) fn cards(
    pending: &[Pending],
    friends: &Friends,
    pictures: &HashMap<FriendId, String>,
    host_named: impl Fn(HostTag) -> Option<String>,
    ends_ms: impl Fn(&Pending) -> Option<u64>,
) -> Vec<FriendInviteView> {
    pending
        .iter()
        .filter_map(|p| {
            let friend = friends.get(p.from).filter(|f| !f.invites_muted())?;
            Some(FriendInviteView {
                from: FriendSeen {
                    key: face_key(p.from),
                    name: name_of(Some(friend)),
                    handle: String::new(),
                    picture: pictures.get(&friend.id).cloned(),
                },
                to: match p.via {
                    Via::Host => InviteTo::Own,
                    Via::Member { tag } => InviteTo::Member {
                        host: host_named(tag),
                    },
                },
                count: p.invite.headcount,
                cap: p.invite.capacity,
                expires_ms: ends_ms(p)?,
            })
        })
        .collect()
}

/// Says the cards, and again at each change: the invites of the link held now, and none without
/// one. It runs for the whole run of the app, so the cards reach the lobby and a room alike.
/// With them it says whether the window should ask for attention.
pub(super) async fn follow_invites(rail: Rail, mut say: impl FnMut(&Vec<FriendInviteView>, bool)) {
    let mut links = rail.links();
    let mut friends = rail.0.friends.subscribe();
    // Who has answered the lobby, which names the host of a member's invite.
    let mut answers = rail.0.seen.subscribe();
    let mut pending = links.borrow_and_update().as_ref().map(FriendLink::invites);
    let mut pictures = Pictures::default();
    // Each invite's end on the wall clock, fixed when first seen, so a card's time stays put.
    let mut ends: HashMap<(DiscordId, u64), u64> = HashMap::new();
    // Each invite's host, kept once named: the lobby forgets its answers while it opens again.
    let mut hosts: HashMap<(DiscordId, u64), DiscordId> = HashMap::new();
    let mut attention = Attention::default();
    let mut said = None;
    loop {
        let standing = pending
            .as_mut()
            .map(|p| p.borrow_and_update().clone())
            .unwrap_or_default();
        let link = rail.link();
        ends = standing
            .iter()
            .filter_map(|p| {
                let id = (p.from, p.expires_at_ms);
                let end = ends.get(&id).copied().or_else(|| {
                    let left = link.as_ref()?.invite_time_left(p);
                    Some(rail.0.world.now_ms() + left.as_millis() as u64)
                })?;
                Some((id, end))
            })
            .collect();
        // Not kept across the wait below: a link lives only as long as the rail holds it.
        drop(link);
        // Before the borrows: `door_to_ask` takes this lock first and then borrows the answers.
        let me = rail.me();
        let now = {
            let friends = friends.borrow_and_update();
            let answered = answers.borrow_and_update();
            hosts.retain(|id, _| ends.contains_key(id));
            for p in &standing {
                let Via::Member { tag } = p.via else { continue };
                let host = me.and_then(|me| {
                    let tagged = |s: &&Seen| HostTag::of(s.device, me) == tag;
                    answered.iter().find(tagged)
                });
                if let Some(host) = host {
                    hosts.insert((p.from, p.expires_at_ms), host.discord);
                }
            }
            let senders = standing.iter().filter_map(|p| friends.get(p.from));
            pictures.load_next(senders, &*rail.0.world);
            let host_of = |tag: HostTag| {
                let named = standing.iter().find(|p| p.via == Via::Member { tag })?;
                let host = hosts.get(&(named.from, named.expires_at_ms))?;
                friends.get(*host).map(|f| name_of(Some(f)))
            };
            cards(&standing, &friends, &pictures.loaded, host_of, |p| {
                ends.get(&(p.from, p.expires_at_ms)).copied()
            })
        };
        if said.as_ref() != Some(&now) {
            // A friend who invites again has a card with a later end, which is news.
            let cards: Vec<(String, u64)> = now
                .iter()
                .map(|c| (c.from.key.clone(), c.expires_ms))
                .collect();
            say(&now, attention.news(&cards, rail.0.world.now_ms()));
            said = Some(now);
        }
        tokio::select! {
            changed = links.changed() => {
                if changed.is_err() {
                    return;
                }
                pending = links.borrow_and_update().as_ref().map(FriendLink::invites);
                pictures = Pictures::default();
            }
            changed = friends.changed() => if changed.is_err() { return },
            changed = answers.changed() => if changed.is_err() { return },
            () = news(&mut pending) => {}
            () = pictures.arrives() => {}
        }
    }
}

/// Says whom the member of `room` can invite, at once and at each change. A host's room asks its
/// friends all along, a guest's while the modal shows and for [`Pace::linger`] after.
pub(super) async fn follow_invitable(
    room: &Room,
    rail: &Rail,
    mut page: watch::Receiver<Page>,
    pace: Pace,
    mut say: impl FnMut(&InviteFriendsView),
) {
    let mut gate = room.gate_watch();
    let mut state = room.state();
    let mut code = room.member_invite();
    let mut links = rail.links();
    let mut friends = rail.0.friends.subscribe();
    // The friends who answer this room, while it asks them, and since when it does.
    let mut seen = None;
    let mut since = Instant::now();
    let mut pictures = Pictures::default();
    let mut said = None;
    let mut was_open = false;
    // Until when a guest keeps asking after its modal closed.
    let mut linger: Option<Instant> = None;
    loop {
        let open = page.borrow_and_update().open;
        let now = Instant::now();
        if was_open && !open {
            linger = Some(now + pace.linger);
        }
        was_open = open;
        linger = linger.filter(|until| now < *until);
        let linked = {
            let link = links.borrow_and_update();
            if link.has_changed() {
                // The old link's watch ends with it. The new link asks afresh.
                seen = None;
                pictures = Pictures::default();
            }
            link.is_some()
        };
        let hosting = room.is_host();
        if !linked || !(hosting || open || linger.is_some()) {
            room.stop_asking_friends();
            seen = None;
        } else if seen.is_none() {
            seen = room.friends_seen();
            since = now;
        }
        let noted = gate.borrow_and_update().invited.clone();
        let invited = match hosting {
            true => noted,
            false => room.sent_invites(),
        };
        let view = if !linked {
            InviteFriendsView::SignedOut
        } else {
            let answered = seen
                .as_mut()
                .map(|s| s.borrow_and_update().clone())
                .unwrap_or_default();
            let (members, host) = {
                let s = state.borrow_and_update();
                let members: Vec<PeerId> = s.members.values().map(|m| m.peer).collect();
                (members, s.members.get(&s.host).map(|m| m.peer))
            };
            let inside = Inside {
                members: &members,
                tag: HostTag::of(host.unwrap_or(room.peer()), room.peer()),
                hosting,
                code: code.borrow_and_update().is_some(),
                invited: &invited,
            };
            let friends = friends.borrow_and_update();
            // Who answered first, then the first of the list by name, which the modal shows
            // unfolded.
            let mut listed: Vec<&Friend> = match open {
                true => friends.iter().collect(),
                false => Vec::new(),
            };
            listed.sort_by_cached_key(|f| name_of(Some(f)).to_lowercase());
            let rows = answered.iter().filter_map(|s| friends.get(s.discord));
            let rows = rows.chain(listed.into_iter().take(PICTURED));
            pictures.load_next(rows, &*rail.0.world);
            let looking = seen.is_none() || now < since + pace.looking;
            invitable(&inside, &answered, &friends, &pictures.loaded, looking)
        };
        if said.as_ref() != Some(&view) {
            say(&view);
            said = Some(view);
        }
        let wake = [
            linger,
            Some(since + pace.looking).filter(|at| seen.is_some() && now < *at),
            (!hosting && !invited.is_empty()).then(|| now + SENT_CHECK),
        ];
        tokio::select! {
            changed = gate.changed() => if changed.is_err() { return },
            changed = state.changed() => if changed.is_err() { return },
            changed = code.changed() => if changed.is_err() { return },
            changed = page.changed() => if changed.is_err() { return },
            changed = links.changed() => {
                if changed.is_err() {
                    return;
                }
                // Only a wake-up. The top of the loop reads the change, as it does when
                // another arm wins the same poll.
                links.mark_changed();
            }
            changed = friends.changed() => if changed.is_err() { return },
            () = news(&mut seen) => {}
            () = pictures.arrives() => {}
            () = sleep_until_some(wake.into_iter().flatten().min()) => {}
        }
    }
}

/// Follows whom the member of `room` can invite into `said`, and tells each change. The last view
/// goes with the follow, however it ends, so no later room's page reads its names and pictures,
/// and so does the word that the modal shows.
pub(super) async fn keep_invitable(
    room: &Room,
    rail: &Rail,
    said: &Said,
    pace: Pace,
    mut tell: impl FnMut(&InviteFriendsView),
) {
    struct Forget<'a>(&'a Said);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            self.0.invitable.send_replace(None);
            self.0.set_open(false);
        }
    }
    let _forget = Forget(said);
    follow_invitable(room, rail, said.page.subscribe(), pace, |view| {
        said.invitable.send_replace(Some(view.clone()));
        tell(view);
    })
    .await;
}

/// Starts what feeds `friends://invites`, for the whole run of the app. Call it once the
/// [`Rail`] is managed.
pub fn setup(app: &AppHandle) {
    app.manage(Said::default());
    let rail = app.state::<Rail>().inner().clone();
    let app = app.clone();
    spawn(follow_invites(rail, move |cards, flash| {
        app.state::<Said>().invites.send_replace(cards.clone());
        let _ = app.emit("friends://invites", cards);
        // Attention only: never focus, which would take the keys from another window, and never
        // a sound.
        if flash && let Some(window) = app.get_webview_window("main") {
            let _ = window.request_user_attention(Some(UserAttentionType::Informational));
        }
    }));
}

/// Drops each invite whose sender is a member of `room`, where this member is too: it is an invite
/// into this room, or into one its sender has left.
pub(super) async fn drop_invites_from_members(room: &Room, rail: &Rail) {
    let mut state = room.state();
    let mut links = rail.links();
    let mut pending = links.borrow_and_update().as_ref().map(FriendLink::invites);
    loop {
        let standing = pending
            .as_mut()
            .map(|p| p.borrow_and_update().clone())
            .unwrap_or_default();
        let members: Vec<PeerId> = {
            let s = state.borrow_and_update();
            s.members.values().map(|m| m.peer).collect()
        };
        for invite in standing.iter().filter(|p| members.contains(&p.host)) {
            rail.drop_invite(invite);
        }
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            changed = links.changed() => {
                if changed.is_err() {
                    return;
                }
                pending = links.borrow_and_update().as_ref().map(FriendLink::invites);
            }
            () = news(&mut pending) => {}
        }
    }
}

/// What feeds `friends://invitable` while this member is in the room of `session`.
pub async fn follow_room(app: AppHandle, session: Arc<Session>) {
    let rail = app.state::<Rail>().inner().clone();
    let said = app.state::<Said>();
    let keep = keep_invitable(session.room(), &rail, &said, PACE, |view| {
        let _ = app.emit("friends://invitable", view);
    });
    tokio::join!(keep, drop_invites_from_members(session.room(), &rail));
}

/// Invites the friend the page names `key` into `room`, as its host or as a member of it.
pub(super) async fn send_invite(rail: &Rail, room: &Room, key: &str) -> Res<()> {
    let seen = room
        .friends_seen()
        .ok_or("sign in with Discord to invite a friend")?;
    let answered = seen.borrow().clone();
    let friend = rail
        .friend(key, answered.iter().map(|s| s.discord))
        .ok_or("could not reach this friend")?;
    // The send would succeed, and an older app would drop the frame without a word.
    if !room.is_host() && !reads_member_invites(&answered, friend.get()) {
        return Err(NEEDS_UPDATE.into());
    }
    room.invite_friend(friend).await.map_err(err)
}

#[tauri::command]
pub async fn invite_friend(
    state: State<'_, AppState>,
    rail: State<'_, Rail>,
    said: State<'_, Said>,
    id: String,
) -> Res<()> {
    let session = current_session(&state).await?;
    send_invite(&rail, session.room(), &id).await?;
    said.page.send_modify(|p| p.sent = p.sent.wrapping_add(1));
    Ok(())
}

/// The invite friends modal opened or closed.
#[tauri::command]
pub fn invite_friends_open(said: State<'_, Said>, open: bool) {
    said.set_open(open);
}

#[tauri::command]
pub fn dismiss_friend_invite(rail: State<'_, Rail>, id: String) {
    rail.dismiss_invite(&id);
}

/// **Mute invites from** on a card.
#[tauri::command]
pub async fn mute_friend_invites(rail: State<'_, Rail>, id: String) -> Res<()> {
    match rail.set_muted(&id, true).await {
        true => Ok(()),
        false => Err("That friend is no longer on your list.".into()),
    }
}

#[tauri::command]
pub async fn muted_invites(rail: State<'_, Rail>) -> Res<Vec<FriendSeen>> {
    Ok(rail.muted().await)
}

/// **Unmute** in Settings.
#[tauri::command]
pub async fn unmute_friend_invites(rail: State<'_, Rail>, id: String) -> Res<()> {
    match rail.set_muted(&id, false).await {
        true => Ok(()),
        false => Err("That friend is no longer on your list.".into()),
    }
}

#[tauri::command]
pub fn friend_invites(said: State<'_, Said>) -> Vec<FriendInviteView> {
    said.invites.borrow().clone()
}

#[tauri::command]
pub fn invitable_friends(said: State<'_, Said>) -> Option<InviteFriendsView> {
    // Only a page that has just loaded asks, and it shows no modal.
    said.set_open(false);
    said.invitable()
}
