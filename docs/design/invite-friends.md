# Invite friends: a modal in the room, for the host and for members

Status: built, 2027-01-01. The Storybook stories under `Screens/Room` ("Invite friends: …", "Invite prompt: …") and `Screens/Lobby` draw the modal and the prompt from mock data.

## The problem

The owner, 2027-01-01: "we don't have an 'invite friends' modal in the room for the host or even other participants online friends." Earlier: "is there a way that we can have a host invite people in his freinds list?", and on who is listed: "Should only be people with audiomosh open, or in rooms", "real profile pics from discord".

## What exists today

| Piece | Where | State |
|---|---|---|
| A host invites a Discord friend whose app is open | `mosh_core::friend` kind 3 on `audiomosh/33`, `mosh_core::friend_invite` (`Inbox`, `Invited`), `Room::invite_friend` | Built (#283). Host only: `invite_friend` refuses on a guest |
| The list of whom to invite | `Room::friends_seen`, `friends://invitable`, `InviteFriends.svelte` | Built (#295). A section at the top of **Invite links and settings**, which only the host can open. No search, no fold, nobody who is offline |
| The friend's side | `friends://invites`, `FriendInviteCard.svelte` | Built (#295). A card in the lobby only. The link's inbox takes an invite while the friend is in a room, but no screen there shows it |
| Rate limit | `Inbox`: one invite per friend, 3 in 10 minutes, 5 minutes each, 256 friends | Built |
| A per-friend mute | | Missing |
| A member invites | | Missing: a guest has no token to give, and never asks its friends who is open |
| The CLI | `mosh friends` sits in the lobby with a pass it signs itself, and `--friend` on a room | It lists who answers. It sends no invite and shows none. `mosh-engine/tests/friends.rs` covers the host's invite between real endpoints |
| Storybook | `Screens/Room` "Invite friends" stories, `fixtures/friendInvites.ts` | The host's section and the lobby card |

So a host can already invite, but the door to it is the third item of a menu behind a chevron, under the title "Invite links". A member has nothing.

## Goals and non-goals

Goals:

1. One button in the room's header, **Invite friends**, for the host and for every member. It opens a modal that lists their own Discord friends: those with AudioMosh open first, with what room they are in, then everyone else with **Copy link**.
2. A member's invite gets its friend to the host's door and no further. The friend knocks, unless they are the host's own Discord friend and the host's **Friends can walk in** is on, when they walk in. This is the rule of Join on a member's Discord profile (`invites.md`, decision 10).
3. The friend sees a prompt wherever they are in the app, in the lobby or in another room, with Join and Not now. It takes no focus and touches no audio.
4. A friend can mute one friend's invites.
5. No server carries an invite. The friend directory never sees a token.

Non-goals:

- Inviting someone who is not a Discord friend, or a friend whose app is closed. They get a link, as today.
- Telling the host which member invited a knocker. The card names the link, "Member invite". See Later.
- A notification from the operating system. See Later.

## How a member's invite works

A guest cannot make an invite (`invites.md`, decision 1: no guest holds a value that mints invites). So the host makes one and hands it to its members, as it does for Join on their profiles. The member's friend fetches it from the member at the moment they press Join.

```mermaid
sequenceDiagram
  participant H as Host
  participant M as Member (Bix)
  participant F as Bix's friend (Nova)
  H->>M: MemberInvite(code) on the room link, audiomosh/36
  Note over M: Bix opens Invite friends and presses Invite on Nova
  M->>F: Invite from a member: pass, host tag, 3/16 (friend link, no secret)
  Note over F: prompt: "Bix invited you to a room · 3/16"
  F->>M: Fetch: pass (Nova pressed Join)
  M->>F: Code: pass, the host's key, the token
  F->>H: Hello with the token and Nova's pass
  alt Nova is the host's Discord friend and Friends can walk in is on
    H->>F: Welcome
  else
    H->>F: Knocking (the host sees a card: Nova, "Member invite")
  end
```

Why fetch at Join, and not put the code in the invite:

- The invite then holds no secret. A prompt that nobody answers leaves no token in anyone's inbox.
- The code rotates every 10 minutes and the old one is retired at once. An invite that carried a code could be dead seconds after it was sent. A fetch always gets the live one.
- The invite is void when the inviter leaves, with no extra rule: a member who is in no room has no code to give.

### The host's side

- A new setting, **Members' friends can ask to join** (`memberInvites` in `settings.json`, a new field, on by default). It does not need Discord presence, which is off by default, so it cannot ride on `discordJoinMembers`: an older member would put the code on its Discord profile when the host only meant it for invites. That is why the code gets a message of its own.
- While the setting is on and this member hosts, the app keeps one invite labelled `Member invite`, by the rules the Discord code already has (`presence/offer.rs`, `Offers`, run for both by `Kept`): approval on, `always_ask`, `shared_knocks`, 15 minutes, a fresh one every 10 minutes, the old one retired once the gate lists the fresh one, a fresh one at once after a kick or when the setting goes off and on. `shared_knocks` puts its knocks in the same 4 places the Discord knocks share, so member invites cannot fill the room's 12 places. The panel hides it as it hides `Discord`, and link settings refuse the label.
- The host sends it in `HostMsg::MemberInvite(Option<code>)`, the whole value, latest wins, after `Welcome` and on each change, to members that hold a seat and speak `audiomosh/36`. Not to one who only listens. It is `ProfileJoin`'s path with another name. The host shares only a code whose invite has approval and `always_ask`, and no command turns approval off on such an invite.
- **Turn off all links** revokes it, and the follower makes no new one until the setting is toggled, as for Discord.
- A host who invites a friend itself keeps the path it has (kind 3, `Invited`): that friend walks in.

### The member's side

- The guest task believes a code only when it parses and the key inside is the connection's own (`conn.remote_id()`), as for `ProfileJoin`. It keeps the key and the token, never the host's string. The code never shows in `Debug`.
- The room asks its friends who is open (`Room::friends_seen`) for any signed-in member while the modal is open, and for a minute after. A host's room asks all along.
- `Room::invite_friend` on a guest: refuses with no code ("The host has not let members invite friends"), in a full room, and for a friend already here. The app also refuses a friend whose app would show nothing of it. Otherwise it notes the friend in `Sent` (the Discord id, for 5 minutes, at most 64, the oldest pushed out) and sends the invite frame to each of the friend's devices.
- A fetch is answered only while all of these hold: the pass verifies against the connection's key, the account is on the member's friends list, and the member holds a code now. Anything else is the link's silent close. The member need not have invited the friend first (decided 2027-01-01, the owner: "people who can see you can join your room"): a friend who sees the member's room in their lobby can ask for the code too, which is what **Ask to join** on that row uses (#328's follow-up). `Sent` only draws the row's Invited chip. The link's per-device limiter (4, then one every 15 s) bounds fetches, and a fetch changes nothing on the member.
- Leaving the room, a lost host, or becoming the host drops `Sent` and the code.

### The friend link

Three kinds on `audiomosh/33`, each with one exact length, on a connection of its own as kind 3 is:

| Frame | Bytes | Layout | Reply |
|---|---|---|---|
| Invite from a member | 177 | `6`, the member's pass (142), the host's tag (32), headcount, capacity | none |
| Fetch | 143 | `7`, the friend's pass | Code, or a silent close |
| Code | 191 | `8`, the member's pass, the host's device key (32), the token (16) | |

The tag is `HostTag::of(host, receiver)`, as in an Answer. The prompt names the host only when the tag matches a friend of the receiver who also answers. No name or other text crosses the link, so there is nothing to sanitize.

`hear_member_invite` counts the frame as `hear_invite` does: the pass verifies against the connection's device key and the account is on the receiver's friends list, after the link's limiter has counted the connection. The inbox keeps one invite per friend, of either kind (`Pending::via`: `Host` or `Member { tag }`), so a friend's new invite replaces their old one and both kinds share the rate of 3 in 10 minutes.

The friend's app checks the Code the same way (`hear_code`: the pass against the key it dialed, the account the one that invited). It dials the host on `RoomTicket` of that key and token with no address, as a Discord join does.

A member's invite is withdrawn when the member's next answer or Now says no room, or a room with another tag. A host change therefore ends it.

### Which friends can take a member's invite

An app before this change reads kinds 6 to 8 as a bad frame and closes without a word. The sender could not tell that from a friend who was rate limited. So a build that reads them says so where the two apps already meet: the watch gets a second name, `audiomosh/37`. Its frames are those of `audiomosh/34`. An endpoint lists 37, then 34, then 33. A watcher offers all three and reads which one it got, so `Seen` gains `member_invites: bool`.

| The friend's app | A host's row | A member's row |
|---|---|---|
| Takes `audiomosh/37` | Invite | Invite |
| Older, or only asked (no watch) | Invite (kind 3; a build before #283 shows nothing) | "Needs an update" and Copy link |

The friend on the older build sees nothing, which is why the row says so and sends nothing. A friend this app could only ask, because its own 64 watches are taken, reads the same though their app may be new. That takes more than 64 friend devices online at once.

### The room protocol

`audiomosh/36`: `HostMsg::MemberInvite`, last in `HostMsg`. A host never sends it to a connection that speaks an older version, and an older host never sends it. `RoomState` does not change.

## The receiving side

- **Where.** `friends://invites` already reaches every page. The lobby keeps its cards. In a room the same card shows in the band under the header where knock cards show, under them.
- **What it says.** The friend's picture and name from this device's own list, then "invited you to their room · 3/16" for a host, "invited you to Ada's room · 3/16" for a member whose host is a friend who answers, and "invited you to a room · 3/16" otherwise. Under a member's invite for a host who is not a friend: "You may need to wait for the host to let you in."
- **Buttons.** **Join**, **Not now**, and a small menu with **Mute invites from Bix**.
- **Join from a room.** Joining leaves the room the friend is in, as **Leave** does (`check_friend_invite` asks first, then the page leaves). A member leaves at once. A host with others in the room gets one more press: "Join and hand your room to Bix?", or "Join and end your room for 2 others?" when nobody can take it over. Before the leave, the app checks that the invite still stands: for a member's invite it fetches the code, and for a host's it asks the host over the friend link. A dead invite then costs nothing. A knock the new host denies still leaves the friend in the lobby.
- **No focus, no sound.** The card is `role="status"`, which a screen reader reads when it is idle. Nothing moves focus to it, it opens no window and plays no sound, so audio keeps playing. The window asks for attention in the taskbar or dock, at most once every 30 seconds for invites, counted apart from knocks; that raises nothing.
- **Limits.** One invite per friend, 3 from one friend in 10 minutes, 5 minutes each (`Inbox`, unchanged). Each invite connection first passes the link's per-device limiter.
- **Mute.** `mutedInvites` in `friends.json` beside the friend, a new field. A muted friend's invite is still counted by the inbox and never shown, and muting drops the one that stands. The sender is not told: their row reads Invited either way. Settings, Discord, lists the muted friends with **Unmute** (`muted_invites` gives the page their faces, `unmute_friend_invites` takes a face key). Unfriending forgets the mute.
- **An invite ends** after 5 minutes, when its room closes, when the host changes, when the inviter leaves, and on Not now. A Join the room turns away says "That invite is no longer good."

## The modal

Opened by **Invite friends** in the header, for everyone. The host's chevron menu keeps **New link** and **Invite links and settings**, and that panel loses its friends section.

| Section | Rows | The row's button |
|---|---|---|
| (signed out) | "Sign in with Discord to see which friends have AudioMosh open." | Sign in with Discord |
| **Online** | Friends with AudioMosh open, by name. Under the name: "AudioMosh open", "In Miro's room", or "In a room" | Invite, then Invited. "Needs an update" for a member's friend on an older app |
| **Not online** | Every other friend on the list, by name | Copy link |

- **Search** at the top filters both sections by name and handle. Past 8 rows a section folds into "Show 12 more".
- **Copy link** copies the `audiomosh.party` link: the host's own link as the header's button makes it, and for a member the link of the member code. A member's link makes everyone knock, the host's own friend aside while **Friends can walk in** is on. The code in it is replaced every 10 minutes and the old one stops at once, so a member's link works for at most 10 minutes, and the toast says so. The footer has one **Copy link** for anyone who is not on the list.
- **A member whose host turned member invites off**, or whose host runs an older app, sees the list with every button off and "The host has not let members invite friends."
- **A full room**: "Room is full. You can invite a friend when someone leaves."
- **Keyboard and names.** A `<dialog>` opened with `showModal`, labelled by its title. Focus starts in the search box and Escape closes. Each button names its friend ("Invite Echo", "Copy a link for Pax"). The list is a `<ul>`, each section a labelled region, and the count of results is a polite live region.

## Security

| Question | Answer |
|---|---|
| Can a non-friend receive an invite? | The sender dials only devices of accounts on its own list. A device that is no friend's gets the sender's pass in the frame, as with kind 3 and an ask today (ARCHITECTURE.md, Security) |
| Can a non-friend send one? | No. The receiver needs a pass that verifies against the connection's key and names an account on its list. Otherwise a silent close |
| Can an invite be forged in a friend's name? | Only with that friend's pass and device key |
| Can an invite be replayed? | A recorded frame is useless on another connection: the pass names one device key and QUIC proves the connection's. The sender itself can resend, inside the rate |
| Can a fetch be forged or replayed? | Same rule. Any verified friend of the member may fetch while the host's setting is on, invited or not. It gets them to the host's door, where the gate decides |
| Can a member's invite skip the host's gate? | No. The member holds one token, and its invite is `always_ask`: every device knocks, a known one too. The host shares no code whose invite would skip the knock. Only the gate's friend rule lets someone walk in, while **Friends can walk in** is on or the host has invited them, and it reads the host's own list |
| What does the friend of a member learn? | The host's device key and a knock-only token that dies within 15 minutes, whenever they ask while the member is in the room. That is what Join on a member's profile gives anyone who can see it on Discord, here given only to the member's verified friends. The setting's help text says what that exposes: while it is on, a friend of anyone in the room can learn this device's key, and the key does not expire when the setting is turned off |
| Can a kicked member keep inviting? | A kick rotates the code at once and the kicked member is sent nothing (`Router::holds`), as for `ProfileJoin` |
| Can a member flood the host with knocks? | At most 4 knocks wait through all shared invites together, a denied device waits 10 minutes, and the host can turn the setting off |
| Does a server see anything? | No. The directory gives device keys, as before. Invite, fetch and code go between the two apps inside TLS |

Nothing logs a code, a token or a pass.

## Older builds

| Pair | What happens |
|---|---|
| New host, older member | The member is sent no `MemberInvite`. It has no modal |
| Older host, new member | No code arrives. The modal says the host has not let members invite |
| New member, older friend | The watch settles on 34 or 33. The row says "Needs an update", and `invite_friend` refuses |
| Older host or member, new friend | Kind 3 as today. The new prompt shows it |
| New build writes `memberInvites`, `mutedInvites`; v0.4.0 reads | Unknown fields, ignored |

## Later

- The knock card says which member invited. It needs the member to tell the host, so a message in `GuestMsg`.
- A system notification for an invite while the window is hidden.
- Invites to friends whose app is closed, as a Discord message (the Social SDK, `discord-friends.md`).

## Plan

One PR, in commits that each pass the three checks:

1. This document and the Storybook stories, on mock data.
2. `mosh-core`: the three frames, `Pending::via`, `Sent`, `HostMsg::MemberInvite` and `audiomosh/36`, `audiomosh/37`.
3. `mosh-engine`: the code's path host to member, `Room::invite_friend` on a guest, the fetch, the watch's second name. `mosh`: `--invite-friend` on `host` and `join`, and `mosh friends` prints and joins an invite.
4. `app/src-tauri`: the `Member invite` offer, the setting, the views, the mute.
5. The page: the header button, the modal, the prompt in the room.
