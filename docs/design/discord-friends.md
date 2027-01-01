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

Non-goals: a public room directory, rooms in shared servers (later), accounts of our own and a Discord Activity. The web listener was a non-goal at first; "Sign in on the invite page" adds it.

## Discord's limits

- **Sign-in is easy.** Discord supports sign-in for desktop apps with no client secret (PKCE, public client, loopback redirect, documented 2026-12-22). The `identify` scope returns the user's id, username, display name and avatar. Pure Rust, no SDK.
- **The Discord friends list reads over plain HTTP.** The scope `relationships.read` shows a two-line consent screen and returns each friend's id, name and picture. Tested on 2026-12-27 with the owner's account; Discord documents the scope as needing approval. It carries no online status.
- **Friends' Discord status and activity come only from the Social SDK**, a closed binary whose consent screen asks for six permissions as one bundle. Discord rejects the presence and activity scopes outside it.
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

The design below uses no SDK, so the Social SDK Terms bind only the later live-status opt-in. The Developer Policy rows on friend data and tokens apply to it as it stands.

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

- **The service stores nothing.** No database, no list of users, no social graph, no rooms. It cannot see who joins whom. (Since `friend-directory.md` it keeps one thing: a listed device's key, sealed, under keyed hashes. Still no social graph or rooms.)
- **A pass works for one device key only**, so a stolen pass is useless without that device's key file.
- **A pass lasts 7 days** and the app renews it quietly with Discord's refresh token.
- **If the service is down**, people already holding a pass are unaffected for up to 7 days, and everything that works today still works.

The Discord name and avatar never come from the peer. The host's app reads them from the pass, or shows the peer's chosen name beside a "verified" mark. The room sees the mark; the Discord id stays with the host.

## Part 2: friends

A friend is a Discord friend. At sign-in the app asks for the scopes `identify relationships.read` and reads the friends list from Discord's HTTP API (`GET /users/@me/relationships`, entries of type 1). It reads the list again when the lobby opens, at most once every few minutes. Discord friendship is mutual, so both sides agreed to it.

Each app keeps `friends.json`, a new file, so `known.json` and older builds are untouched. An entry is a Discord id, the last name and picture seen, and the device keys seen for that person. It caches Discord's list, so the gate works while Discord is unreachable.

If Discord gives no list (the user declined that permission, or Discord withdraws it), sign-in still works with `identify` alone. Friends are then the people you add yourself: **Admit** on a signed-in person, or **Add friend** on a signed-in member of a room you are in. That list is one-way trust, like the known-devices list today.

What changes at the gate (`Gate::enter`), for a guest with a valid pass whose Discord id is on the host's list:

| Today | With friends |
|---|---|
| Needs a live link | Needs no link, when the host's setting **Friends can walk in** is on |
| Known only on one device | Known on every device they sign in on |
| Discord Ask to Join always knocks | A friend skips the knock; anyone else still knocks |
| Full room: learns it after Admit | Refused at once with "the room is full" |

Kick still wins: a kicked friend knocks, as a kicked device does today. **Friends can walk in** is a host setting, on by default once the host has signed in.

A friend can dial a host with no link because the host's address is the host's device key, which the friend's app has kept since their last room together. That is how the Discord join secret already works: it carries the host's id and no addresses.

## Part 3: friends in rooms

No server holds presence. While the lobby is open, the app asks each friend's device directly, over a tiny protocol of its own: "are you in a room, and may I join?"

- The friend's app answers only for askers on its own friends list, with a valid pass. Everyone else gets no answer, so a stranger cannot track anyone.
- The answer carries the room's host, the headcount and whether the asker may walk in. If the friend is a guest in someone else's room, the answer names that host, and the asker may join only if that host counts the asker as a friend.
- An app that is closed does not answer. The friend then shows as offline.

The lobby lists only the friends who answered: those in a room, with Join when there is space, and those with AudioMosh open. A friend whose app is closed is not shown. The list is a slim rail at the window's edge (Storybook, `Mocks/Discord/Lobby friends`).

The same link carries an invite. A host picks a friend who has AudioMosh open in the room's invite panel; the friend's lobby shows "Bix invited you to their room" with Join. An invited friend does not knock.

Cost: one connection held per friend who is here, and one short hello every 20 seconds per device that is away, while the lobby is open (**Cost** below). It goes through the relays only for the hello, as every connection does.

### Live status: the watch

Status: built in this PR, 2026-12-29.

**The problem.** The lobby asks each friend's device every 20 s (`POLL_EVERY`). A shipped answerer allows one ask every 15 s, so asking cannot get faster. A room that opens shows up to 20 s late and a friend who quits lingers up to 46 s. The owner wants the rail to follow reality within a couple of seconds.

**The idea.** A friend who asks stays connected. The answering app then tells it each change, and repeats what it last said every 3 s so silence means the friend is gone. This is the watch. It is a second protocol beside the ask, on its own ALPN, `audiomosh/34`.

**Why an ALPN and not a new kind on `audiomosh/33`.** A shipped answerer refuses an unknown kind in silence and counts it against the asker's limiter. The asker could not tell an old build from a refusal, and each probe would cost one of its 4 asks. With an ALPN, QUIC settles it in the handshake: the watcher dials offering `audiomosh/34` first and `audiomosh/33` second, as a room dial offers every room version (`net::connect`), and reads which one the answerer picked. An old answerer picks `/33` and gets a plain ask, as today. An old asker offers only `/33` and gets a plain answer, as today. Neither side needs a retry.

**Frames.** One bidirectional stream, frames as on the friend link (`u16` length, at most 256, a kind byte, one exact length per kind).

| Frame | From | Bytes | Layout |
|---|---|---|---|
| Watch | watcher, once | 143 | `4`, the watcher's pass |
| Answer | answerer, once, first | 144 or 179 | the friend link's Answer, unchanged |
| Now | answerer, repeated | 2 or 37 | `5`, then the room part of an Answer: `0`, or `1`, tag, headcount, capacity, walk in |

The watcher sends nothing after Watch. A second frame from it, or any other kind, closes the watch.

**The answerer.** Everything an ask must pass, a watch must pass, in the same order and with the same silence on failure: a pending slot, a per-device limiter, an answer slot, then `hear_ask`'s rule on the Watch frame (the pass verified against the connection's device key, the Discord id on the local friends list). Watches have a limiter of their own, with the ask's numbers (4, then one every 15 s), so a watcher that redials cannot spend the tokens its asks and invites need. Only then does it send the Answer. The answer slot and the 4 s deadline end there, as for an ask, so watches never hold the slots that asks from other friends need. The watch then lives in a table of its own:

