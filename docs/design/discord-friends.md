# Discord sign-in and friends

Status: draft for the owner, 2026-12-27. Nothing is built. "Decisions for the owner" lists what must be settled first. Facts about Discord were read from its developer docs on 2026-12-27 unless marked otherwise.

## The problem

Friends are annoyed that they keep asking for permission to join. Traced in the code at `8d6f053`, a friend the host has already admitted is stopped again in these cases:

| What the friend does | What happens | Why |
|---|---|---|
| Wants to join a room and has no fresh link | Cannot join at all | Every join needs a live link. Links last 60 minutes by default and die with the room (`invites.md`: "a known friend cannot drop in on a room uninvited"). |
| Uses Discord's Ask to Join | Asks in Discord, then knocks, then waits for Admit | The Discord invite is always-ask, because Discord may offer it to anyone in a shared server (`presence/offer.rs`). |
| Joins from a second computer, or after losing the app's config folder | Knocks again | The host remembers a device key (`known.json`), not a person. |
| Joins a room that another friend hosts | Knocks again | Each host keeps its own list of devices. |
| Presses Rejoin on a recent room after its link ended | Told to ask for a new link | Same rule as the first row. |

A known device with a live ordinary link already walks in. So the pain is the link and the device, not the Admit button.

The owner asked for three things: be recognized by a Discord login, let friends join when there is space, and show friends who are in a room you could join.

## Goals and non-goals

Goals:

1. A friend signs in with Discord once. Hosts then recognize the person, on any device.
2. A host can let friends walk in when there is space, with no link and no knock.
3. The lobby shows which friends are in a room you may join, with a Join button.
4. The host stays the only judge of who gets in. Audio stays peer to peer.
5. Everything works as today for anyone who does not sign in.

Non-goals: a public room directory, rooms in shared servers (later), accounts of our own, the web listener and a Discord Activity.

## Discord's limits

- **Sign-in is easy.** Discord supports sign-in for desktop apps with no client secret (PKCE, public client, loopback redirect, documented 2026-12-22). The `identify` scope returns the user's id, username, display name and avatar. Pure Rust, no SDK.
- **The Discord friends list needs Discord's Social SDK.** The only route is the `relationships.read` scope, which belongs to the SDK. The owner enabled the SDK for the AudioMosh application on 2026-12-27; access was immediate. The SDK is a closed binary with a C interface, and its Linux build is marked experimental.
- **Friends' presence in our app also comes only from that SDK.**
- **The local Discord socket gives a user id with no sign-in, but any local program can fake it.** It is fine for display, never for letting someone in.

### What Discord's terms say

Read on 2026-12-27: the Social SDK Terms (effective 2025-03-17) and the Developer Policy (effective 2024-07-08). The Developer Terms of Service were not read. This is a reading, not legal advice.

| Question | What the text says |
|---|---|
| Games only? | No such rule. The terms speak of "your Application" throughout. "Game" appears only in feature names. |
| May the binary ship in our releases? | Yes: a licence "to distribute the Discord Social SDK as integrated into your Application". |
| May the binary sit in the public repo? | No: we may not "copy, reproduce, redistribute" it, and the licence cannot be passed on. Each contributor needs their own access. |
| Can Discord take it away? | Yes, "for any reason and for any period of time, without notice". We must then stop using it and delete stored Discord data. |
| May we build something that competes with Discord? | No: not "any product, service or technology that could, directly or indirectly, compete with the Discord Social SDK or other Discord services". AudioMosh sits beside Discord voice, but Discord shares screen audio too. The owner should judge this. |
| Friend data | Do not use it "to profile Discord users... or their relationships with other users". Data about friends who have not linked AudioMosh may be used only to run the feature. This favors keeping friends on each user's computer and nothing on a server. |
| Tokens | "Under no circumstances may you... request or attempt to obtain login credentials... passwords or account access or login tokens." A peer must never hand its Discord token to a host. Our own service receiving the token Discord issued to our own app is the usual pattern, but the owner should weigh this line. |
| Other duties | Users must be 13 or older. Users need a way to report problems. Discord may review the integration and require changes. The owner indemnifies Discord and accepts arbitration. |

The design below works without the SDK. With the SDK, Discord's own friends list and presence replace "Add friend" and Part 3. A Linux spike decides between them (see "Implementation plan").

Without the SDK, "friends" is AudioMosh's own list, keyed by Discord id, and built from the people you actually mosh with.

## The design in one picture

```mermaid
sequenceDiagram
  participant F as Friend's app
  participant D as Discord
  participant A as api.audiomosh.party
  participant H as Host's app
  F->>D: Sign in (browser, PKCE)
  D-->>F: access token
  F->>A: token + proof of my device key
  A->>D: who is this token, and for which app?
  A-->>F: signed pass: Discord id + device key, 7 days
  F->>H: join with the pass (no link needed)
  H->>H: check signature, friend list, space
  H-->>F: Welcome
```

