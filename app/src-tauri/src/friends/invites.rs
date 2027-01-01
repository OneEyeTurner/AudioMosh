//! Friend invites in the app: the friends the room's invite panel lists (`friends://invitable`),
//! the cards the lobby shows (`friends://invites`) and the commands behind their buttons
//! (`app/src/lib/friendInvites.ts`). A friend is named by the face key of [`view`], never by a
//! Discord id or a device.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use mosh_core::friend::{MemberCode, Seen};
use mosh_core::friend_invite::{Pending, Via};
use mosh_core::friends::Friends;
use mosh_core::ids::PeerId;
use mosh_core::pass::DiscordId;
use mosh_core::wire::MAX_MEMBERS;
use mosh_engine::{FriendLink, Room, RoomTicket, Session};
use serde::Serialize;
use tauri::async_runtime::spawn;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::watch;

use super::view::{self, FriendSeen, FriendsView, face_key, name_of};
use super::{BoxFuture, Rail, World};
use crate::commands::{AppState, Res, current_session, err};

/// A join or a check for a card that is gone.
pub const NO_INVITE: &str = "That invite is no longer there.";
/// An invite that gets nobody in any more.
pub const DEAD_INVITE: &str = "That invite is no longer good. Ask for a new one.";
/// How long a join on a member's invite waits for the lobby, which opens again a moment after
/// this member leaves a room.
const LOBBY_WAIT: Duration = Duration::from_secs(12);

/// A friend the host can invite: they have AudioMosh open and are not in the room.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InvitableFriend {
    #[serde(flatten)]
    pub face: FriendSeen,
    /// The host of the room they are in, when that host is a friend who answered too.
    pub in_room: Option<String>,
    /// Their invite still stands.
    pub invited: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InviteFriendsView {
    pub friends: Vec<InvitableFriend>,
    pub full: bool,
}

/// An invite a friend's host sent to this lobby.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FriendInviteView {
    pub from: FriendSeen,
    pub count: u8,
    pub cap: u8,
    /// Wall clock.
    pub expires_ms: u64,
}

/// What each event last said, for a page that loads after it was said.
#[derive(Default)]
pub struct Said {
    invites: watch::Sender<Vec<FriendInviteView>>,
    invitable: watch::Sender<Option<InviteFriendsView>>,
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