- One watch per device, 4 per Discord id, 64 in all. A new watch from a device ends that device's old one. Past a cap the watcher still gets its Answer, and then the end of the stream, as after an ask: it has been answered as an ask is, and polls. The end of the stream right after the Answer is how the watcher tells this from a lost watch.
- Once a second the answerer works out what it would answer this watcher now (`room_now`, with the tag made for this watcher). If that differs from what it last sent, it sends a Now. A change reaches the watcher in at most 1 s, and a watcher gets at most one frame a second.
- If it has sent nothing for 3 s, it sends the same Now again. That is the heartbeat.
- Before every frame it checks again that the link lives and is not revoked, and that the watcher's Discord id is still on the friends list. If not, it closes with code 0 and no reason. Sign-out and unfriending end a watch within 1 s, or 3 s when the watcher has stopped reading, since a write may take its 2 s first. Between frames the watch holds the link weakly, so dropping the link still stops it.
- Each write has 2 s. A watcher that stops reading cannot stall the checks: its watch ends.
- A watch ends after 10 minutes, or when the watcher's pass runs out if that is sooner. It runs out by the rule that admitted it, 5 minutes of clock skew past its expiry. The watcher dials again and proves its pass again.

Every endpoint that lists `audiomosh/33` lists `audiomosh/34` ahead of it, since the accepting side's order picks. A member in a room serves watches on the room's endpoint, through `friend::sort`, as it answers asks. When the app moves from the lobby to a room, its lobby endpoint closes, so every watch closes and the watchers dial again.

**The watcher.** The lobby's round stays, every 20 s. For each device with no live watch it dials once per round, offering both ALPNs. The watches live outside the round: a new round or a new book ends only the watches of devices the book dropped.