Three parts: a signed pass that ties a Discord account to a device key, a friends list in each app, and a small peer-to-peer presence check.

## Part 1: the pass

A peer can claim any Discord id, so someone must vouch for it. A host cannot check a guest's Discord token itself without the guest handing over the token. That needs a service.

`api.audiomosh.party` is one small Cloudflare Worker with two jobs:

1. Take a Discord access token and a fresh signature made with the app's device key.
2. Ask Discord who the token belongs to and which app it was issued for. Refuse a token issued for any other app. Return a pass: `{ discord id, device key, expiry }`, signed with the service's key.

The app pins the service's public key. A host checks a pass offline, in `mosh-core`, with `now_ms` as an argument.

Properties:

- **The service stores nothing.** No database, no list of users, no social graph, no rooms. It cannot see who joins whom.
- **A pass works for one device key only**, so a stolen pass is useless without that device's key file.
- **A pass lasts 7 days** and the app renews it quietly with Discord's refresh token.
- **If the service is down**, people already holding a pass are unaffected for up to 7 days, and everything that works today still works.

The Discord name and avatar never come from the peer. The host's app reads them from the pass, or shows the peer's chosen name beside a "verified" mark; see "Decisions".

## Part 2: friends

Each app keeps `friends.json`, a new file, so `known.json` and older builds are untouched. An entry is a Discord id, the last name and avatar seen, and the device keys seen for that person.

How someone becomes a friend:

- You click **Admit** on a signed-in person. The app remembers the person, not the device.
- You click **Add friend** on a signed-in member of a room you are in.

Friendship here is one-way trust: "this person may walk into rooms I host". It needs no approval from the other side, like the known-devices list today.

What changes at the gate (`Gate::enter`), for a guest with a valid pass whose Discord id is on the host's list:

| Today | With friends |
|---|---|
| Needs a live link | Needs no link, when the host's setting **Friends can walk in** is on |
| Known only on one device | Known on every device they sign in on |
| Discord Ask to Join always knocks | A friend skips the knock; anyone else still knocks |
| Full room: learns it after Admit | Refused at once with "the room is full" |

Kick still wins: a kicked friend knocks, as a kicked device does today. **Friends can walk in** is a host setting, on by default once the host has signed in (see "Decisions").

A friend can dial a host with no link because the host's address is the host's device key, which the friend's app has kept since their last room together. That is how the Discord join secret already works: it carries the host's id and no addresses.

## Part 3: friends in rooms

No server holds presence. While the lobby is open, the app asks each friend's device directly, over a tiny protocol of its own: "are you in a room, and may I join?"

- The friend's app answers only for askers on its own friends list, with a valid pass. Everyone else gets no answer, so a stranger cannot track anyone.
- The answer carries the room's host, the headcount and whether the asker may walk in. If the friend is a guest in someone else's room, the answer names that host, and the asker may join only if that host counts the asker as a friend.
- An app that is closed does not answer. The friend then shows as offline.

The lobby then lists friends: "Bix · hosting · 3 of 16 · **Join**", "Cleo · in Bix's room", "Dot · offline".

Cost: one short hello per friend each minute or so while the lobby is open. For 20 friends that is small. It goes through the relays only for the hello, as every connection does.

## What it costs us

- **The "no central server" rule ends.** `ARCHITECTURE.md` and `invites.md` both state it. The service is small and stores nothing, but it exists, it can be down, and its key is worth stealing. Whoever holds the key can forge a pass for any Discord id and walk into rooms whose hosts allow friends.
- **A new wire version** (`audiomosh/32`) to carry the pass in `Hello`, and one new small protocol for presence.
- **A new trusted deploy path.** The Worker must be built and deployed from `main` by a pinned workflow, as the invite page is.
- **Discord sign-in in the app**, which `docs/discord.md` rules out today ("no secret, no OAuth, no redirect URL"). It still needs no secret.

Limiting the damage of a stolen service key: a host's app also remembers which device keys it has seen for each friend. A friend on a device the host has never seen still gets in, but the host sees "Bix joined from a new device". An owner who wants more can make a new device knock once (see "Decisions").

## The Social SDK path