    /// The invite that stands from the friend the page names `key`. It stays standing.
    pub fn invite(&self, key: &str) -> Option<Pending> {
        let standing = self.link()?.invites().borrow().clone();
        let from = self.friend(key, standing.iter().map(|p| p.from))?;
        standing.into_iter().find(|p| p.from == from)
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
    async fn lobby_fetch(&self, invite: &Pending) -> Option<Option<MemberCode>> {
        let fetched = async {
            loop {
                if let Some(open) = &self.0.state.lock().await.lobby {
                    return open.lobby.fetch_code(invite).await;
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
        Via::Member { .. } => rail
            .lobby_fetch(invite)
            .await
            .ok_or("Could not reach this friend. Try again in a moment.")?
            .and_then(RoomTicket::of_member_code),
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
    loaded: HashMap<DiscordId, String>,
    asked: HashSet<DiscordId>,
    loading: Option<(DiscordId, BoxFuture<Option<String>>)>,
}

impl Pictures {
    /// Starts on the next of `shown` with a picture not asked for, unless one is loading.
    fn load_next(
        &mut self,
        mut shown: impl Iterator<Item = DiscordId>,
        friends: &Friends,
        world: &dyn World,
    ) {
        if self.loading.is_some() {
            return;
        }
        let next = shown.find(|id| {
            !self.asked.contains(id) && friends.get(*id).is_some_and(|f| f.avatar.is_some())
        });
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

/// What a room's host can invite: the friends who answered and have no device among `members`.
pub(super) fn invitable(
    members: &[PeerId],
    invited: &[DiscordId],
    seen: &[Seen],
    friends: &Friends,
    pictures: &HashMap<DiscordId, String>,
) -> InviteFriendsView {
    // A friend is in the room when any device of theirs is.
    let here: HashSet<DiscordId> = seen
        .iter()
        .filter(|s| members.contains(&s.device))
        .map(|s| s.discord)
        .collect();
    let others: Vec<Seen> = seen
        .iter()
        .filter(|s| !here.contains(&s.discord))
        .copied()
        .collect();
    let invited: HashSet<String> = invited.iter().map(|&id| face_key(id)).collect();
    let (rooms, open) = match view::view(&others, friends, pictures) {
        FriendsView::Friends { rooms, open } => (rooms, open),
        FriendsView::Off => Default::default(),
    };
    let elsewhere = rooms.into_iter().flat_map(|room| {
        let host = room.host_name;
        room.friends
            .into_iter()
            .map(move |face| (face, host.clone()))
    });
    let mut list: Vec<InvitableFriend> = open
        .into_iter()
        .map(|face| (face, None))
        .chain(elsewhere)
        .map(|(face, in_room)| InvitableFriend {
            invited: invited.contains(&face.key),
            face,
            in_room,
        })
        .collect();
    // By name alone, so a row does not move as its friend comes and goes from rooms.
    list.sort_by_cached_key(|f| (f.face.name.to_lowercase(), f.face.key.clone()));
    InviteFriendsView {
        friends: list,
        full: members.len() >= MAX_MEMBERS,
    }
}

/// The cards for `pending`, each with the wall-clock time `ends_ms` gives it. A sender who is not
/// on the list has none.
pub(super) fn cards(
    pending: &[Pending],
    friends: &Friends,
    pictures: &HashMap<DiscordId, String>,
    ends_ms: impl Fn(&Pending) -> Option<u64>,
) -> Vec<FriendInviteView> {
    pending
        .iter()
        .filter_map(|p| {
            let friend = friends.get(p.from)?;
            Some(FriendInviteView {
                from: FriendSeen {
                    key: face_key(p.from),
                    name: name_of(Some(friend)),
                    handle: String::new(),
                    picture: pictures.get(&p.from).cloned(),
                },
                count: p.invite.headcount,
                cap: p.invite.capacity,
                expires_ms: ends_ms(p)?,
            })
        })
        .collect()
}

/// Says the lobby's cards, and again at each change: the invites of the link held now, and none
/// without one.
pub(super) async fn follow_invites(rail: Rail, mut say: impl FnMut(&Vec<FriendInviteView>)) {
    let mut links = rail.links();
    let mut friends = rail.0.friends.subscribe();
    let mut pending = links.borrow_and_update().as_ref().map(FriendLink::invites);
    let mut pictures = Pictures::default();
    // Each invite's end on the wall clock, fixed when first seen, so a card's time stays put.
    let mut ends: HashMap<(DiscordId, u64), u64> = HashMap::new();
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
        let now = {
            let friends = friends.borrow_and_update();
            let senders = standing.iter().map(|p| p.from);
            pictures.load_next(senders, &friends, &*rail.0.world);
            cards(&standing, &friends, &pictures.loaded, |p| {
                ends.get(&(p.from, p.expires_at_ms)).copied()
            })
        };
        if said.as_ref() != Some(&now) {
            say(&now);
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
            () = news(&mut pending) => {}
            () = pictures.arrives() => {}
        }
    }
}

/// Says who the host of `room` can invite, at once and at each change: `None` while this member
/// does not host or holds no link.
pub(super) async fn follow_invitable(
    room: &Room,
    rail: &Rail,
    mut say: impl FnMut(&Option<InviteFriendsView>),
) {
    let mut gate = room.gate_watch();
    let mut state = room.state();
    let mut links = rail.links();
    let mut friends = rail.0.friends.subscribe();
    // The friends who answer this room, asked once this member hosts with a link.
    let mut seen = None;
    let mut pictures = Pictures::default();
    let mut said = None;
    loop {
        let gate_now = gate.borrow_and_update().clone();
        let linked = {
            let link = links.borrow_and_update();
            if link.has_changed() {
                // The old link's watch ends with it. The new link asks afresh.
                seen = None;
                pictures = Pictures::default();
            }
            link.is_some()
        };
        let hosting = gate_now.hosting && room.is_host();
        if !hosting {
            // A member that handed the room off has nobody to invite.
            room.stop_asking_friends();
            seen = None;
        }
        if hosting && linked && seen.is_none() {
            seen = room.friends_seen();
        }
        let now = seen.as_mut().filter(|_| hosting && linked).map(|seen| {
            let seen = seen.borrow_and_update();
            let members: Vec<PeerId> = state
                .borrow_and_update()
                .members
                .values()
                .map(|m| m.peer)
                .collect();
            let friends = friends.borrow_and_update();
            let answered = seen.iter().map(|s| s.discord);
            pictures.load_next(answered, &friends, &*rail.0.world);
            let invited = &gate_now.invited;
            invitable(&members, invited, &seen, &friends, &pictures.loaded)
        });
        if said.as_ref() != Some(&now) {
            say(&now);
            said = Some(now);
        }
        tokio::select! {
            changed = gate.changed() => if changed.is_err() { return },
            changed = state.changed() => if changed.is_err() { return },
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
        }
    }
}

impl Said {
    /// What `friends://invitable` last said.
    pub(super) fn invitable(&self) -> Option<InviteFriendsView> {
        self.invitable.borrow().clone()
    }
}

/// Follows who the host of `room` can invite into `said`, and tells each change. The last view
/// goes with the follow, however it ends, so no later room's page reads its names and pictures.
pub(super) async fn keep_invitable(
    room: &Room,
    rail: &Rail,
    said: &Said,
    mut tell: impl FnMut(&Option<InviteFriendsView>),
) {
    struct Forget<'a>(&'a Said);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            self.0.invitable.send_replace(None);
        }
    }
    let _forget = Forget(said);
    follow_invitable(room, rail, |view| {
        said.invitable.send_replace(view.clone());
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
    spawn(follow_invites(rail, move |cards| {
        app.state::<Said>().invites.send_replace(cards.clone());
        let _ = app.emit("friends://invites", cards);
    }));
}

/// What feeds `friends://invitable` while this member is in the room of `session`.
pub async fn follow_room(app: AppHandle, session: Arc<Session>) {
    let rail = app.state::<Rail>().inner().clone();
    let said = app.state::<Said>();
    keep_invitable(session.room(), &rail, &said, |view| {
        let _ = app.emit("friends://invitable", view);
    })
    .await;
}

/// Invites the friend the page names `key` into `room`.
pub(super) async fn send_invite(rail: &Rail, room: &Room, key: &str) -> Res<()> {
    if !room.is_host() {
        return Err("only the host can do that".into());
    }
    let seen = room
        .friends_seen()
        .ok_or("sign in with Discord to invite a friend")?;
    let answered: Vec<DiscordId> = seen.borrow().iter().map(|s| s.discord).collect();
    let friend = rail
        .friend(key, answered)
        .ok_or("could not reach this friend")?;
    room.invite_friend(friend).await.map_err(err)
}

#[tauri::command]
pub async fn invite_friend(
    state: State<'_, AppState>,
    rail: State<'_, Rail>,
    id: String,
) -> Res<()> {
    let session = current_session(&state).await?;
    send_invite(&rail, session.room(), &id).await
}

#[tauri::command]
pub fn dismiss_friend_invite(rail: State<'_, Rail>, id: String) {
    rail.dismiss_invite(&id);
}

#[tauri::command]
pub fn friend_invites(said: State<'_, Said>) -> Vec<FriendInviteView> {
    said.invites.borrow().clone()
}

#[tauri::command]
pub fn invitable_friends(said: State<'_, Said>) -> Option<InviteFriendsView> {
    said.invitable()
}