- `/33` picked: ask, as today. The friend shows by the 20 s rules.
- `/34` picked: send Watch, check the Answer with `hear_answer`, then read Now frames. Each one replaces that friend's room at once, and withdraws an invite as an answer does.
- A watch is lost when no frame comes for 8 s (two heartbeats and a margin), on a bad frame, or when the connection closes. QUIC's own idle timeout is 8 s too, but it can stretch, so the rule is the app's. It is also lost once the friend's own pass runs out by the same rule, or after 10 minutes and 30 s, so an app that never ends a watch must still prove its pass again.
- After a loss the watcher keeps the friend's last status for 5 s and dials again after 0.3, 1, 2 and 4 s. This covers the move from the lobby to a room, where the old endpoint refuses dials for a moment while it closes. The first dial that gets an answer replaces the status. If none does, the friend drops and the device goes back to one dial per round: at once if this round has not dialed it yet, otherwise in the next. The four dials share the lost watch's place among the 64.
- Those quick dials are limited per device with the numbers the answerer counts watches by: 4 watches, then one every 15 s. A watch that the round began counts as one, so a burst has 3 quick losses. Past that a loss gets no quick dial, and a device whose watches keep ending is dialed once per round, so a peer cannot make this app dial fast. An earlier draft asked for a watch that had lived 30 s. A friend who opened AudioMosh and hosted a room within 30 s would then have left the rail for up to 20 s.
- The four dials overlap, but only one connection at a time sends its Watch. Two Watches from one device would end each other.
- The watcher reads at most 4 frames a second from one friend.
- At most 64 watches at once. Devices past that are asked each round, as today.
- A revoked link ends every watch it made.

So a room opening, closing, a head count or a walk-in change shows in about 1 s. A friend who moves from the lobby into a room shows the room about 1 s after the room's endpoint is up. A friend who quits drops in about 5 s. A friend whose machine vanishes drops in at most 13 s (8 s of silence, 5 s of grace). A friend who is knocking on a room is between endpoints and may drop until they are in.

**What does not change.** Nothing is answered or pushed without a pass verified against the connection's real device key and membership in the local friends list. A Now carries exactly what an Answer carries, to exactly the peers an Answer goes to. No frame names a host by anything but the per-asker tag. Nothing logs a pass, a Discord id, a tag or an address. No file format changes.

**What is new for an attacker.** A friend can hold one stream open per device, 4 per account and 64 in all, each costing the answerer one comparison a second and at most 37 bytes a second. A stranger gets what it gets today: a handshake, then silence. An unfriended or signed-out watcher keeps the stream for at most 1 s, or 3 s if it also stopped reading. A watcher learns of a change sooner than by asking, which is the point; it learns nothing an ask every 15 s would not show it.

**Cost.** For 20 friends with AudioMosh open: 20 idle QUIC connections out and up to 20 in, each with QUIC's own keep-alive every second and a 2-byte frame every 3 s. The 20 s round then dials only devices that are not watched, so asks drop to the devices that are away.

**Tests.** Two-peer engine tests on loopback: a room opening, closing, a guest joining and walk-in turning on each reach the watcher's `Seen` within 2 s; a closed lobby drops within 6 s; a friend who moves from a lobby to a room on a new endpoint shows the room within 3 s; unfriending and `revoke` end a watch; a stranger and a replayed pass get silence on `/34`; a second watch from one device ends the first; an answerer bound with `/33` alone (an old build) still shows by polling, and an asker that offers `/33` alone still gets its answer from a new build. Parsers for Watch and Now in `mosh_core::friend` with every wrong length refused.

## Sign in on the invite page