Not rejected, but no longer the first choice. The spike (`prototypes/discord-sdk-spike/`) loads the SDK from Rust on Linux and reaches Discord's sign-in. Its consent screen asks every user to let AudioMosh "manage your Discord friends list and blocked users", among six permissions that come as one bundle. Plain sign-in asks only for profile information. The SDK also sends its own usage analytics to Discord. The spike also found a path with no SDK: the scopes `identify relationships.read` show a two-line consent screen and let the app read the friends list over Discord's HTTP API (ids, names, avatars; no online status). That is now the first choice for a Discord friends list, and the SDK is not needed for it. Who is in a room still comes from AudioMosh's own peer-to-peer probe, since the list carries no presence. Open risk: Discord documents `relationships.read` as needing approval, and it has been tested with the owner's account only. It gives the real Discord friends list and presence. It costs a closed binary that cannot live in the repo, so CI and releases fetch it from a private place, the feature sits behind a build switch that is off by default, and Linux support is experimental. Whether it can prove a joiner's Discord identity to a host, which would replace the pass service, is not known.

## Alternatives rejected

| Option | Why not |
|---|---|
| A server that holds friends, presence and room addresses | Simpler presence, and it works while a friend's app is closed. But it stores who knows whom and who is online, which is the data Discord's policy and our own privacy stance care most about. |
| Trust the Discord id from the local Discord socket | Any local program can fake it. |
| Longer-lived or permanent invite links | Removes the "no live link" pain with no sign-in, and is worth doing anyway as a small first step. It does not give identity, friends or presence. |

## The domain

`audiomosh.party` is active on Cloudflare's free plan, with no Workers, Pages or tunnels yet (read 2026-12-27; its DNS records were not read).

| Address | Serves | When |
|---|---|---|
| `audiomosh.party` | Landing page, `/join/`, the web listener | After the app accepts invite links from it |
| `api.audiomosh.party` | The pass service | With step 2 below. Attached as the Worker's custom domain, so the record exists only while the Worker does. |
| `relay.audiomosh.party` | Reserved, not created | Only if we run a relay |
| anything else | Nothing | Previews and Storybook stay off the domain |

Zone settings to change before anything is served: Always Use HTTPS on (off today), minimum TLS 1.2 (1.0 today), SSL mode Full (strict) (Full today), DNSSEC on (off today), and two records that say the domain sends no mail. HSTS waits until the site is live.

## Implementation plan

Each step is one PR and is useful alone.

0. **Spike the Social SDK on Linux**, outside the app: load it from Rust, sign in, read a friends list and presence. Needs the SDK download from the owner. Its result picks the source of the friends list for steps 5 and 6.
1. **Accept `audiomosh.party` invite links** beside the GitHub address (`ticket.rs`). Must ship a release before any link uses the domain.
2. **The pass service**: a Worker in `services/api/`, its tests, the pinned deploy workflow, `api.audiomosh.party`.
3. **Sign in with Discord** in Settings: PKCE, loopback redirect, the pass stored beside `identity.key`. Shows your Discord name and avatar. No behavior change yet.
4. **`audiomosh/32`**: the pass in `Hello`, checked in `mosh-core`. The host sees a verified mark on signed-in members. Admit remembers the person (`friends.json`).
5. **Friends can walk in**: the gate change, the setting, Add friend, the full-room refusal, and friends skipping the knock on Ask to Join.
6. **Friends in rooms**: the presence protocol and the lobby's list.

Steps 3 and 4 need the verify skill's journeys and a second signed-in account to prove. Step 2 can be proven with tests and a staging Worker.

## Decided by the owner (2026-12-27)

- **Which friends list.** Discord's own, read over HTTP with the scopes `identify relationships.read`. No SDK for sign-in or the list.
- **Live status is a separate opt-in.** A box in Settings, Discord asks for the SDK's larger bundle and adds friends' Discord status. The friends list works with or without it.
- **Who is listed.** Only friends who have AudioMosh open or are in a room. Friends who are only on Discord are not shown.
- **Friends can walk in** is on by default.
- **Join replaces Ask to Join** on the Discord profile.
- **Discord profile pictures** are shown. The app's CSP is `img-src 'self' data:`, so Rust fetches the picture from Discord's CDN and hands the app the bytes; the CSP stays as it is.
- **The host can invite a friend** from the room's invite panel. The invite goes from one AudioMosh to the other over the same friend link as the lobby list, with no Discord permission. An invited friend does not knock.

The mock of all of this is in Storybook under `Mocks/Discord` (PR #277).

## Decisions for the owner

1. **A service of our own.** Accept that `api.audiomosh.party` ends "no central server", given that it stores nothing?
2. **Discord's terms.** The no-SDK path drops the Social SDK Terms. The Developer Terms of Service and Developer Policy still apply and the first is unread. `relationships.read` is documented as needing Discord's approval and has been tested with the owner's account only: a friend should try a sign-in before this is built on.
3. **Who sees a member's Discord identity?** The host only, or the whole room (a verified mark and Discord picture on each member)? Recommended: the whole room sees the mark; the Discord id itself stays with the host.
4. **A friend on a new device:** walk in with a notice, or knock once? Recommended: walk in with a notice.
5. **Presence with no server** means a friend shows only while their app is open. This now matches what the list shows by choice.
