# Invite links: click to join, with expiry, revocation and host approval

Status: built. The core gate (P17, #47), the engine and wire change (P18, #55), the deep link and page (P19, #56) and the UI (P20, #57) landed as separate PRs, and Ask to Join through Discord (P25, #63) came after them. AudioMosh Dev, the second app this design names, became the one app's **Get dev builds** setting in P33 (#98).

## The problem

Today a host copies a `mosh1...` ticket and pastes it into Discord. A friend copies it back into the app's join box. The ticket is the host's iroh address plus a random 128-bit room secret. Three things are wrong with it:

- **It is not clickable.** Discord does not linkify custom schemes, and a 200-character base32 string has to be selected and pasted by hand.
- **Anyone who sees it can join** until the host closes the room. Discord keeps it in channel history, screenshots and streams show it, and a friend can forward it.
- **It cannot be revoked.** The only way to stop a leaked ticket is to close the room for everyone.

The owner asked for invites that are easier to open from Discord, and at least as safe as today.

## Goals and non-goals

Goals:

1. A click on a link in Discord, then **Open AudioMosh** on the page it opens, brings up the app with the join form filled in. The friend presses **Join**. A pasted link or a bare ticket also works.
2. A leaked link alone does not get a stranger into the room.
3. The host can make a link stop working, one link or all of them, without closing the room.
4. No central server carries a room or its audio. One small service of our own signs passes for people who sign in with Discord, and keeps each listed device's key, sealed, under keyed hashes with a date, for about a week (`friend-directory.md`). No analytics, trackers or third-party scripts.
5. Old tickets fail with a clear message.

Non-goals:

- **Persistent rooms.** A room still ends when its host leaves, and every invite dies with it. A link pinned in a channel for a weekly room is a later feature (see "Later").
- **Guests who invite.** Only the host makes invites. A guest can point a friend at a link already in the chat.
- **Hiding the host's address from friends.** A link still carries the host's iroh address (see "Shorter tickets").

## Who sees an invite

| Who | How | When | What it gets them today |
|---|---|---|---|
| The channel's members | Posted in a Discord channel or DM | While the room runs, and in history forever | Full membership until the room closes |
| People who join the server later, or scroll back | Channel history | Any later time | The same, if that room still runs |
| Viewers of a screenshot or a stream | The link on screen | While it is shown, and wherever the image goes | The same: a ticket can be read off an image |
| Whoever a friend forwards it to | Any chat | Any time | The same |
| Discord the company | Stores the message text | Forever | The same. Discord has the whole message, fragment included |
| Discord's link-preview crawler | Fetches the URL to build an embed | When posted | Nothing secret: an HTTP request never carries the fragment |
| GitHub Pages | Serves the invite page | When a friend clicks | The page path, the client IP and the time. Never the fragment |
| The friend's browser | History, sync, extensions | After the click | The full link, fragment included, unless the page strips it (see "The page") |
| Other local users on the friend's computer | On Linux, the command line of the AppImage's helper process, when a link launched the app | Until the app quits (see "Deep links on each OS") | The full deep link |
| Other apps of the same user | Any app can register `audiomosh://` and receive links | Any time | The full link. Malware running as the user owns the machine anyway |
| Whoever controls the invite page | `site/` in this repo, its Pages workflow, the `oneeyeturner` account name, a root Pages site on that account | Every click | Every token clicked while they control it, and the download links |
| A malicious web page | Opens `audiomosh://join/...` on its own | Any time the friend browses | Nothing. It can only fill the friend's join form with a room of its choosing |
| A network attacker or a relay | The QUIC connection | During the join | Nothing. The token travels inside TLS 1.3, end to end |
| A member of the room | Holds the link they used | During the room | Today: the room secret itself, the same power as the host's ticket |

Two facts shape the design. First, every channel above except the last four can be read by people the host never meant to invite, and most of them keep the link for longer than the room runs. Second, the room secret already dies with the room, because `Room::host` draws a new one each time. So the window that matters is the room's lifetime, which is usually one evening but can run all day.

## Mechanisms

| Mechanism | What it stops | What it does not stop | Friction |
|---|---|---|---|
| **Expiry** | A link read after it expires: late scrollers, old screenshots, a forward the next day | Anyone who uses it in time | A friend who arrives late asks for a new link. The host clicks once |
| **Revocation** | Further use of a link the host knows leaked | Use before the host notices | The host must notice. One click per link, or one for all |
| **Host approval (knock)** | A stranger with a live link: they wait until the host clicks Admit, and the host sees a name and device they do not know | An impostor who picks a friend's name when that friend is also new to the host | The host must be at the app when friends arrive |
| **One person only** | A second person using the same link, such as a forward | The first person, if that is the wrong one | The host makes one link per friend |
| **Admitted devices rejoin** | Nothing by itself. It keeps the others cheap: a friend the host let in, whose connection drops, gets back in without a live link or a knock | — | None |
| **Known devices skip the knock** | Nothing by itself. It keeps approval cheap: a friend the host admitted before, in any room, walks in through a live link | — | The host clicks Admit once per friend's device, ever |
| **Kicked and denied devices** | A kicked member rejoining at once through an open link. A denied device knocking again and again | The same person with a new key | None for friends |
| **Shorter tickets** (DNS discovery) | Nothing: the token is the secret, the address is not | — | Adds a dependency (see below) |

## Decisions

### 1. Each invite is a random token that only the host can check

An invite is a random 128-bit token. The host keeps a table of the invites it made: the token, the policy, the creation time, the uses so far, and whether it was revoked. A guest's `Hello` carries the token. The host compares it in constant time against every record in the table, every time, with no early exit.

The room secret goes away. No guest ever holds a value that mints invites.

Why a table of random tokens and not tokens derived from the room secret, such as an HMAC over an expiry time and an invite id:

- Revocation and use counts need state on the host anyway. Once the host keeps a record per invite, a MAC adds a key, a truncation length and a canonical encoding to get right, and buys nothing.
- A derived token would carry its expiry and policy in the link. A random token reveals nothing about itself to whoever reads it.
- A derived token's only advantage is that the host can check it without state, which matters when invites outlive the host's memory: persistent rooms that survive a restart. That is a non-goal. If persistent rooms arrive, the design below still holds, with the table saved to disk or replaced by HMAC tokens under a saved room key.
- `mosh-core` stays free of crypto dependencies. The engine draws the token with `rand`, and the core only compares bytes.

Today's guarantee is kept: an attacker must guess 128 random bits, and the comparison leaks no timing about the token's bytes.

The table is bounded: at most 32 live invites, and at most 64 records in all. A live invite is never evicted: with 32 live, making another fails, and the app says "32 links are live. Turn one off first." The invites made for Discord (they set `shared_knocks`, and the panel hides them) count apart, at most 4 live, so they never take a slot from the links the host makes. When the table is full, the oldest record that no longer admits anyone and has no guest waiting on it goes. A pruned token is unknown, so its holder gets the generic refusal instead of "expired" or "turned off". Nothing else depends on old records: a member, or a device the host vouched for, rejoins on its key alone, and a pruned record counts as a dead invite (decision 6).

### 2. Expiry

Every invite has an optional expiry. The UI offers 15 minutes, 1 hour (the default), 8 hours, and "when the room closes". The core accepts no expiry, or one from 1 minute to 7 days.

The host alone checks expiry, against its own clock, so a guest's clock never matters. The core takes `now_ms` as an argument. The engine passes Unix milliseconds from the system clock, so a laptop that sleeps still counts the time, and the UI can show "expires at 21:30" without conversion. The gate never lets its clock run backwards: it keeps the highest `now_ms` it has seen and uses that. A clock stepped back (an NTP correction, a manual change) cannot revive an expired invite. A clock stepped forward expires invites early, which fails safe.

One hour is the default because most friends join within minutes of a link being posted, a friend the host let in whose connection drops rejoins without a live link (decision 6), and the cost of a new link is one click.

### 3. Revocation

The host can revoke one invite, or all of them. A revoked invite admits no new person and drops every knock that came through it. Members already in the room stay. To remove someone, the host kicks them.

Revoking also forgets the devices that invite admitted and that are not in the room right now, so they cannot come back on their keys (decision 6). Without this, someone with a leaked open link could join and leave with many fresh keys while the link is live, and come back with each one after the host turned the link off. Turning off all links forgets every admitted device that is not in the room.

The app can also retire an invite (`Gate::retire`), which makes it expire now. Like any expiry, it admits no one new but keeps the devices the host vouched for and the knocks still waiting. The Discord Ask to Join follower retires the code it replaced, so a friend let in through an old code still gets back in on their key.

### 4. Host approval, on by default

An invite can require approval. A guest who arrives through such an invite does not join. The host answers its `Hello` with `Knocking`, and the guest waits. The host's UI shows a card: the guest's name, a short fingerprint of its device key, which link it used, and whether this device was kicked earlier in this room. The host clicks **Admit** or **Deny**, or **Turn off this link**, which revokes the invite and drops every knock from it.

Approval belongs to each invite, and the host keeps the policy, so it can change without a new link. It is on by default for new links. The host can turn it off for new links in the invite settings, and turn it on or off for any link already sent. Turning it on for a sent link also forgets the devices that link let in without approval and that are not in the room, so keys enrolled through a leaked open link must knock too. Turning it off leaves the knocks already waiting as cards: none is admitted until the host clicks Admit. Turning it back on for new links leaves links already sent as they are, and the panel marks every live link that lets anyone in. With approval on, a leaked link gets a stranger a knock, not a seat: the host sees a name it does not expect.

Limits:

- At most 12 knocks wait at once, and at most 4 through any one invite, so a link that leaked into a big channel cannot use up every slot. Invites that share knocks (`InvitePolicy::shared_knocks`, set by every Discord Ask to Join invite and every member invite) hold 4 together, and so do the host's Discord friends who ask with no invite. Those two hold 8 at most, so the links the host makes always have 4 places between them. Two of the host's links that leaked, with 4 knocks each, and 4 more through Discord fill all 12: then everyone else is refused, the host's friends and its other links included. One more is refused with `TooManyKnocks`, not admitted in place of the oldest, so a flood cannot push out a friend who already waits. The host's answer to a flood is to turn the link off, which drops all of its knocks at once. The host sees how many people were refused this way, as one line under the cards: "3 people tried to join, but too many others are waiting. Admit or deny someone, or turn off a link." It is a count alone, never a name or a device, because a refused guest is anyone with a link and a free key. It stops at "10 or more", changes at most once every 10 seconds, and goes away as soon as the host makes room, or after 2 minutes with no such guest (`Gate::crowded_out`).
- A knock waits at most 2 minutes. Then the guest gets `KnockTimeout`, and its app offers **Knock again**.
- One knock per device. A second knock from the same device replaces the first: the host closes the first connection and answers its task, and the new knock gets a new id, so an Admit aimed at the old card fails instead of letting the replacement in.
- A device the host denied cannot knock again for 10 minutes. It gets `NotAdmitted` at once. A troll who wants to keep knocking needs a new key each time, and each knock still needs a live link.
- A knock is checked in a fixed order: the token is known, the invite is live, the name is valid. Only `BadName` comes at once. `NameTaken` and `RoomFull` wait for the host's Admit, so a stranger with a leaked link learns nothing about who is in the room. Two knocks with the same name are both marked on their cards.
- A knock needs a live invite. An expired invite takes no new knocks. Knocks that arrived before the expiry stay until they are answered or time out.
- Knocks are host-only state. They are not part of `RoomState`, so a stranger's name never reaches the other members.

The card shows 64 bits of the device's key as four groups of hex (`3fa2 c1d0 9b7e 44a1`), enough that nobody can grind a key to match a friend's. Every rule that recognizes a device compares the full key, never the fingerprint. The guest's waiting screen shows the same code as "your device code", so the host can ask a friend in voice chat to read it out before clicking Admit. The host can label a link ("Ada's link") when it makes it, and the label is on the card, so a one-person link sent to one friend tells the host who should be knocking. A name is whatever the guest typed, and a label on a link posted in a channel says which link, not who holds it: the device code is the only thing on the card a stranger cannot choose.

Approval only stays on if it costs little, so:

- **Known devices.** The host's app remembers every device the host admitted by clicking Admit, in any room, in a file in its config folder (full keys only: a name proves nothing, and the card shows the name the device brings), at most 256, the oldest forgotten first. A known device that arrives through a live link with approval joins without knocking. It still needs a live link, so a known friend cannot drop in on a room uninvited. A kick forgets the device. The invite panel shows how many devices are known, with **Forget all**. Devices that joined through a link without approval are not remembered, because the host never looked at them.
- **Approval resets.** Each new room starts with approval on for new links, even if the host turned it off in the last room. While any live link lets anyone in, the invite panel says so and names those links.
- **Attention.** A knock flashes the window in the taskbar or dock, at most once every 30 seconds.

### 5. One person only

An invite can be limited to one person. A use is counted when a person who was not yet admitted joins through it, directly or by being admitted from a knock. A denied knock uses nothing, so if a stranger knocks first with a single-use link, the friend can still use it. When the last use is taken, the other knocks of that invite are refused with `InviteUsedUp`. The core allows 1 to 16 uses, or no limit. The UI offers one person or anyone.

### 6. Admitted and kicked devices

Identity in a room is the iroh endpoint key, which the QUIC handshake proves. The host remembers, for the life of the room:

- **Admitted devices**, each with the invite that let it in, and whether the host vouched for it: it came in by Admit, or it was a known device. A device enters this set when it joins. A member of the room, and an admitted device the host vouched for, reconnect at once on the key alone, whatever token they bring, because the QUIC handshake proved the key. So a friend whose connection drops gets back in without a new link or a knock, and revoking or expiring a leaked link never locks out a friend who is in the room. A device the host did not vouch for, one that joined through a link without approval, rejoins on its key only while it is in the room or until that link expires or is turned off. A link that is used up still counts, so the friend a one-person link was for gets back in after a dropped connection. After that it needs a live link like anyone else, so a friend who came in through an open link and drops out after it expired asks for a new one. Otherwise someone who read an open link in time could join and leave with many fresh keys, and come back on each one after the link expired. A grace period after a lost connection was left out: approval is on by default, and a friend the host let in is vouched for. A device leaves the set when it is kicked, and when its invite is revoked while it is not in the room (decision 3).
- **Kicked devices.** A kicked device leaves the admitted set and must knock to come back, even through a link without approval. The knock card says the device was kicked. If the host admits it, the mark clears.
- **Denied devices**, for 10 minutes each (decision 4).

All three end with the room, and each holds at most 256 devices, the oldest forgotten first. A full admitted set forgets a device the host did not vouch for before one it did, so throwaway keys from an open link cannot push out friends. A determined troll makes a new key, so these sets only stop the easy path. Approval and revocation stop the rest.

### 9. Friends walk in

Added with Discord sign-in (`discord-friends.md`, Part 2). It ends two rules above for one kind of guest: "a known friend cannot drop in on a room uninvited", and "the Discord invite always asks".

A guest may bring a pass: the pass service's signed word that a Discord account holds the guest's device key. The host checks it offline against the connection's own key. While the host has signed in and its setting **Friends can walk in** is on (the default), the gate holds the Discord ids of the host's friends, and a guest whose pass names one of them:

| The friend | Gets |
|---|---|
| Brings no link, or a dead one, or the Discord join code | In, with no knock |
| Brings a live link that lets it join with no knock | In through that link, as anyone: the use is counted and the device admitted |
| Arrives when the room has 16 members | `RoomFull` at once. A guest who must knock still learns it only after Admit |
| Was kicked, on this device or another that proved the same account | Does not walk in, on any device, until the host admits a knock from a device that had proved the account when it knocked. That card says "was kicked". Through a link each device is treated as any device: the kicked one knocks |
| Was denied in the last 10 minutes, on this device or another that proved the account | Does not walk in, on any device, for those 10 minutes |

Everything else is as before, for the friend and for everyone: no other rule reads the pass, an expired or forged pass counts as none, and a pass copied to another device proves nothing. So a kick binds an account at the friend door alone. A kicked friend who signs out is one more device with a link, as a kicked person with a new key always was, and a friend who only ever came through links without a pass leaves no account to bind. A friend who walks in is not marked admitted, so turning the setting off stops them coming back once they have left; a member stays until kicked. The end of a friendship takes effect when the app next reads the list from Discord, at sign-in and when the lobby opens (at most once in five minutes), so someone unfriended while a room is open can still walk into that room: kick them. **Turn off all links** does not stop friends. A host that takes over a room uses its own friends list and starts with no kicks, as it starts with none for devices.

What it costs: whoever holds the pass service's key can make a pass for any account and walk into rooms whose hosts let friends in. The host's app keeps the device keys it has seen for each friend and says "Bix joined from a new device" when one is new.

### 7. Shorter tickets: no

iroh can publish an endpoint's address to n0's DNS and pkarr servers, so a ticket could shrink to the 32-byte endpoint id plus the token, about 80 characters. We keep the full address:

- It adds a second service on the join path. Today a join needs only the relay, or nothing at all on a LAN. With discovery, a join also needs n0's DNS service to be up and the host's record to have propagated. A host who just started a room could hand out a link that does not resolve for a while.
- The link is clicked, not typed, so its length costs little. Discord's masked links (`[Join my AudioMosh room](https://...)`) hide it entirely.
- It hides nothing that matters. The token is the secret, not the address. The address does reveal the host's IP addresses to whoever reads the link, as today. Dialing the endpoint id would reveal them anyway, because hole punching tells the dialer where to send.

### 8. Links: a static page, the invite in the fragment, and a deep link

A link looks like this:

```
https://audiomosh.party/join/#mosh2<base32>
```

Builds through 0.5.1 wrote `https://oneeyeturner.github.io/AudioMosh/join/#mosh2<base32>`, which works for good (see "The page on audiomosh.party"). The page is a static file, served by Cloudflare Pages on the domain and by GitHub Pages at the first address. The invite is in the fragment, after `#`. Browsers never send the fragment in a request, so neither GitHub nor Discord's preview crawler fetches it. The page reads it in the browser and opens:

```
audiomosh://join/mosh2<base32>
```

Every build makes links with no query (`page_link(false)` in `app/src-tauri/src/invites.rs`). Before P33 (#98), AudioMosh Dev added `?dev` before the fragment, and the page still opens `audiomosh-dev://join/...` for such a link, a scheme only an old AudioMosh Dev install registers. The query reaches GitHub, but it only says which app to open.

A custom-scheme URL never reaches a server, so the deep link carries the ticket in its path. A path survives every OS hand-off. A fragment might not.

### 10. Members share the host's Join

Added 2026-12-29, on the owner's word: "definitely want join on guest profiles too". A friend who sees someone in a room on Discord expects to join it, and until now only the host's profile could offer Join. A guest cannot make an invite, and the link it came in by may be used up and is not ask-first, so the host has to hand members something to show.

**What the host sends.** While the host offers a Discord join code, and its setting **Members can put Join on their profiles too** applies, it sends every member that same join code. Nothing else: no new invite, no second token, no party id. The code is the one in decision 9 and in `docs/discord.md`: a `mosh2` ticket with the host's id, the Discord invite's token and no address, at most 128 characters. "Offers" means the offer is on and the host's gate lists the invite as live, whether or not the host's own Discord is running or took the code.

| Event | The host sends | A member shows |
|---|---|---|
| The host starts offering a code, or a member joins while it does | `ProfileJoin(Some(code))` | Join, if its own presence and Join box are on |
| The code rotates (every 10 minutes) | the new code | the new code, by the rules of the 15 s gap; the profile may be blank for up to 15 s, as a host's is |
| The host stops offering (its Join or presence goes off, it signs out, Turn off all links) | `ProfileJoin(None)` | Get AudioMosh |
| The host unticks **Members can put Join on their profiles too** | `ProfileJoin(None)`, and it makes a fresh code for itself and retires the old one at once | Get AudioMosh |
| The host kicks a member while it shares the code | a fresh code to the members that remain, and the old one is retired at once | the fresh code |
| A member's link to the host goes down, for any reason | | forgets the code at once: Get AudioMosh until a host sends one again |
| The member becomes host | | makes its own code, by the host rules |

**The wire.** One new message, last in `HostMsg`, registered under a new room version, `audiomosh/35` (33 and 34 are the friend link and the watch, which are no room versions): `ProfileJoin(Option<ProfileJoinCode>)`, whole value, latest wins, sent after `Welcome` when there is one and then on change. It follows `Delays` (`audiomosh/30`). A host never sends it on a connection that speaks an older version (`encode_frame_for`), so an older guest receives nothing, and an older host never sends it. A host also skips members that only listen (`listen_only`), such as the browser listener, which could not use it; that saves copies and is no security boundary, and a listener built after this change ignores the message if it ever gets one. `RoomState` does not change, so the code is in no snapshot and does not survive a host change.

**Parsing, at the boundary.** The host is untrusted like any peer, and it writes the room state, so the state cannot vouch for it. Two checks, which fail differently:

- `validate` in `mosh-core` refuses a code that is empty, longer than 128 characters, or not `mosh2` and base32 letters. Like every over-limit message this is a protocol error and ends the connection.
- The member's guest task parses the code with `parse_join_code` and drops it unless the id inside is the key of the connection that carried it (`conn.remote_id()`), which TLS proved. So a host cannot make its members advertise another computer, whatever its state says. A dropped code counts as none and the connection stays. The member keeps the parsed ticket and gives presence `ticket.join_code()`, never the host's own string.

The type that holds the code prints as `ProfileJoinCode(..)` in `Debug`, and no log line or event to the page carries it. A hostile host that changes the code fast cannot make a member hammer Discord: the presence task already sends at most one update per 15 s and hangs up at most once per change inside that gap.

**In the member's presence.** The member's own code (from when it hosts) and the host's code are two fields, and the role picks one: a host shows its own, a guest shows the host's. A member that steps down, or a failed invite, clears only its own. Each member keeps its own random party id, which also names its room guard; the host's is not shared, so two profiles do not show one party, and the activity alone still does not say they share a room.

**Who decides.** Two people, each for their own profile:

- The host: **Members can put Join on their profiles too** (`discordJoinMembers`), a plain bool, on in a new file and in a file without it. One function beside `join_button` says when it applies: the box is on, the host is signed in with Discord, and the host's own Join is on. Signed out, or with Join off, Settings shows the box disabled and says why, so a ticked box never looks like it does something it does not. A signed-out host who ticked Join for their own profile is therefore not opted in to more by an update.
- The member: its own **Show my room on my Discord profile** and **Put a Join button on my profile**, the same boxes and the same default as for hosting (decision 9, `Settings::join_button`). The help text of that box changes: it no longer says the button shows only while you host.

**What it reveals, and to whom.**

- To members: the Discord invite's token. They are in the room already and know the host's id and address. The token admits nobody by itself, since the invite always asks.
- To each member's Discord audience (their friends, and people in servers they share): the host's device id. As `docs/discord.md` says under "What the join code gives away", anyone who presses Join, admitted or denied, keeps a stable handle on the host's computer: they can recognize it in a later room, look up its relay whenever it is in a room, and may learn its public IP address. With this setting that reaches people the host did not pick and may not know, and it cannot be taken back: unticking stops new people, not the ones who already pressed. The setting's help text says all three: network address, people you may not know, cannot be undone.
- Of the member: its profile shows Join, and anyone who presses it learns which host the member is with, since the code names the host's id. Nobody connects to the member: whoever presses Join dials the host.

**Who gets in.** Nobody new without the host. Everyone who presses Join on a member's profile uses the host's always-ask Discord invite: a Discord friend of the host with a checked pass walks in if **Friends can walk in** is on, and takes no waiting place. Everyone else knocks at the host, who sees a card through `Discord` and cannot tell its own profile from a member's. A member's friends are strangers to the host and knock.

**Knocks, honestly.** All Discord knocks, and those through member invites, share 4 of the room's 12 waiting places (`shared_knocks`). Friends who ask from their lobby share 4 others, so the host's own links always keep 4 between them, whichever links those are. But the host's own Discord friends who press Join while they are not signed in, or all of them while **Friends can walk in** is off, wait in the same 4 places as everyone from Discord, and more profiles showing Join means strangers can fill them. Keys are free, so **Deny** stops a device and not a person. The remedy is the host's box: unticking it retires the code members hold at once. **Turn off all links** ends every Discord invite.

**Taking it back.** A token in members' hands outlives a `None`, so two events make the host rotate at once rather than wait out the 10 minutes: unticking the members' box, and a kick while the code is shared. A code that no member was sent stays through a kick. The host makes a fresh invite and retires the old one, which expires it for new people and keeps the knocks waiting on it and the devices admitted through it; it is not revoked. The fresh code is not sent to the kicked member, whose connection lingers for a second. A member that leaves by itself causes no rotation: it gained nothing it lacked, and a join-and-leave loop would otherwise churn every profile. What this does not stop: a kicked person who can see any member's profile can press Join there, get the current code and knock from a fresh key with no "was kicked" mark, as they could through any live link they could reach before. The stops for that are the members' box and **Turn off all links**.

**What stays as it is.** The invite panel never lists the Discord invite. No guest can copy the code from the UI: it goes from the engine to the presence task and to Discord, and to no page. Discord's own Join still does nothing visible on a computer without AudioMosh. A member whose Discord refuses the code gets the same Settings line as a host.

**Updating.** Two things change with no action from the user, as the owner asked, and the release note says both: a signed-in host with Join on starts sharing it with members, and a member's existing tick on **Put a Join button on my profile** now also shows the host's Join. An older build that saves the settings file drops `discordJoinMembers`, so an untick comes back on after going back and updating again, as with `friendsWalkIn`.

**Not done.** A member cannot offer Join when the host does not. A member's own Discord friends do not walk in: only the host's do. One shared party on Discord is left out (it needs a display id apart from the guard's, and tells any viewer that two profiles share a room). A second invite kept for members' profiles, so the host could tell the knocks apart and turn off only that one, is a possible follow-up; it would have to stay in the shared 4 knock places.

**Adversarial review, 2026-12-29.** An independent reviewer read the first draft against the code and blocked it on two points, both taken above: the id check trusted the room state, which the host writes, and now uses the connection's key; and `None` did not take a live token back, so untick and kick now rotate. It also had the shared party id dropped, the code cleared when the link goes down, the two codes kept in separate fields, and the listener, knock and privacy text corrected.

## Formats

### Ticket

`mosh2` followed by lowercase base32 (no padding) of the postcard encoding of `(EndpointAddr, InviteToken)`. The token replaces the room secret byte for byte. The prefix carries the version.

A ticket is at most 1024 characters (`MAX_TICKET_CHARS`), and its address is bounded, because a ticket decides what the friend's computer dials: at most 16 addresses, of which at most 2 relay URLs, each `https` and at most 256 characters, no custom transports, and no unspecified, multicast or port-0 addresses. The length cap applies first, so a ticket can never use every bound at once. The host builds its own tickets to fit: it drops link-local IPv6 addresses, which never work across machines, keeps only its home relay, and adds IP addresses, IPv4 first, up to 12 and while the ticket stays within 1024 characters. The parser accepts the base32 in either case, as today, and re-encodes it in lowercase.

A `mosh1` ticket is refused before any connection: "This invite is from AudioMosh 0.2 or older. Ask the host to update AudioMosh and send a new link." A v0.2 host could not let a v0.3 guest in anyway, because the ALPN differs.

### What the join box and the deep link accept

One parser in `mosh-engine` (`ticket::parse_invite`) handles every input. It trims whitespace, refuses anything longer than a ticket plus the longest prefix before looking further, and accepts exactly:

- a bare ticket: `mosh2...`;
- a deep link: `audiomosh://join/<ticket>` or `audiomosh-dev://join/<ticket>`, with one optional trailing `/`;
- a page link, as the app writes it: `https://audiomosh.party/join/` followed by any path and query, and `#<ticket>` as the fragment. No subdomain counts, and no page outside `/join/`;
- a page link at the first address, which builds through 0.5.1 wrote: `https://oneeyeturner.github.io/AudioMosh/` followed by any path and query, and `#<ticket>` as the fragment. The page is served at both addresses (see "The page on audiomosh.party").

Scheme and host compare case-insensitively. Anything else, including any other host, a `mosh1` ticket, a ticket with trailing bytes or an address over the bounds above, or a URL with credentials or a port, is refused with a fixed message that quotes no part of the input. The app's join box, the deep-link handler and `mosh join` all use it.

### Wire

ALPN becomes `audiomosh/3`, after host migration took `audiomosh/2`. A host and a guest on different versions never exchange a frame, and the guest reports that the host runs another version, as today.

```rust
pub struct InviteToken(pub [u8; 16]);   // replaces RoomSecret; Debug prints InviteToken(..)

pub enum GuestMsg { Hello { invite: InviteToken, name: String }, Intent(Intent), Subscribe(Vec<StreamKey>), Bye }
pub enum HostMsg  { Welcome { you: MemberIdx, state: RoomState }, State(RoomState), Rejected(Reject), Kicked, Knocking }

// New Reject variants
InviteExpired, InviteRevoked, InviteUsedUp,   // the token was real, the invite no longer admits new people
NotAdmitted,                                  // the host clicked Deny, now or in the last 10 minutes
KnockTimeout,                                 // the host did not answer in 2 minutes
TooManyKnocks,                                // 12 guests already wait, or 4 at this door
```

`Knocking` is the only new message and carries nothing. A guest may send nothing while it waits except `Bye`. Anything else ends the knock. A host may send `Knocking` once, and only as its first message. The guest treats a second one, or one after `Welcome`, as a protocol error. An unknown token still gets no message: the host closes the connection with the bad-invite close code (1, as for a bad secret today), so a stranger learns nothing about the room.

A knock's connection sits idle for up to 2 minutes. iroh's transport defaults, which `net::transport` builds on, send a QUIC keep-alive every 5 seconds, so the connection does not time out while it waits.

Handshake rules kept: `Hello` within 4 s, at most 64 connections waiting for their `Hello`, the oldest evicted. The token is checked while the connection is still in that pool and under that deadline (see "The host"), so a stranger with a made-up token never gets further than today. A knock is past its `Hello`, so it leaves the pool and counts against the 12 knocks instead. A waiting guest holds one connection under the same transport limits as any other, about 450 KiB, and at most one unfinished frame of 256 KiB, so 12 knocks cost the host at most about 8.3 MiB.

## The host

`mosh_core::invite::Gate` holds the invite table, the knocks, and the admitted and kicked devices. It is pure: no I/O, no clock, `now_ms` and the random token are arguments, and every rule above is a unit test. The host actor owns one `Gate` next to its `RoomState`.

The handshake task reads the `Hello` under the 4 s deadline, as today. Still under that deadline, and still evictable, it checks the connection against a read-only door list that the actor publishes whenever the gate or the members change. The list holds every token the table holds, with whether its invite is revoked or used up and when it expires; the devices that may rejoin now, each with when that ends (members and devices the host vouched for never end, the others end when their link expires, is turned off or is pruned); and the devices denied in the last 10 minutes. The token is compared against every token in constant time, and the checks run in this order:

1. A device that may rejoin now passes, whatever token it brings. So does a guest whose checked pass names a friend of the host while friends walk in (decision 9): the list holds no kicks, so the gate settles it.
2. A token that matches nothing is closed with code 1, no message, exactly where a bad secret is closed today.
3. A token whose invite is revoked, used up, or expired by the list's clock gets that `Rejected`.
4. A denied device gets `NotAdmitted`.
5. Everyone else passes.

None of the refused reach the actor's command queue, which members' intents also use. Only a connection that passes hands its token, name and connection to the actor. The gate runs the same checks in the same order, so the list never turns away anyone the gate would let in, and never for another reason. The actor asks the gate again, because the list may be a moment old and the gate's clock never runs backwards, and the gate answers one of:

- **Unknown token.** Close with code 1, no message.
- **Refused** (`InviteExpired`, `InviteRevoked`, `InviteUsedUp`, `TooManyKnocks`, `NotAdmitted` for a device denied in the last 10 minutes, or `BadName`). Send `Rejected` with the reason, then close.
- **Join.** A member, an admitted device the host vouched for, an admitted device whose link has not expired or been turned off, a known device through a live invite, or a live invite without approval and a device that was not kicked. Run `room::join` as today, which may refuse with `RoomFull` or `NameTaken`. On success the gate counts the use and marks the device admitted.
- **Knock.** Send `Knocking`, add the knock, and keep the handshake task waiting for the actor's answer.
- **Friend** (decision 9). Run `room::join` with no invite. Nothing is counted and no device is marked admitted. A full room is refused with `RoomFull` before `room::join` runs.

The host's own key never gets in, as today. A device that is a member right now never knocks: it is admitted, so it rejoins and replaces its old connection, as today.

On Admit the actor runs `room::join`. On success it answers the handshake task, which starts the reader, the datagram reader and the writer exactly as for a direct join. If `room::join` now fails, for example because the room filled up or the name is taken, the knock is answered with that reason and the host's UI says why. Deny answers `NotAdmitted`. The actor's 250 ms tick expires knocks past their deadline and drops knocks whose guest gave up.

While it waits, the handshake task watches three things at once: the actor's answer, the guest's stream (anything, `Bye` included, cancels the knock), and the connection closing. A guest that gives up while the host clicks Admit is a race. The handshake task closes its answer channel before it leaves, and if an admission arrived in that moment, it sends the actor a `Leave` for it. The actor, for its part, removes a member whose answer could not be delivered. Either way no member stays in the room without a reader and a writer. Tests cover admit against cancel, admit against a replacing knock, and revoke against admit.

Host API in `mosh-engine`: `Room::host(endpoint, name)` returns the room without any invite. `Room::invite(policy, label)` makes one and returns its ticket. `Room::revoke_invite(id)`, `Room::revoke_all_invites()`, `Room::set_invite_approval(id, on)`, `Room::invite_link(id)` (a fresh ticket for a live invite, with the current address), `Room::admit(knock)`, `Room::deny(knock)` and `Room::set_known(devices)` act on the gate. `Room::gate()` is a watch of the invites (id, label, creation, expiry, uses, approval, live or why not) and the knocks (id, name, device key, invite id, deadline, kicked before), with no tokens.

The `mosh` CLI hosts with one invite, printed as today on its one stdout line, with no expiry and no approval, because a headless host has no one to click Admit. `--invite-expires <minutes>` and `--invite-uses <n>` limit it.

## The guest

`Room::join` sends the `Hello` and waits up to 10 s for the first answer, as today. If the answer is `Knocking`, it tells its caller, which in the app shows "Waiting for the host to let you in", the guest's own device code, and a Cancel button, and waits up to 2 minutes and 10 s more for `Welcome` or `Rejected`. Cancel closes the connection, and the host drops the knock.

Messages for each refusal:

| Refusal | Message |
|---|---|
| Unknown token (close code 1) | The host did not accept this invite. The room may have closed, or the link was cut short. Ask for a new link. |
| `InviteExpired` | This invite expired. Ask the host for a new link. |
| `InviteRevoked` | The host turned this invite off. Ask for a new link. |
| `InviteUsedUp` | Someone already used this invite. Ask the host for a new link. |
| `NotAdmitted` | The host did not let you in. |
| `KnockTimeout` | The host did not answer. Try again. |
| `TooManyKnocks` | Too many people are waiting to join. Try again in a minute. |

The app has one pending join at a time, connecting or knocking. While it is pending, Host and Join are refused, and Leave and Quit cancel it, which closes the connection. An update waits for it to end rather than cancel a knock the host may be about to admit. The join takes the room slot only when `Welcome` arrives. The pending join does not hold the slot's lock while it waits, so those commands stay responsive during a 2-minute knock.

## The page

`site/join/index.html` with `site/join/join.js`, `signin.js`, one stylesheet and the sign-in callback page in `discord/`, deployed by a Pages workflow from `site/`, which also builds the listener from `web/` into `listen/` (see `web-listener.md`). Nothing else in the repo is served.

- A Content Security Policy in a meta tag: `default-src 'none'`, scripts, styles and images from `'self'` only, no form actions, `base-uri 'none'`. Since the listener, also `'wasm-unsafe-eval'`, and connections to `'self'` and n0's public relays. No other external request.
- A meta CSP cannot forbid framing, so the script does nothing when `window.top !== window.self`.
- `<meta name="referrer" content="no-referrer">` and `<meta name="robots" content="noindex">`. Its Open Graph title is "Join an AudioMosh room", so Discord's embed says what the link is and shows nothing else. The embed's title links to the URL Discord's crawler fetched, which never has the fragment, so clicking the card opens the page with no invite. No tag can fix that: the page cannot know the fragment when the crawler fetches it. **Copy for Discord** (`invites::link_text`) posts `[Join my AudioMosh room](<link>)`, and the angle brackets stop Discord from showing a card, so the card appears only when a host pastes a plain link, which every copy button except **Copy for Discord** gives.
- The script checks the fragment against `mosh2` and 60 to 1019 base32 letters (the ticket limit), in either case and ASCII only, then lowercases it, and does nothing else with it. Lowercasing first would turn the Kelvin sign into a `k`. It never decodes it, never stores it and never sends it anywhere.
- It removes the fragment from the address bar with `history.replaceState`, so the token is not left on screen and is less likely to stay in history and browser sync. The browser may already have recorded the full link before the script ran, so this only narrows the exposure. The ticket stays in the page's memory for the button.
- A large **Open AudioMosh** button opens `audiomosh://join/<ticket>`, and the browser asks the friend before it opens the app. Under it: "Needs AudioMosh 0.3 or newer", so a friend on an older version knows why nothing happens. The page does not try to open the app on its own: some browsers replace the page with an error when no app handles the scheme, which would lose the downloads. If a browser does that after the click, Back or a fresh click on the link in the Discord message brings the page back.
- Below it, a link to the latest release on GitHub, with the friend's OS named first and the file to pick (the `.exe`, the `.dmg`, the `.AppImage`). The OS comes from `navigator.userAgentData` or the user agent, read in the page and sent nowhere. The links point only at `github.com/OneEyeTurner/AudioMosh/releases/latest`, not at files, because each release's file names carry its version.
- Without a valid fragment, or after a reload, it says to open the invite link again, and in Discord to click the link in the message, not the preview card under it. It shows only the downloads.

The page reads every token clicked while it is served, so whoever can change it can steal invites. That makes `site/` and its workflow part of the trusted base, like the updater's signing key:

- The workflow pins every action by commit SHA and has only the permissions it needs: `contents: read`, `pages: write` and `id-token: write`.
- `CODEOWNERS` names the owner for `site/` and all of `.github/`. Branch protection that requires the owner's review would make that binding; that is a repo setting for the owner.
- The workflow deploys only from `main`, but a manual run uses the workflow file from the branch it runs on, so a pushed branch could drop that check. The `github-pages` environment's deployment branch rule, set to `main` only, is the binding control, and the owner must confirm it.
- The origin `oneeyeturner.github.io` is shared with every other Pages site on the account. A browser's "always allow this site to open AudioMosh" covers them all. A root user site, served from a repository named `oneeyeturner.github.io`, could install a service worker for the whole origin and serve its own page at `/AudioMosh/join/`. Other project sites cannot, because a service worker controls only the path it is served from. The account has no root site today, and the owner must not create one. The account name must not change either: links already in Discord history would then point at whoever claims it. Links to `https://audiomosh.party/join/` end all three for new links, once the app writes them (see "The page on audiomosh.party"). Links already posted keep these three risks for as long as they are valid.

## The page on audiomosh.party

The owner holds `audiomosh.party`, on Cloudflare. The page is served at `https://audiomosh.party/join/` as well as at the GitHub address. The app writes the domain into every new link; "When links moved" below says what a friend on an older build sees.

### How the page gets onto the domain

| | GitHub Pages custom domain | A second host: Cloudflare Pages at the apex (chosen) |
|---|---|---|
| How | Set `audiomosh.party` as the repository's Pages custom domain and point the apex at GitHub. | A Cloudflare Pages project, `audiomosh-site`, takes the same four files and holds the domain. GitHub Pages is left exactly as it is. |
| New address | `https://audiomosh.party/join/`. A project site with a custom domain is served at the domain's root, so the `/AudioMosh/` prefix goes. | `https://audiomosh.party/join/`. |
| Old links | GitHub stops serving them and answers `301` to `https://audiomosh.party/join/` (its documented behavior, not tried here). The redirect names no fragment, so the browser carries the ticket to the new address. | Served by GitHub as today. No redirect, and no part of an old link depends on the domain. |
| If the domain lapses or its DNS is taken | Every link ever posted, old and new, lands on the new holder's page with its ticket. | Only links written after the app switches. Old links never touch the domain. |
| Response headers | None of ours: GitHub Pages sends no custom headers, so framing stays unforbidden and the CSP stays a meta tag only. | `site/_headers`: the CSP as a real header with `frame-ancestors 'none'`, `nosniff`, no referrer. |
| Who can publish | The `github-pages` environment's branch rule: `main` only, binding. | Whoever holds the Cloudflare token, a repository secret (see the residual risk below). |
| Undo | Removing the custom domain brings the old address back, but browsers cache a `301`, and a domain removed from Pages is open to takeover while its DNS still points at GitHub. | Delete the project and its DNS record. Nothing else changed. |
| Needs the owner | Yes: the Pages setting and domain verification. | No: the workflow and a Pages project. |

We serve from Cloudflare Pages and leave GitHub Pages alone, for the third row. Old links must work forever, and "forever" should not mean "for as long as the domain is renewed and its DNS is ours". With a GitHub custom domain, a lapse hands every invite in Discord history to the next holder. With two hosts, the old address keeps its old trust base (the GitHub account) and the domain adds one only for links that name it. The cost is that the page lives in two places. Both are published from the same commit of `site/` by `site/stage.sh`, which holds the one list of files.

### What is served

`.github/workflows/site-cloudflare.yml` runs when `site/`, `web/`, `crates/mosh-core/` or `ticket.rs` changes on `main`. It runs the page's tests, stages the page's files with `site/_headers` and `site/_redirects`, builds the listener with `web/build.sh` (`docs/design/web-listener.md`) in a job with no secret and stages its five files into `join/listen/`, serves them locally with wrangler and checks them, uploads them to the project's production branch, then runs the same check against `https://audiomosh.party`. A PR that changes those runs everything up to the upload. The check is `site/test/served.cjs`: each file is the repository's file or the built listener's byte for byte, the headers are the ones above, `/join/index.html` and `/join/index.html?dev` reach the page on the same origin with no fragment in the redirect, and no test, tool or other script is served. It also fails on a `cache-control` that lets a browser reuse a file without asking the server, because a zone setting once had browsers keep the page's scripts for 4 hours, and a new page ran an old `signin.js`. GitHub Pages sends `max-age=600` and takes no headers file, so the check skips it there, and the old address can run mixed versions for up to 10 minutes after a deploy.

- `https://audiomosh.party/join/` is the page. `/join/index.html` and `/join` redirect to it (Cloudflare Pages does that itself). The redirect has no fragment of its own, so the browser keeps the ticket. `/` redirects to `/join/` until there is a landing page.
- The page is public. It must never sit behind Cloudflare Access: a friend with a link has no account to sign in with. The check fails on any answer but the page.
- The same files are also reachable at `audiomosh-site.pages.dev`. The app refuses links on that host, and no link is ever written with it.
- `www.audiomosh.party` serves nothing and has no record. The app refuses it.

### One origin, one publisher

A service worker registered on `https://audiomosh.party` with scope `/` or `/join/` would answer for the invite page and read every ticket. A page can only register a worker script from its own origin, and only for the script's own directory and below, unless the response carries `Service-Worker-Allowed`. So:

- Everything that answers on the apex origin is part of the trusted base, like `site/`. Today that is this one Pages project and Cloudflare's edge, uploaded only by `site-cloudflare.yml`. No Worker route, redirect rule or header rule may be placed on `audiomosh.party/*`. Cloudflare's own edge also answers under `/cdn-cgi/` on every proxied name, and some zone features rewrite HTML or add scripts from there, which `script-src 'self'` allows. Rocket Loader, Email Address Obfuscation, automatic Web Analytics injection and Bot Fight Mode (JavaScript detections) must stay off for the zone. The served check compares the page byte for byte, so a rewrite it is shown fails the upload.
- Nothing on the apex sends `Service-Worker-Allowed`. A test refuses it in `site/_headers`, and the served check refuses it on every response.
- No script is served from `/` or `/join/` except `join.js`. The web listener's scripts are served from `/join/listen/`, where a worker they register could answer only for `/join/listen/`. The staged list is tested.
- Anything with its own code goes on its own subdomain, as `storybook.` and `api.` do. Subdomains are other origins and cannot register a worker for the apex. A web listener or a landing page that ships scripts must either live on a subdomain or go through the same review as `site/` and keep its scripts out of `/` and `/join/` themselves. The web listener does the second: `web/` has the same code owner as `site/`, and `site/stage.sh` serves exactly its five built files, in `/join/listen/`. The crates it builds from run their build scripts in a job of their own with no secret; the upload job takes only those five files and runs none of them.
- A browser's "always allow this site to open AudioMosh" now covers only what the apex serves.

### Residual risks the domain adds

- **The Cloudflare token.** `CLOUDFLARE_API_TOKEN` is a repository secret with Cloudflare Pages: Edit on the whole account, because the Storybook previews use it from PR branches. Anyone who can push a branch to this repository can write a workflow that uploads any page to `audiomosh-site`. GitHub Pages has a binding rule against that (the environment's branch rule); Cloudflare has none here, and a Cloudflare token cannot be limited to one Pages project. Today only the owner can push. The Storybook job was the wider path, and it is closed: `storybook-pages.yml` used to hold the token while it ran `npm ci` with install scripts, the Storybook build and an unlocked `npx wrangler` on every PR branch that touches `app/`, so one bad package in the app's npm tree could take the token with no push access at all. Now a job with no secret installs and builds, and a second job takes the built files and runs only the wrangler pinned in `site/deploy`, with the token on the upload step alone. `chromatic.yml` keeps `CHROMATIC_PROJECT_TOKEN` from the app's packages the same way. In `site-cloudflare.yml` and `api-deploy.yml` the token already met only a wrangler installed from a lockfile with install scripts off. What remains is the first path: a pushed branch's workflow can read the repository secret. To close that too: put the site in a Cloudflare account of its own with a token kept in a GitHub environment limited to `main`, or stop uploading Storybook previews from PR branches and move the one token into such an environment. The owner decides before links move.
- **The domain.** Whoever controls the registration or the zone serves the page. Auto-renew, a registrar lock and two-factor sign-in on the registrar and on Cloudflare are the controls. DNSSEC and the zone's TLS settings are set with the zone, not here.
- **Cloudflare sees requests** for the page, as GitHub does for the old address. Neither sees a ticket: it is in the fragment.
- **wrangler** runs in the upload jobs, the page's and the Storybook's, and holds the token. It and its dependencies are fixed by hash in `site/deploy/package-lock.json` and installed with their install scripts off.

### When links moved

`JOIN_PAGE` in `crates/mosh-engine/src/ticket.rs` names `https://audiomosh.party/join/`. The owner moved links on 2027-01-01, before a stable release that accepts the domain had been out for the two weeks the plan asked for. So a friend on 0.5.1 or older, which covers every stable release so far, or on a dev build from before 2026-12-27, who pastes a new link into the join box gets "That is not a valid AudioMosh invite." A clicked link works in any build from 0.3, because the page hands the app a bare `audiomosh://join/` link, and the page tells a friend whose paste was refused to press **Open AudioMosh** or update. The updater moves a friend on the stable channel once a release with the domain is out. The GitHub address is never retired: `pages.yml` keeps publishing, and `parse_invite` keeps accepting both.

## Deep links on each OS

The scheme is declared in `tauri.conf.json` under `plugins.deep-link.desktop.schemes` (`audiomosh`, and `discord-1579251998383939636` for Discord's Ask to Join). The Tauri bundler reads that entry itself and registers the scheme in the NSIS installer, the macOS `Info.plist`, and Linux package desktop files. The app does not use `tauri-plugin-deep-link` at run time: that plugin broadcasts every URL it receives as an event that any script in the webview can listen to. The app receives links itself, in Rust, from three places: its launch arguments; on Windows and Linux, the `tauri-plugin-single-instance` callback, registered first, so a link clicked while the app runs reaches the running app; and on macOS, Tauri's `RunEvent::Opened`. On macOS, Launch Services already keeps one copy of the app and hands it each link, and the plugin would listen on a socket in `/tmp` that another local user could create first to stop the app from starting, so the plugin is left out there. The updater restarts the app by starting a new process before the old one exits, so P19 checks that updates still relaunch with the plugin on Windows and Linux.

| OS | How the scheme is registered | What to expect |
|---|---|---|
| Windows | The NSIS installer writes the scheme for the current user. | Works once installed. The browser asks before it opens the app. |
| macOS | The bundle's `Info.plist` lists the scheme, and Launch Services registers it when the app sits in Applications or has been opened once. | Works for the app in Applications. A copy run from the mounted dmg may not get links. Runtime registration does not exist on macOS. |
| Linux, AppImage | Nothing installs an AppImage, so the app registers itself at each start, but only when it runs from inside its AppImage (the same check the updater uses). It writes a hidden desktop entry, `~/.local/share/applications/<identifier>-handler.desktop`, whose `Exec` is the AppImage's path with `%u`, makes it the default for `x-scheme-handler/<scheme>` with `xdg-mime`, and refreshes the cache with `update-desktop-database` where present. | Works after the first launch. Moving the AppImage breaks links until the next launch from the new place. The updater replaces the file in place, so updates keep links working. Needs `xdg-mime`, which desktop distributions ship. |

The desktop entry's file name carries the app's identifier. Its `Exec` path goes bare when it is only letters, digits and `/._-+,@`, because `xdg-open` on a desktop it does not recognize splits `Exec` at spaces and runs the first word with its quotes. Any other path is quoted and escaped by the Desktop Entry rules, which GNOME and KDE follow, and a path that holds a character those rules cannot carry is not registered. Debug builds never register a scheme, so a development build cannot capture links. When `MOSH_IDENTITY` is set, the single-instance plugin stays off, so two instances still run side by side for tests.

On Linux, every local user can read a process's command line. When a link launches the AppImage, the link is on the AppImage runtime's command line. The runtime forks a helper process that mounts the image, and that helper keeps the original command line, link included, until the app quits ([`runtime.c`](https://github.com/AppImage/type2-runtime/blob/main/src/runtime/runtime.c)). The app cannot change another process's memory, so clearing its own copy would not help, and it does not try. This matters only on a Linux computer shared with other people, and it is listed under "Residual risks". On Windows a process's command line is not readable by other non-admin users. On macOS links arrive as an Apple Event, not as an argument.

Handling a link, wherever it arrives:

1. Only an argument that is exactly one URL with one of the app's schemes counts. Anything else is ignored, and an ignored argument never raises the window.
2. `parse_invite` checks it. A refused link shows "That invite link is not valid" and nothing else.
3. The app keeps the ticket in Rust as the pending invite, re-encoded from what it parsed. The webview never gets it. The UI gets only what it shows: the host device's fingerprint and the time the link arrived. The app brings its window to the front, at most once every 2 seconds. The UI also asks for the pending invite when it starts, so a link that launched the app is not lost.
4. The lobby shows "Invite link opened at 21:04 · host device 3fa2 c1d0 9b7e 44a1" next to the name field, and **Join** joins with the pending invite. It never joins on its own. A pending invite lapses after 10 minutes and when the app enters a room.
5. A second link while one is pending never replaces it silently. The lobby asks "You opened another invite link. Use it instead?" and shows both fingerprints. A page that fires links in the background therefore cannot swap the room a friend is about to join.
6. In a room, the app says to leave the room first, and keeps the invite pending.

The webview gets no deep-link permission and no ticket from a link. A ticket typed or pasted into the join box does pass through the webview, as today, and the box is cleared once the join starts.

## The UI

Host:

- **Copy invite link** in the header copies the newest live link that has the current settings, admits more than one person, and has at least a quarter of its lifetime left, and makes one if there is none. **New link**, in the menu next to it, always makes a fresh one, and so does every copy of a one-person link. A toast says when the link expires and whether people must ask. The menu also opens the invite panel.
- The invite panel holds the settings for new links (expiry, "Ask me before letting people in", "One person only", an optional label), a **Copy for Discord** button that copies a masked link, `[Join my AudioMosh room](<link>)`, and the list of live links: "Ada's link · expires 21:30 · asks you · 2 joined" with **Copy**, an **Ask me** switch, and **Turn off**, a warning on every link that lets anyone in, and **Turn off all links**. It also shows how many devices are known, with **Forget all**. The panel never shows a link or a token, not even masked.
- Rust makes the link and writes it to the clipboard (`tauri-plugin-clipboard-manager`, used from Rust only, with no permission for the webview). The command returns only the invite's metadata, so a link never passes through the webview.
- A knock shows a card above the room: "Ada wants to join · device 3fa2 c1d0 9b7e 44a1 · Ada's link" with **Admit**, **Deny** and **Turn off this link**, plus "was kicked" or "same name as another guest" when they apply. Cards keep their order, new ones go at the bottom, and a card that goes away leaves its space for a second, so nothing moves under the pointer. Buttons ignore clicks for 400 ms after the cards change. Admit names the knock's id, and a replaced knock has a new id, so a click can only admit the card it was aimed at.

Guest:

- No invite button and no ticket. `Joined` and `current_room` no longer return a ticket to the UI. Guests cannot make invites.
- While knocking, the lobby shows "Waiting for the host to let you in", "your device code 3fa2 c1d0 9b7e 44a1", and **Cancel**. Refusals show the messages above. After `KnockTimeout`, **Knock again**.

## The rules, kept

- **Never log a token, a ticket or a link.** `InviteToken` and `RoomTicket` print without their secret. The parser's errors quote no input. The CLI prints a ticket only on its one stdout line, as today. The app installs no log subscriber: its own log file holds only what AudioMosh notes about shares, and takes tickets and links out of every line (ARCHITECTURE.md, The log). The single-instance plugin logs no arguments. The verify skill's leak check matches `mosh1` and `mosh2` tickets and `audiomosh://` links.
- **Mask in the UI.** The UI shows invite metadata, never a link or token. Links from the app go straight to the clipboard from Rust.
- **Never accept a file path from a peer.** Nothing here carries a path. The deep link carries only a ticket and only fills the join form.
- **Parse at the boundary.** `Hello`'s token is a fixed 16 bytes. `Knocking` has no fields. The deep link and the join box go through one length-capped parser that also bounds the address. The CLI's `--invite-*` flags go through the core's range checks. The host never trusts a guest's claim about which invite it used: the token decides.
- **Keep `mosh-core` pure.** The gate takes `now_ms` and the token as arguments.

## Discord Rich Presence

The Rich Presence work must never put a ticket or a link in any presence field or button: a button URL is visible to anyone who can see the profile. Ask to Join (P25, #63) keeps to this. Discord delivers a join secret only to people it lets join, through its `ACTIVITY_JOIN` event. The host sets that secret to a fresh invite made for it (approval on, short expiry, replaced before it expires), and the friend's app passes the secret through `parse_invite` and fills the join form, exactly as a deep link does. `docs/discord.md` (Let Discord friends ask to join) has the details.

## Residual risks

- **An impostor who knocks with a friend's name**, when that friend's device is also new to the host. The card shows the device fingerprint and the link's label, but a first-time friend and an impostor on an unlabeled link look the same. Once the host admits the real friend, the friend's device is known and walks in, so an impostor knocking as that name stands out.
- **Approval off.** Then a link is as strong as today's ticket until it expires or is turned off. The panel says so while it is off, and each new room starts with it on.
- **Local exposure.** The browser may keep the link in history or sync before the page strips it. On a Linux computer shared with other people, they can read a link that launched the AppImage in the runtime helper's command line until the app quits, and a link clicked while the app runs for the moment before the second instance hands it off. Clipboard managers keep copies. Approval means such a reader still has to knock, and expiry bounds all of these.
- **A squatted single-instance name.** On Linux, another program of the same user that takes the D-Bus name `<identifier>.SingleInstance` before the app starts receives the arguments of the next launch, link included. Such a program can read the user's files anyway; approval and expiry bound what the link is worth.
- **Knock spam with a live link** fills that link's 4 of the 12 slots, and blocks other knocks through it until the host turns the link off. Any three full groups fill all 12 and block everyone: three links of the host's, or two of them with Discord or with four friends who ask.
- **The invite page** is trusted with every token clicked while it is served (see "The page").
- **Handshake floods** are unchanged: 64 pending `Hello`s, oldest evicted.
- **The host's address** (endpoint id and IP addresses) is in every link and stays the same for each install, as today.
- **A hostile page or ticket** can fill the join form with a room of its choosing. The friend must press Join, as when pasting a hostile ticket today.

## Adversarial review

An independent adversarial review read the first draft of this design against the code before it was proposed. It reported 20 findings. Each is resolved in the text above or answered here.

| # | Severity | Finding | Resolution |
|---|---|---|---|
| 1 | MUST-FIX | Admitted devices rejoin with any token, so someone with a leaked open link could join with many keys, and come back with each after the host turned the link off. The admitted and kicked sets were unbounded. | Each admitted device records its invite. Revoking forgets that invite's devices that are not in the room; turning off all links forgets every device not in the room (decisions 3 and 6). Every device set holds at most 256. A use ceiling for "anyone" links was considered and left out: revocation now covers the attack, and the ceiling would make an "anyone" link fail for no visible reason. |
| 2 | MUST-FIX | Checking the token in the actor lets made-up tokens leave the evictable handshake pool and crowd the command queue members use. | The handshake task checks the token against a door list the actor publishes, still under the 4 s deadline and still evictable. Only a known token or an admitted device reaches the actor ("The host"). |
| 3 | MUST-FIX | The table grows with every copy, and pruning old records would lock out admitted friends. | 32 live, 64 in all. Admitted devices rejoin on their key alone, so pruning only turns a specific refusal into the generic one (decision 1). |
| 4 | MUST-FIX | The token still reached the webview: the deep link filled a hidden field, `Joined` and `current_room` returned the ticket, and links were copied through JS. `tauri-plugin-deep-link` emits every URL as an event any webview script can hear. | The pending invite stays in Rust and the UI sees only a fingerprint and a time. Rust writes links to the clipboard. `Joined` and `current_room` drop the ticket. The app receives links without `tauri-plugin-deep-link` ("Deep links on each OS", "The UI"). A pasted ticket still passes through the join box, as today. |
| 5 | SHOULD-FIX | A second link could silently swap the pending invite just before the friend presses Join. | The lobby shows the host fingerprint and time, a second link asks before it replaces the first, a pending invite lapses after 10 minutes, and ignored arguments never raise the window. |
| 6 | SHOULD-FIX | Knock flooding has no per-link brake, and Deny has no memory. | At most 4 knocks per link inside the room's limit, and a denied device waits 10 minutes before it can knock again. Window attention at most every 30 seconds. An automatic pause of a link after repeated denies was left out: the host's "Turn off this link" on the card does it in one click. |
| 7 | SHOULD-FIX | Approval is not sustainable if every friend needs a click every session, and turning it off sticks. | Known devices: friends the host admitted before walk in through a live link. Approval resets to on for each new room, and the panel warns while it is off. **Knock again** after a timeout. An OS notification with an Admit button is left for later. |
| 8 | SHOULD-FIX | A 32-bit fingerprint can be ground, and the knock name is the attacker's choice. | 64-bit fingerprint, full-key comparison everywhere, duplicate knock names marked, and link labels on the cards. |
| 9 | SHOULD-FIX | When a link launches the app, the link stays in its command line for the whole session, readable by other local users on Linux. | The table now says so, and same-user apps that register the scheme are listed. The app was to zero its own copy, but the independent review found that the AppImage runtime keeps another copy, so this is a residual risk (independent review, finding 3). |
| 10 | SHOULD-FIX | A wall clock stepped back revives expired invites. | The gate keeps the highest time it has seen. A test steps the clock back. |
| 11 | SHOULD-FIX | A knock that does not hold the room slot can race a second join or host. | One pending join at a time. Host and Join are refused while it is pending, and the slot is taken only on `Welcome`. |
| 12 | SHOULD-FIX | Knock replacement, the stream during a knock, and knocks from members or the host were unspecified. | Replacement closes the old connection and gives the new knock a new id. The handshake task watches the answer, the stream and the close. Members never knock, and the host's own key never gets in. Race tests listed. |
| 13 | SHOULD-FIX | A card that moves under the pointer could turn an Admit into a click on the attacker's card. | Stable card order with placeholders, a 400 ms click guard, and Admit by knock id. |
| 14 | SHOULD-FIX | Answering `NameTaken` and `RoomFull` at once tells a stranger who is in the room. | Fixed order: token, then live, then name. Only `BadName` comes at once; the rest wait for Admit. |
| 15 | SHOULD-FIX | The page is a trusted component that sees every clicked token, can be framed, and shares its origin with the account's other sites. | Listed in the threat table, actions pinned by SHA, `CODEOWNERS`, a frame check, downloads only from the releases page, and the shared origin and account name called out ("The page"). |
| 16 | SHOULD-FIX | A hostile ticket decides what the friend's computer dials, with hundreds of addresses or any relay URL. | At most 16 addresses, 2 `https` relays of at most 256 characters, no custom transports, 1024 characters in all. The host trims its own address to fit. |
| 17 | NIT | The page's length check and the app's disagreed. | One limit for the ticket, `MAX_TICKET_CHARS`. The wrappers are measured on top of it. |
| 18 | NIT | A hostile host could send `Knocking` repeatedly or late, and an idle knock might time out. | One `Knocking`, first or not at all. iroh's keep-alive holds the connection. |
| 19 | NIT | Launching the app automatically could replace the page in some browsers. | The page launches only on a click, and survives a failed launch. |
| 20 | NIT | Plugins might log URLs or forward the whole argument list. | `tauri-plugin-deep-link` is gone, single-instance logs no arguments, only an argument that is exactly one app URL counts, and the verify skill's leak check covers links. |

## Independent review

A second review, by a different model family, read the revised design against the code before merge. It found no MUST-FIX, 9 SHOULD-FIX and 11 NIT. Each is resolved in the text above or answered here.

| # | Severity | Finding | Resolution |
|---|---|---|---|
| 1 | SHOULD-FIX | Expiry leaves the hole revocation closed: through an open link, keys enrolled while it was live come back after it expires. | A device the host did not vouch for rejoins on its key only while it is in the room or its link is live (decision 6). |
| 2 | SHOULD-FIX | A root user site on the account could install a service worker over the whole origin, including the invite page. | Listed in the threat table and under "The page". The account has none today, and the owner must not create one. |
| 3 | SHOULD-FIX | Zeroing the app's command line does not help in an AppImage: the runtime's helper keeps the original. | Confirmed in the runtime's source. The zeroing is dropped and the exposure is a residual risk, with a fix listed under "Later". |
| 4 | SHOULD-FIX | Approval was both per invite and a room setting, and turning it off silently opened links already sent. | Approval belongs to each invite and can change on a link already sent. The panel marks every live link that lets anyone in. |
| 5 | SHOULD-FIX | Every Copy made a new invite, and the 33rd live invite was undefined. | Copy reuses the newest live link with the same settings, **New link** makes one, and the cap's error is defined. A live invite is never evicted. |
| 6 | SHOULD-FIX | Holders of dead links still reached the actor's queue, because the door list held every token. | The door list carries each invite's state and the denied devices, and the handshake task refuses those itself. |
| 7 | SHOULD-FIX | The knock card shows only what the guest chose. | The guest's waiting screen shows its device code, so the host can check it by voice. |
| 8 | SHOULD-FIX | Each merge ships to AudioMosh Dev, with no interim behaviour stated. | Stated under "Implementation plan": one open invite until P20. |
| 9 | SHOULD-FIX | The verify skill reads the ticket from the webview, which P20 removes. | P20 adds a debug-only command that returns the link. |
| 10 | NIT | Throwaway keys could push friends out of the admitted set. | A full set forgets devices that can no longer rejoin first, then unvouched ones. |
| 11 | NIT | The known-devices file had no cap. | 256, the oldest forgotten first. |
| 12 | NIT | "One click" overstated the steps. | Goal 1 names them. |
| 13 | NIT | The address bounds could exceed the length cap, some addresses were not refused, and the page and parser disagreed on case. | The cap applies first and the host fills to fit. Unspecified, multicast and port-0 addresses are refused. Both accept either case. |
| 14 | NIT | The single-instance socket on macOS sits in `/tmp`, where another user can create it first. | The plugin runs on Windows and Linux only. Launch Services already gives macOS one copy. |
| 15 | NIT | The Pages workflow needs `contents: read`. | Added. |
| 16 | NIT | The `TooManyKnocks` comment omitted the per-invite cap. | Fixed. |
| 17 | NIT | The plan numbers needed explaining. | Explained under "Implementation plan". |
| 18 | NIT | The owner asked for approval "with a host setting", and approval resets each room. | Kept. The setting is there for the room. A setting that outlives the room would leave links open by surprise in the next one. The owner can ask for it to persist. |
| 19 | NIT | The page did not explain an older app. | It says it needs AudioMosh 0.3 or newer. The downloads go to the releases page, because file names carry the version. |
| 20 | NIT | An update's relaunch could collide with single-instance. | P19 tests it on Windows and Linux. |

A re-review of the fixes found no MUST-FIX, 3 SHOULD-FIX and 3 NIT, all from the fixes themselves:

| # | Severity | Finding | Resolution |
|---|---|---|---|
| R1 | SHOULD-FIX | The unvouched rule locked the friend of a one-person open link out after a dropped connection, because the link was used up. | Only expiry, turning off or pruning ends an unvouched rejoin, not using up. A grace period was left out (decision 6). |
| R2 | SHOULD-FIX | The door list's order was unstated, so read literally it refused a member reconnecting with an old token, and it let unvouched devices with a dead link reach the actor. | The order is written out and matches the gate's. The list holds only the devices that may rejoin now. |
| R3 | SHOULD-FIX | Changing approval on a sent link left two effects undefined. | Turning it on forgets that link's absent unvouched devices. Turning it off leaves waiting knocks for the host to answer. |
| R4 | NIT | Copy could reuse a link with a minute left. | Copy reuses only a link with at least a quarter of its lifetime left. |
| R5 | NIT | The `sh` hand-off under "Later" could invite shell injection. | The link goes in as a positional argument, and the brief exposure is stated. |
| R6 | NIT | "Never create a root site" was unenforced. | Listed under "What the owner must do". |

## Implementation plan

| PR | Title | Depends on | Tests written first |
|---|---|---|---|
| this PR | `docs(design): invite links with expiry, revocation and host approval` | none | n/a |
| P17 | `feat(core): invite gate` | this PR | Expiry at and around the boundary, a clock stepped back, revoke one and all and the devices they forget, use limits, tampered and unknown tokens, knock, admit, deny and its cooldown, timeout, both knock caps, members, vouched, unvouched, known and kicked devices, the friend of a used-up one-person link rejoining, changing approval both ways, labels, the door list never refusing someone the gate admits, or for another reason. A property test against a model over random operations and times. |
| P18 | `feat(engine): invites with knock and revoke on audiomosh/3` | P17 | An expired, a revoked and a used-up invite are refused over a real connection, with the right reason. A made-up token is closed in the handshake. A knock is admitted, denied, or cancelled by the guest, including the races in "The host". An admitted device rejoins after its invite is revoked, and one that left before the revoke does not. A device that came in through an open link and left needs a new link once that link expires. `parse_invite` refuses junk and over-bound addresses, with a property test that it never panics. `mosh1` gets its message. |
| P19 | `feat(app): open invite links from Discord` | P18 | The link handler refuses junk, other schemes and extra arguments. The pending invite lapses and is never replaced silently. The Linux desktop entry escapes its path. Updates still relaunch with single-instance on Windows and Linux. The page's fragment check refuses junk (`node --test`). |
| P20 | `feat(app): invite panel, knocks and admit` | P19 | The pending join refuses a second join and is cancelled by Leave. The known-devices file round-trips and a kick forgets. Store tests for the invite list and the knock cards. The verify skill hosts with an invite and reads its link from a debug-only command in `e2e.rs`, because the webview no longer sees it. |

`ARCHITECTURE.md` changes in P18 (Wire protocol, Security) and in P19 and P20 (App shell, Distribution). P16 is the pasted-link queue.

Every merge to `main` ships to AudioMosh Dev, so each step leaves a working app. After P18 the app and the CLI host with one invite with no expiry and no approval, as strong as today's ticket, and the app copies it as it copies the ticket today. After P19 links open the app and fill the join form, still against that one invite. P20 brings the panel, approval by default, and tickets out of the webview.

Host migration (`host-migration.md`, section Invites) also changes the wire, twice. Whichever PR lands next takes the next free `audiomosh/N`, so P18's number and ticket prefix may move up. P18 must also let a promoted host vouch for every member of the state it promoted from, the host it took over from and its lost list, and close knocks with `CLOSE_MOVED` when the host hands off. Its tests cover both.

## What the owner must do

- **Enable GitHub Pages** once P19 merges: repo Settings, Pages, "Build and deployment", Source: **GitHub Actions**. The workflow publishes `site/` to `https://oneeyeturner.github.io/AudioMosh/`.
- **Never create a root Pages site**, a repository named `oneeyeturner.github.io`: it could take over the invite page (see "The page").
- **Limit the `github-pages` environment to `main`**: Settings, Environments, `github-pages`, Deployment branches and tags: Selected branches and tags, with only `main`. GitHub usually sets this up when Pages deploys from Actions; confirm it.
- **Consider branch protection** on `main` that requires the code owner's review, so the `CODEOWNERS` entry for `site/` binds. Optional, and a repo setting.
- **Keep `audiomosh.party`**: auto-renew on, a registrar lock, and two-factor sign-in at the registrar and on Cloudflare. Never put a Worker route, a rule or Cloudflare Access on the apex (see "One origin, one publisher").
- **Decide about the Cloudflare token**. Links moved to the domain on 2027-01-01 with this still open (see "Residual risks the domain adds").
- **Try a link on each OS**: click a link from Discord with the app closed and again with it open, on Linux (AppImage), macOS (app in Applications) and Windows (installed). Each should open the app with the join form filled and wait for a click.

## Later

- Persistent rooms with a link that survives a host restart. They need the invite table, or an HMAC key, saved on the host.
- An OS notification with an Admit button, for hosts in a fullscreen game.
- Hand a link that launches the AppImage to the app on standard input, through a desktop entry that runs `sh` with a here-document and `exec`, so the runtime's helper never sees it. The link must reach `sh` as a positional argument (`sh -c '...' sh %u`, used as `"$1"`), never spliced into the script, or a crafted link would run as a command. It is still in `sh`'s command line for the moment before `exec`. It also needs its own hand-off to a running instance, because the single-instance plugin forwards only arguments.