Status: design, 2026-12-28. Built in two PRs: the pass service answers the page (this section's "The service"), then the page signs in. It builds on the listen-only page of `web-listener.md`. On 2026-12-29 the page gained a friends list, which changed two choices made here: it now asks Discord for the list, and it offers sign-in with no invite in the link (`friend-directory.md`, "The web page").

The owner asked that a friend who only uses the invite page can still join friends easily. With this, a friend signs in with Discord once on the page. From then on the page sends a pass in its `Hello`, so a host who is their Discord friend lets them walk in with no knock, and the room shows the verified mark. The host's side does not change: it already checks a pass from any guest.

```mermaid
sequenceDiagram
  participant P as Invite page
  participant W as Sign-in window
  participant D as Discord
  participant A as api.audiomosh.party
  participant H as Host's app
  P->>W: open, with state and PKCE challenge
  W->>D: authorize (identify relationships.read)
  D-->>W: redirect to /join/discord/ with code and state
  W-->>P: code and state, same origin only
  P->>D: code and PKCE verifier
  D-->>P: access token
  P->>A: token + the page key's signature
  A-->>P: pass, 7 days
  P->>P: keep the pass
  P->>D: friends list
  P->>A: check in (friend-directory.md)
  P->>P: keep the listed friends, forget the token
  P->>H: Hello with the pass (audiomosh/32)
```

### What was tested first

Discord's token endpoint answers a page. On 2026-12-28, from a page at the origin `https://audiomosh.party` in Chromium 159, `POST https://discord.com/api/v10/oauth2/token` with a junk code returned `400 invalid_grant` and the page could read it. Discord sends `access-control-allow-origin` with the caller's origin on the preflight and on the answer. `GET /users/@me` answers a page the same way. So the page exchanges the code itself, as the app does. The service gets no token-exchange route and no client secret exists.

### The flow

- **A window of its own.** **Sign in with Discord** opens Discord's consent page in a new window. The invite page stays open, so the invite, the PKCE verifier and the `state` stay in its memory and nothing is written to storage for the round trip.
- **One redirect address.** Discord sends the window back to `https://audiomosh.party/join/discord/`, which the owner adds to the application's redirects. That page has one script. It takes `code` and `state` out of its address, removes them from the address bar, hands them to the invite page over a `BroadcastChannel`, and says the window can be closed. The invite page cuts the window's opener before Discord loads, so Discord's page has no handle on it, and a browser then refuses to close the window by script. A `BroadcastChannel` reaches only pages of the same origin.
- **Checks.** The invite page acts on a message only while it waits for one, and only if its `state` equals the one it made (32 random bytes). It sends Discord the verifier (32 random bytes, S256 challenge). A code is single use and is worth nothing without the verifier, which never leaves the invite page's memory.
- **Scope.** `identify relationships.read`, for the friends list of `friend-directory.md`. Discord may give `identify` alone, and then the page signs in with no list. The host still decides who is a friend.
- **The pass.** The page signs the pass request with its key (`audiomosh.web.identity`) using WebCrypto Ed25519, and posts it to `POST /v1/pass`. A browser without WebCrypto Ed25519 or `BroadcastChannel` cannot sign in, and the page says which it lacks.
- **The sign-in address is fixed.** The page offers sign-in only at `https://audiomosh.party`. The old GitHub Pages address shares its origin with the owner's other Pages sites, so it gets no redirect address and shows no button. The app still writes its links to that address, so the page there links the same invite to `https://audiomosh.party/join/?signin#<ticket>` (`?dev&signin#<ticket>` for AudioMosh Dev), with the ticket in the fragment.

Sign-in has to be found before the knock. `signin` in the query says that the visitor came from the old address. The page removes it from the address bar with the fragment, and puts sign-in first. The server learns that one word and no part of the invite. The mark is in the query and not in the fragment because GitHub Pages and Cloudflare deploy apart, so a new link can meet an older page. That page shows no invite unless the fragment is a ticket alone, and the app's join box (`parse_invite`) refuses such a link too. Both take any query before the `#`.

A visitor who knocks signed out is offered the sign-in on the waiting screen, with what signing in shares. When it succeeds, the page leaves that knock and joins again with the pass, in the `AudioContext` of the first press. **Leave** ends the offer and the rejoin from the press, before the connection has closed. `listen.js` is fetched at the press, so it can be newer than the page and its `signin.js`. Without their half of the sign-in it makes no offer and listens as before.

### What the page keeps

| What | Where | For how long |
|---|---|---|
| Discord access token | A variable, while it fetches the profile, the pass and the friends list | Seconds. Never stored. |
| `state`, PKCE verifier | Memory | Until the window answers or is closed |
| Pass, its expiry, Discord display name, avatar id, whether Discord gave the list | `localStorage` (`audiomosh.web.discord`) | Until sign out or the pass expires, 7 days at most |
| Names, Discord ids and device keys of friends the directory listed | `localStorage` (`audiomosh.web.friends`) | No longer than the record above |
| Page key | `localStorage`, as before | As before |

The pass is stored because it is useless without the page key, which is already there, and because the owner wants one sign-in to last. The token is not stored. A stored refresh token would renew the pass quietly, but it would turn one read of the page's storage into a way to mint passes for as long as Discord honors it. So the page renews by signing in again: when the pass has less than a day left, the signed-in line offers **Sign in again**, which runs the same flow. Discord's documentation says `prompt=none` would skip its consent screen for an account that already agreed. The page does not use it, because nobody has tried it there and a refusal would leave the friend with a button that never works.

**Sign out** deletes the pass, the profile and the friends from storage, and takes this browser's key out of the friend directory. The page does not revoke the token at Discord: Discord revokes an application's access for the whole account, which would sign the friend's desktop app out too. The token is in nobody's hands by then and ends by itself in 7 days.

### The service

`POST /v1/pass` answers a browser from exactly one origin, `https://audiomosh.party`, listed in the Worker's code. It answers that origin's preflight, and adds `access-control-allow-origin` for it to every answer the Worker gives, so the page can read a refusal. The zone's rate limit answers before the Worker and without that header, so a page that is over the limit sees only a failed request and says to try again in a minute. A request that names any other origin is refused before the body is read. A request with no `Origin`, which is the app, is treated as before. Every other check and the rate limit stay.

### What this costs

- **A web redirect address.** Until now the application's redirects were loopback only, because the service gives a pass to whoever brings a token of the application. Now a script that runs at `https://audiomosh.party` can run the sign-in for a visitor who already agreed, with no click, and take a pass for a key of its own. So everything served at that origin is part of the trusted base: the invite page, the listener and the callback page. The origin serves nothing else, its CSP allows scripts from itself only, and `site/stage.sh` lists every served file. That covers what the site's own workflow uploads, not who else can upload: see the next point.
- **Whoever can publish to the origin can take passes. The owner decides on this before the redirect address is added.** `CLOUDFLARE_API_TOKEN` is a repository secret with Pages: Edit on the whole account, and one token covers both the Storybook previews and `audiomosh-site` (`invites.md`, Residual risks the domain adds). A page published with it could, once the redirect address exists, run the sign-in for each visitor who already agreed and take a 7-day pass in their name. Until then such a page could only read the invites clicked while it was up. Since #298 no job that runs npm dependency code holds the token, so a bad package can no longer take it. What remains: anyone who can push a branch to the repository can write a workflow that reads a repository secret. Today only the owner can push. To close it, the site's deploy token lives in a GitHub environment that only `main` can read, which needs a Cloudflare account of its own for the site, because a Cloudflare token cannot be limited to one Pages project. The pass service's own token is already kept that way (`services/api/README.md`, step 3).
- **A pass and a key in one browser origin.** Whoever reads both joins as that Discord account for up to 7 days: a walk-in at friends' rooms. Only the pass's expiry ends a copy: the service keeps no list and cannot take a pass back. Sign out removes the page's own copy. The device notice ("joined from a new device") does not help here, since the copy uses the same key.
- **The CSP of `/join/` widens** by three hosts: `connect-src https://discord.com https://api.audiomosh.party` and `img-src https://cdn.discordapp.com` for the profile picture. The callback page keeps the narrow policy.
- **Discord sees the visit.** The profile picture loads from Discord's CDN each time the signed-in page opens, with no referrer.

A web guest stays listen only. The pass changes who gets in, not what the page can send.

### Not proven

Nobody has signed in a real Discord account on the page. The tests stand in for Discord, and run the service's own code with a test key. `docs/discord.md` has the hand check for the owner.

## What it costs us

- **The "no central server" rule ends.** `ARCHITECTURE.md` and `invites.md` both state it. The service is small and stores only the entries of `friend-directory.md`, but it exists, it can be down, and its key is worth stealing. Whoever holds the key can forge a pass for any Discord id and walk into rooms whose hosts allow friends.
- **A new wire version** (`audiomosh/32`) to carry the pass in `Hello`, and one new small protocol for presence.
- **A new trusted deploy path.** The Worker must be built and deployed from `main` by a pinned workflow, as the invite page is.
- **Discord sign-in in the app**, which `docs/discord.md` rules out today ("no secret, no OAuth, no redirect URL"). It still needs no secret.

Limiting the damage of a stolen service key: a host's app also remembers which device keys it has seen for each friend. A friend on a device the host has never seen still gets in, but the host sees "Bix joined from a new device".

## The Social SDK path

Not used for sign-in or the friends list. The spike (`prototypes/discord-sdk-spike/`) loads the SDK from Rust on Linux and reaches Discord's sign-in. Its consent screen asks for six permissions as one bundle, among them "manage your Discord friends list and blocked users", and the SDK sends its own usage analytics to Discord. The scopes `identify relationships.read` show a two-line consent screen and read the same friends list with no SDK.

What only the SDK gives is friends' Discord status and activity, and invites sent as Discord messages. That is a later, separate opt-in: a box in Settings, **Show friends' live status**, which asks for the larger bundle. It costs a closed binary that cannot live in the repo, so CI and releases would fetch it from a private place behind a build switch that is off by default, and Linux support is experimental. It has not been proven: nobody has approved the larger consent screen yet.

## Alternatives rejected

| Option | Why not |
|---|---|
| A server that holds friends, presence and room addresses (still rejected: `friend-directory.md` keeps keys only) | Simpler presence, and it works while a friend's app is closed. But it stores who knows whom and who is online, which is the data Discord's policy and our own privacy stance care most about. |
| Trust the Discord id from the local Discord socket | Any local program can fake it. |
| Longer-lived or permanent invite links | Removes the "no live link" pain with no sign-in, and is worth doing anyway as a small first step. It does not give identity, friends or presence. |

## The domain

`audiomosh.party` is active on Cloudflare's free plan.

| Address | Serves | When |
|---|---|---|
| `audiomosh.party` | Landing page, `/join/`, the web listener | After the app accepts invite links from it |
| `api.audiomosh.party` | The pass service | With step 2 below. Attached as the Worker's custom domain, so the record exists only while the Worker does. |
| `relay.audiomosh.party` | Reserved, not created | Only if we run a relay |
| `storybook.audiomosh.party` | The app's Storybook, behind Cloudflare Access sign-in | Live since 2026-12-27 |
| anything else | Nothing | |

Zone settings to change before anything is served: Always Use HTTPS on (off today), minimum TLS 1.2 (1.0 today), SSL mode Full (strict) (Full today), DNSSEC on (off today), and two records that say the domain sends no mail. HSTS waits until the site is live.

## Implementation plan

Each step is one PR and is useful alone.

1. **Accept `audiomosh.party` invite links** beside the GitHub address (`ticket.rs`). It was to ship in a release before any link used the domain; links moved first (`docs/design/invites.md`, "When links moved").
2. **The pass service**: a Worker in `services/api/`, its tests, the pinned deploy workflow, `api.audiomosh.party`.
3. **Sign in with Discord** in Settings: PKCE, loopback redirect, the pass stored beside `identity.key`, the friends list read into `friends.json`. Shows your Discord name and picture. No behavior change yet.
4. **`audiomosh/32`**: the pass in `Hello`, checked in `mosh-core`. The room sees a verified mark on signed-in members.
5. **Friends can walk in**: the gate change, the setting, the full-room refusal, the new-device notice, and Join in place of Ask to Join on the Discord profile.
6. **Friends in rooms**: the presence protocol and the lobby's rail.
7. **Invite a friend** from the room's invite panel, over the presence link.
8. **Live status**, the SDK opt-in. Only after a proof that the SDK returns it.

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
- **A service of our own.** `api.audiomosh.party` is accepted. It stored nothing until `friend-directory.md`. `ARCHITECTURE.md` changes its "no central server" line in the PR that adds the service.
- **Who sees a member's Discord identity.** The whole room sees a verified mark. The Discord id stays with the host.
- **A friend on a new device** walks in, and the host sees a notice.

## Open risks

- `relationships.read` is documented as needing Discord's approval. It works for the AudioMosh application today and has been tested with the owner's account only. A second person should try a sign-in before step 3 merges. If Discord withdraws it, the app falls back to `identify` and its own list (Part 2).
- Discord's Developer Terms of Service are unread. The Developer Policy was read on 2026-12-27.
- The friend-to-friend link of Part 3 is not built or tested. Steps 6 and 7 rest on it.
