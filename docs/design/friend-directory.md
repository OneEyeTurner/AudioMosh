# The friend directory

Status: built through step 5 of the implementation plan on 2026-12-29, the web page's friends list included. No two real accounts have run it. Written 2026-12-28 and revised after an adversarial review ("What the review changed"). The owner approved the idea: a small directory on the pass service that maps a signed-in Discord account to its current device keys. This document says what it stores, who reads it and what it costs. "Decisions for the owner" lists what is still open. Facts about Cloudflare were read from its docs on 2026-12-28.

## The problem

A friend shows in the lobby rail only after one shared room. Devices learn each other's keys in a room or from an ask (`friends.json` `devices` and `heard`, `FriendLink::learned`), so two Discord friends who never shared a room hold no key to dial (`ARCHITECTURE.md`, The friend link: "That would take a directory, which is a service, and none is built").

For a friend who uses only the web page this rule never ends. A browser makes a new key whenever its storage is cleared, in a private window, or in another browser. Each new key is a stranger's key again.

The owner's words: "can we make it so that the webclient can use discord auth and have a friends list? I'd like to be able to have people who want to use the webclient exclusively can still join easily with friends".

## Goals and non-goals

Goals:

1. A signed-in friend, in the app or on the web page, sees Discord friends' rooms and joins them with no shared room first.
2. The service stores as little as it can, for as short as it can, and a user can take it back.
3. The directory admits nobody. A host still checks a pass against the connection's real device key and its own friends list.
4. Everything works as today for a build that never calls it, and while it is down.

Non-goals: presence on a server (who is online, who is in which room), a friends graph on a server, names or pictures on a server, a lookup by Discord id, and the web page's friends list itself, which was a later PR ("The web page").

## The design in one picture

```mermaid
sequenceDiagram
  participant B as Bix (app or web page)
  participant A as api.audiomosh.party
  participant D as Discord
  participant H as Ada's app
  B->>A: check in: Discord token + proof of my device key
  A->>D: whose token, for which app?
  A->>D: this token's friends list
  A->>A: file Bix's key, look up Bix's friends
  A-->>B: Ada: [device keys]
  B->>H: friend link ask, with Bix's pass (audiomosh/33)
  H->>H: pass matches the connection's key, Bix is on my friends list
  H-->>B: in a room, 3 of 16, walk in: yes
  B->>H: join with the pass
  H->>H: gate: pass, friends list, space
  H-->>B: Welcome
```

The directory only replaces "the key I learned in a room" with "the key the service filed". Every step after it is today's friend link and today's gate.

## What is stored

One row per listed device. Nothing else.

| Column | Bytes | What it is |
|---|---|---|
| `device` | 32 | A keyed hash of the device's public key. The primary key. |
| `account` | 32 | A keyed hash of the Discord user id. Indexed. |
| `sealed` | 60 | The device's public key, encrypted under a key made from the Discord user id. |
| `expires_ms` | 8 | The end of the UTC day 7 days after the last check-in, so 7 to 8 days. |

A second table, `removed`, holds the `device` or `account` hash and the time of each removal for 10 minutes ("How a user removes themselves"). One more value is the check word below.

No Discord id, name, picture, token, pass, friends list, room, address or IP is stored. The service keeps no edge between two accounts: it reads a caller's friends list from Discord, uses it for that one answer and drops it.

The three secrets are made from the pass signing seed, so no new secret is set by hand:

- `K = HMAC-SHA256(seed, "audiomosh-directory-v1")`.
- `account = HMAC-SHA256(K, "account" ‖ id as 8 big-endian bytes)`.
- `device = HMAC-SHA256(K, "device" ‖ the 32 key bytes)`.
- `sealed` is AES-256-GCM with a random 12-byte nonce and the key `HMAC-SHA256(K, "seal" ‖ id)`. The associated data is `account`, `device` and `expires_ms`, so a row copied under another account, another device hash or a later date does not open.
- The check word is `HMAC-SHA256(K, "check")`, stored once.

`K` follows the seed, not `PASS_KEY_ID`. When the object sees a check word that is not its stored one, the seed changed: it deletes every row before it does anything else, and stores the new word. So rows made under a seed that may have leaked do not stay, and a removal never misses a row because the hashes moved. Each device files itself again at its next check-in.

## Where

One SQLite-backed Durable Object, class `Directory`, name `v1`, bound as `DIRECTORY` in `services/api/wrangler.jsonc` with a `new_sqlite_classes` migration. The deploy creates it. Nothing is made by hand, and the deploy token needs no new permission.

| Store | For | Against |
|---|---|---|
| **Durable Object (chosen)** | Declared in `wrangler.jsonc`, no hand step. One writer, so the cap of 4 devices and the rate limit are exact. One indexed query answers a whole friends list. Free plan: 5 million rows read and 100,000 written a day. A prototype ran the class, its migration, the index and an alarm under the service's own vitest setup, and `wrangler deploy --dry-run` took the config. | Cloudflare keeps 30 days of history for the object (see "For how long"). One object in one place: at most about 1,000 requests a second, far above a room of friends. |
| KV | A deleted key is gone, with no history. Expiry is built in. | Free plan: 1,000 writes and 100,000 reads a day, one read per friend. One signed-in account with 1,000 friends could spend the day's reads in 100 check-ins. A list of devices is read, changed and written, and KV is eventually consistent, so two devices of one account can lose each other's entry. The namespace needs a hand step or a wider deploy token. |
| D1 | SQL, one query per 100 friends. 7 days of history on the free plan. | 30 days of history on the paid plan, so no better than the object once the account upgrades. The database and its schema are a hand step, and the deploy token needs D1 permission. |

## For how long

- A row lives until the end of the UTC day 7 days after its device last checked in: the pass's lifetime, rounded up to a day. A check-in needs a live Discord token, as a pass does, so a row never outlives the account's last proof by more than 8 days. The rounding is there so that the moment a row goes says only the day of the last check-in, and so that a second check-in on one day writes nothing.
- Reads ignore a row past `expires_ms`. An alarm on the object deletes expired rows once a day, so correctness never waits for the sweep.
- **Cloudflare's history.** A SQLite-backed Durable Object keeps a 30-day change log for point-in-time recovery, and since 2026-12-22 someone with Editor access to the Worker can export the object's database as of any moment in that window. So a deleted or expired row can be recovered for 30 more days by whoever controls the Cloudflare account. What they recover is the row above: two keyed hashes, a sealed key and a date. Without the signing seed it names nobody and dials nothing. The Settings copy must not say "deleted at once from everywhere".

## Who may write

`POST /v1/directory` (the check-in). The body is the four fields of `POST /v1/pass`, under the same parsing rules:

```json
{ "token": "…", "device_key": "…", "timestamp_ms": 1800000000000, "signature": "…" }
```

The signature is the device key's over `b"audiomosh-directory-v1"`, the 32 key bytes, the timestamp as a big-endian u64 and the SHA-256 of the token. The domain differs from the pass request's, so neither signature works as the other (a sketch refused both ways). The token's hash ties the request to one account, so a captured body replayed with another account's token is refused. The service runs the checks `POST /v1/pass` runs, in the same order: body, timestamp within 5 minutes, signature, no small-order key, then Discord's `GET /oauth2/@me` for the application and the `identify` scope.

So only the holder of a valid Discord token of the AudioMosh application **and** of the device's secret key can file that key, and only under the token's own account. Nobody files a key for another account or for a device they do not hold. A second account that checks in with the same device key takes the row over, because `device` is the primary key: one device is listed under one account.

An account keeps at most 4 devices. A fifth pushes out the one that expires first. Four covers a person's real devices, and a low cap bounds what dead browser keys cost every friend's lobby ("The app's side").

A check-in whose timestamp is not after a removal of the same device in the `removed` table is refused, so a check-in still in flight cannot undo a removal.

Old builds are never listed. They call only `/v1/pass`, whose behavior does not change, so nobody is filed who was told "the service stores nothing".

## Who may read

The same call. A check-in files the caller's device and answers with the caller's friends:

```json
{ "expires_at_ms": 1800604800000,
  "friends": [ { "id": "80351110224678912", "devices": ["<64 hex>", "<64 hex>"] } ] }
```

1. The service reads the caller's friends from Discord with the caller's own token (`GET /users/@me/relationships`, entries of type 1, at most 1,000 as `friends::MAX_FRIENDS`, the answer capped at 1 MiB). A list over the cap files the device and answers no friends.
2. It hashes each friend's id and looks the hashes up in one query, with the hashes as one JSON parameter read through `json_each`, because a statement takes at most 100 parameters (measured: the 101st fails).
3. It opens the rows that are in date, at most 128 of them, those that expire latest first, and answers with those friends only.

Rules this gives:

- **No lookup by id.** The request names no account. The only ids the service looks up are the ones Discord says are the caller's friends. Guessing an id is not possible, because there is nowhere to put the guess.
- **Mutual.** Discord friendship is mutual, so an account is readable only by accounts it accepted as a friend on Discord.
- **One call.** There is no read-only call, so a normal client that reads is listed. This is no guarantee: a modified client can check in with a throwaway key and remove it a moment later. Minted keys make any stronger rule empty.
- **Keys only.** The answer carries no expiry and no last-seen time, and devices are sorted by their bytes. A friend who polls still learns the day of a device's first check-in, when its key appears, and the day of its last, when the key goes 7 to 8 days later. Expiry is rounded to a day so that they learn no more than the day.
- A token without `relationships.read` files the device and gets an empty list.

What a reader learns that it could not before: which of its Discord friends signed in to AudioMosh in the last 7 days, with their device keys, whether or not their app is open. The lobby still shows only friends who answer the friend link, but a modified client sees the list.

## How a user removes themselves

`POST /v1/directory/remove` has two forms.

- **This device.** `{ "device_key", "timestamp_ms", "signature" }`, signed over `b"audiomosh-directory-remove-v1"`, the key and the timestamp. It deletes the row whose `device` hash matches. It needs no token and makes no call to Discord, so it works after the token is revoked and while Discord is down. Only the holder of the device's secret key can remove its row. It answers the same whether a row existed.
- **The whole account.** The same body with `"token"`, signed with the token's hash as a check-in is. After `GET /oauth2/@me` it deletes every row of the account. This is the only way to remove a key that someone with a copied token filed.

Both remember the removal for 10 minutes, twice the 5-minute window of a signed request: in the `removed` table, or in the object's memory when a device's removal found no row, so that removals signed by minted keys write nothing. An account's removals have a limit of their own, 4 and then one every 30 s, because a new key passes the device's limit. A check-in for that device, or for that account, signed at or before the removal, or received before it was applied, is refused with `409 removed`. So a removal wins over a check-in that was already waiting on Discord, and over a replay of an older one.

- **Sign out** in the app removes the whole account before it revokes at Discord. The page holds no token at sign-out, so it removes its own device (The web page). The app deletes the local files and shows signed out before either call. Discord's revoke already ends the account's sign-ins on its other devices, so removing their rows matches it. If the service cannot be reached or refuses the token, the app removes this device alone, and expiry covers the rest. A sign-out that Discord forces (`invalid_grant`) removes this device alone.
- **The switch** "List this device for Discord friends" in Settings, turned off, removes this device and stops checking in. The app waits for a check-in in flight before it sends the removal.
- **Expiry does the rest.** A device that is lost, a browser whose storage was cleared, an app that could not reach the service at sign-out: each row goes within 8 days of its last check-in.
- **What removal does not do.** It takes the key out of the directory. A friend who already holds the key, from an earlier answer or a shared room, keeps it, and their lobby still asks this device, which still answers a friend. The switch stops new friends from finding the device. It does not hide it from friends who met it. The copy says so.

## Rate limits

| Limit | Where | Value |
|---|---|---|
| Per IP | The zone's WAF rule, widened from `/v1/pass` to every path under `/v1/` | 10 requests in 10 s, then blocked 10 s (today's rule) |
| Per account, check-ins | The object, in memory, after `/oauth2/@me` and before the friends list is read | 4, then one every 5 minutes, the app's own clock. At most 4,096 accounts remembered, oldest dropped. A restart of the object forgets it, which gives 4 more (measured). |
| Per device, removals | The object, in memory | 4, then one every 30 s |
| Per call | The Worker | One body of 2,048 bytes, two calls to Discord with 5 s each, a friends list of 1 MiB and 1,000 friends, 128 devices answered |

A refused check-in is `429 slow_down` and costs one call to Discord, as a refused pass does. The app checks in when the lobby opens, at most once in 5 minutes, with the friends list it already reads on that clock.

Free-plan ceilings, with the limits above. A lookup reads 2 rows per friend asked about, listed or not (measured: 2,000 for 1,000 friends, 2,099 with 50 listed). A listed friend reads more: 1,000 friends with 4 devices each read 11,001 (measured on the built route). One account can cause at most 292 check-ins a day (4, and 288 at one every 5 minutes), so at most 0.6 million rows read of the day's 5 million with unlisted friends, and about 3.2 million in the worst case of 1,000 friends who are all listed 4 times. A check-in writes 2 rows the first time on a UTC day and none after that, and up to 4 for a new key at the cap, so an account that mints a key for every check-in writes about 1,200 rows of the day's 100,000. The first draft's limit of one every 30 s let one account pass 5 million reads. That is why the refill is 5 minutes. The Worker's own 100,000 requests a day is the first ceiling a flood from many addresses reaches, and it would stop passes too. That risk exists today.

## The app's side

- **When.** While signed in with a pass in date and the switch on: at sign-in, and when the lobby opens, at most once in 5 minutes. A failed check-in keeps what the app has and tries again on the same clock. `429` and `5xx` wait at least 5 minutes.
- **Where the keys go.** `friends.json` gains a third list per friend, `listed`, beside `devices` and `heard`: at most 4 keys, replaced whole by each answer, emptied for a friend the answer leaves out, unless the answer holds 128 devices and so may have been cut for room. No key is in two lists: a key in `devices` or `heard` is left out of `listed`. A build without the field ignores it and drops it when it saves, which costs only the next check-in. This adds a field and changes none. The last stable release, v0.4.0, has no `friends.json` at all, so the downgrade check has nothing to load here yet.
- **The book.** A friend keeps 8 devices in the link's book: vouched first, then listed, then heard. Listed keys rank above heard ones because the service saw them within 8 days and a heard key can be old. The book drops its oldest entry (`note_device` evicts index 0), so `book_of` must insert in the reverse order: heard, then listed, then vouched. Inserted the other way, a probe kept 0 of 8 vouched keys.
- **The round.** The lobby asks at most 512 devices a round, and today `FriendBook::devices()` takes the first 512 of a hash map, so with more keys than that it cuts whole friends at random (a probe asked 64 of 1,000 friends). Each dead key also holds one of 32 ask slots for 6 s: with 8 dead keys for each of 64 friends a round took 96 s, and a live friend showed after 12 to 84 s. So the app PR ranks the round: every friend's best key before any friend's second, vouched before listed before heard, and a key that answered in the last round first. The directory's cap of 4 and its latest-first cut keep the dead keys few. A test with 64 friends of 4 dead keys each must show a live friend inside one 60 s round.
- **A listed key that asks is kept.** Today `learn` fires only for a key the book lacks, so a listed key that proves itself by asking would be forgotten when the directory next leaves it out. The app PR saves it as heard, and takes it out of `listed`.
- **First contact.** Bix checks in and gets Ada's key. Bix's lobby asks Ada's device. Ada's link checks Bix's pass against the connection's key and Ada's own friends list, answers, and saves Bix's key as heard (`FriendLink::learned`). Ada needs no check-in of her own for Bix to see her room, only a listed device.
- **The new-device notice keeps its meaning.** A listed key vouches for nothing, exactly as a heard key. Only a room this app hosted moves a key into `devices` (`note_device`). So the first walk-in from a listed device still raises "joined from a new device", which stays the tripwire against a forged or stolen pass.
- **The directory admits nobody.** `Gate::enter`, the door list and `VerifiedPass::of` do not read `listed`. A host lets a friend walk in on a valid pass for the connection's own key and an id on its own friends list, as today. A wrong key from the directory gets a wrong device dialed, and that device cannot answer as the friend without the friend's pass for its own key.
- **Limiter class.** A key is counted with the friends' limiter only once the answerer's own book holds it. A friend's brand-new key, a browser's above all, is in the answerer's book only after the answerer's next check-in. Until then it shares the strangers' limiter and slots, as any new device does today: under a flood of 1,040 minted keys a first-contact ask went unanswered. The directory does not close that gap. It narrows it to the time until the answerer's lobby next opens.
- Nothing logs a token, a pass, a Discord id or a key. The webview gets no key, as today.

## The web page

Status: built on 2026-12-29 as designed here. "As built" says what the design left open. The owner asked for it on 2026-12-28: "can we make it so that the webclient can use discord auth and have a friends list? I'd like to be able to have people who want to use the webclient exclusively can still join easily with friends". It builds on the page's sign-in (`discord-friends.md`, Sign in on the invite page) and reverses two of its choices: the page now asks Discord for the friends list, and it offers sign-in with no invite in the link.

### What the visitor sees

The page at `https://audiomosh.party/join/` has these states. Today sign-in exists only with an invite in the link (`main()` in `signin.js` returns when `#invite` is hidden), so the first two are new.

| Link | Signed in | What shows |
|---|---|---|
| No invite | No | **Get AudioMosh**, as today, and **Sign in with Discord to see friends' rooms** with what signing in shares. |
| No invite | Yes | The **Friends** list, and Sign out. |
| Invite | No | As today: the invite's row with its sign-in offer. The sharing sentence is the new one. |
| Invite | Yes | As today, and the **Friends** list under it. |

The **Friends** list holds the Discord friends whose AudioMosh answered. A friend in a room shows as that room with its headcount, and **Listen** where the host lets friends walk in. A room the visitor cannot walk into says **Ask for an invite link to join.** A friend with AudioMosh open and no room shows as open. A friend who did not answer is not shown, as in the app.

- **Listen** loads the listener and joins that room in the browser, listen only, with no link and no knock.
- **Look again** asks the same devices again. It is off for 20 s after each round, the app's own gap between rounds, and a friend who answered keeps showing for three rounds without an answer. A friend's app answers a device 4 times and then once in 15 s, so presses closer together would make live rooms vanish (a probe pressed every 5 s and lost the room on the sixth).
- **Find new friends** runs the sign-in window again, which is the only way the page learns of a friend who listed after the last sign-in (see The token). Expect Discord's Authorize screen each time.
- **Sign out** removes this browser from the directory and forgets everything the page kept.

Every control that asks Discord for the friends list shows the sharing sentence beside it: the sign-in offer, **See friends' rooms** and **Find new friends**. One source holds the sentence for the row, the waiting screen's offer and these.

### The flow

```mermaid
sequenceDiagram
  participant P as Page
  participant D as Discord
  participant A as api.audiomosh.party
  participant H as Ada's app
  P->>D: sign in (identify relationships.read), code for token
  P->>D: who am I, and my friends (names)
  P->>A: POST /v1/pass
  P->>A: POST /v1/directory (files this browser's key)
  A-->>P: Ada: [device keys]
  P->>P: drop the token, keep Ada's name, id and keys
  P->>H: friend link ask over a relay, with the page's pass
  H-->>P: in a room, 3 of 16, walk in: yes
  P->>H: Hello with the pass, no invite, listen only
  H-->>P: Welcome
```

### The token

The Discord token lives only inside `exchange` in `site/join/signin.js`, as today. The pass comes first, as today, and the sign-in result does not wait for what is new. With the token still in that one closure, and only once the sign-in record has been stored and read back, two more calls run: `GET /users/@me/relationships` for the friends' names, and `POST /v1/directory`. Each has the 10 s limit of every request there. A failure of either leaves the visitor signed in with no friends list. Then the token is dropped. No refresh token is kept, for the reasons `discord-friends.md` gives.

The check-in waits for the stored record because a browser that refuses storage shows no Sign out: checking in first would file a key nobody could remove (a probe with storage refused showed the page signed out after the service calls).

So the page cannot check in again by itself. What follows from that:

- The friends the page knows are those listed when it last signed in. **Look again** needs no token: it asks the device keys the page kept. **Find new friends** runs the sign-in window again. The page sends no `prompt` parameter, so Discord shows its Authorize screen each time, and the window ends on "Done. You can close this window." `prompt=none` stays unused: it is untried, and a refusal would need its own path.
- This browser's row in the directory lasts 7 to 8 days from the last sign-in. The page's pass lasts 7 days, and a pass out of date already asks the visitor to sign in again.
- Reading is still listing. The page has no way to read the directory without filing its key, as the app has none.

**The scope.** Every entry goes through the one `window.moshPage.signIn()`, which takes one press at a time.

- A new sign-in, **See friends' rooms** and **Find new friends** ask for `identify relationships.read`.
- **Sign in again**, which renews a pass out of date, asks for the scope the record holds. It never widens.
- Discord may grant `identify` alone. `tokenFrom` already takes that, and the page signs in with `friends_scope` false.
- Discord may instead refuse the whole request with `invalid_scope`. A probe of the real script with the wider scope then showed "Discord sign-in did not work. Try again." and nobody signed in. So on `invalid_scope` the page remembers, for this page load, to ask for `identify` alone, and says "Discord did not share your friends list. Sign in again to go on without it." The next press signs in as today, and until the page is loaded again it does not offer **See friends' rooms**, which could only ask for `identify`: that line stands in its place. The app does the same in one go, but the page's first window is gone by then, so it takes a second press. Which of the two Discord does is not known: nobody has tried a real account.

### What the page keeps

`localStorage`, origin `https://audiomosh.party`:

- `audiomosh.web.discord` gains `friends_scope`, true when the token answer's `scope` names `relationships.read`, whether or not the friends read then worked. The record keeps `v: 1`. `readRecord` checks the fields it knows and ignores others, so an older cached script still reads the record and nobody is signed out. A record without the field reads as false. An older script that renews writes the record without the field, so that visitor is offered **See friends' rooms** once more. A signed-in visitor without the scope sees **See friends' rooms**, which runs the sign-in window with the wider scope.
- `audiomosh.web.friends`, new: `{ v: 1, friends: [ { id, name, devices: [hex] } ] }`, only for friends the directory listed, at most 128 devices in all and 4 a friend, each field checked on every read as `mosh_core::directory::parse_answer` checks it. The friend's Discord id is there because an answer is believed only when its pass names that id.

The friends record lives only beside a sign-in. Every read of it first reads the sign-in record, and deletes the friends record when there is none or its pass is out of date. A probe showed why: with a pass out of date the page shows signed out with no Sign out button, and a tab still running an older script signs out without knowing the new record.

Not kept: the token, the whole friends list, pictures, and what any friend answered. The record's order does show which keys answered last, since they and their friends move to the front so that the next round asks them first.

### Reaching a device from a browser

A browser has no UDP and no address lookup. It reaches a device only through a relay URL it is given, and the page's CSP allows exactly n0's four relays. The directory gives keys and no relay.

The page dials a listed key with all four allowed relays as its address (`member_addr` in `web/listener/src/relay.rs`, which a room's search for a new host already does). A device homed on one of the four answers. One homed elsewhere cannot be reached, as a ticket naming another relay is refused today. The app uses iroh's default relays, which are those four.

Not chosen: storing a relay beside the key in the directory (one more stored fact, stale when the device moves), and iroh's DNS lookup from the page (a new host in `connect-src`, and n0 would see which keys each visitor looks up).

**Proven by a probe** on 2026-12-29: headless Chromium, the wasm listener with a throwaway export, three local relays and a patched `mosh`.

| Case, with two relays allowed | Runs | Answered | Median ask |
|---|---|---|---|
| Device homed on the second relay, new endpoint | 9 | 9 | 55 ms |
| Device homed on the first relay, new endpoint | 9 | 9 | 57 ms |
| One allowed URL dead, device on the other | 10 | 10 | 48 to 56 ms |
| Unknown key, a key homed on a third relay, a device that quit | 3 each | 0 | never fails early: waits the whole limit (iroh's own is 30 s) |

The ask passed `hear_answer`, a stranger's pass was closed in 46 ms, and a join on the host's key got `Welcome` in about 50 ms and played audio. These are localhost relays, so real ones add network time. What it changed: a device that is not there costs the whole wait, so the round below asks many at once with a short limit, and shows each answer as it comes.

### Asking and joining, in the listener

`web/listener` gains what the page needs. All of the rules are `mosh-core`'s, which the crate already compiles:

- **Ask.** On `audiomosh/33`: one bidirectional stream, the ask frame with the page's pass, one frame back. The answer goes through `friend::hear_answer` with the key that was dialed, `pass::SERVICE_KEYS` and "is this id in `audiomosh.web.friends`". A wrong pass, a pass for another device, a stranger's id, or a bad frame is no answer. At most 128 devices a round, 32 at once, 4 s each, and each answer shows as it arrives. Devices that answered last time are asked first: the page moves an answering key to the front of its friend's list in `audiomosh.web.friends`. So a round with every key dead takes 16 s, and a live friend who answered before shows in the first batch. (The probe's 8 at once and 6 s made a live friend behind 16 dead keys wait 12 s.) The page asks when the list opens and on **Look again**, not on a timer. It holds no watch (`audiomosh/34`).
- **Settle.** `friend::settle` turns the answers into rooms, as in the app: a room shows **Listen** only when its host is a friend who answered, hosts that room and says yes. A guest's answer names its host by tag only.
- **Join.** A second entry beside `join(ticket, …)`: `join_friend(host key, …)`. It dials the host's key on the relays allowed, sends `Hello` with the pass, `listen_only` and no invite (`RoomTicket::on_key`). The host's gate decides again. A host that will not take it closes at once with close code 1 and no frame (25 to 67 ms in the probe), the same close an unknown invite gets, so a join on a key reads that close as "This room is not letting friends walk in."

The app's side needs no change. It answers a friend's ask from any device, saves the page's key as heard, and its gate walks a friend in on a pass for the connection's own key.

### What changes on the page

- `site/join/signin.js`: scope `identify relationships.read`. Discord may refuse `relationships.read` and still grant `identify`, as the app's sign-in allows for: the page then signs in as today with `friends_scope` false. The two calls in `exchange`. Sign-in offered with no invite. `Sign out` forgets locally at once, whatever the network does, and sends the removal of this device (`POST /v1/directory/remove`, signed with the page's key, which sign-out keeps, and no token). If that call fails, the row runs out in 7 to 8 days, and the page says so. Unlike the app's sign-out it removes this one device, not the account: the page holds no token by then.
- `site/join/index.html`: the list, and the copy. `site/stage.sh` lists any new file.
- `web/www/listen.js`: a second entry for a join with no ticket. It can be newer or older than a cached `index.html` or `signin.js`, so each side treats what the other offers as optional.
- No change to the CSP: `discord.com`, `api.audiomosh.party` and the four relays are already in `connect-src`.
- No change to the Worker: `/v1/directory` and `/v1/directory/remove` already answer `https://audiomosh.party` as `/v1/pass` does, and the zone's rate limit covers `/v1/`. A rate-limited answer has no CORS header, so the page sees a failed fetch and treats it as "try later".

The copy, signed out, replacing "AudioMosh sees your Discord account, name and picture, and no friends list":

> AudioMosh sees your Discord account, name, picture and friends list. It uses the list to find friends who use AudioMosh, and keeps their names in this browser, not on a server. Its sign-in service keeps this browser's AudioMosh key for about a week so those friends can find you. The host of a room you join sees your Discord account. Sign out to remove it.

The copy says nothing of an IP address, unlike the app's. The browser build has no IP transport (`web/listener/src/relay.rs`): everything goes through a relay, and the page's own hint carries no direct address. A friend who dials the page's key reaches it through the relay and learns no address. The relay sees the visitor's address and which keys the page dials, as it already does when the page listens.

### What is new to weigh

| What | Before | Now |
|---|---|---|
| A script at the origin (a bad deploy of any page there) | Could take a visitor's pass, name and id with no click (`discord-friends.md`, What this costs). | It can also read the names, ids and device keys the page kept. To read a visitor's whole friends list it must run the sign-in window, which takes the visitor's click on Discord's Authorize screen, or none if Discord honors a `prompt=none` the script adds for an account that already agreed. That is untried. Only the owner publishes to the origin, and the CSP allows scripts from `'self'` alone. |
| `localStorage` | The page's key, pass, name and picture ids. | Also the names, Discord ids and device keys of friends who listed. Anyone with the browser profile reads them. |
| The directory | App devices. | Browser keys too. A browser that clears its storage leaves a dead key for 7 to 8 days, which costs each friend's lobby one 6 s ask a round. The cap of 4 an account bounds it. Sign out removes it. |
| A friend's app | Asked by apps. | Asked by pages, through a relay for the whole ask. The limits on asks are per key and unchanged. A page's new key starts in the strangers' limiter class, as any new device. |
| The host | Sees "joined from a new device" for a new app install. | Sees it each time a browser has a new key. The notice is still true. |
| Discord | `identify`. | `relationships.read`, which Discord documents as needing approval and which has been tried on the app with the owner's account only (`discord-friends.md`, Open risks). If Discord refuses it to the page, the page works as today. |

### Proof

Chromium e2e in `web/test/friends-e2e.cjs`, on the rig of `signin-e2e.cjs`: a stand-in Discord that serves relationships, the Worker's real code in workerd with its Durable Object and the vectors' test key, a local relay, and a patched `mosh host` whose account lists the page's account as a friend and lets friends walk in. The patch also calls `FriendLink::set_walk_in_open`: `mosh` itself answers "walk in: no" even when its gate walks friends in. The test files each peer's key in the directory with the peer's own key and a stand-in token, as the app would. Four cases: the page signs in with no invite, shows the host's room, and **Listen** joins it and plays its tone, and the sound goes on while the page asks again; a host with walk-in off shows no **Listen**, and a host whose gate takes nobody refuses the join in words; Discord withholds or refuses the friends list and the page still signs in; and **Sign out** takes the page's key out of the directory.

Not provable here: a real Discord account on the page, Firefox, Safari, and n0's relays.

### As built

- **One endpoint.** A relay hands a key's packets to the newest connection of that key alone (`iroh-relay`, `Clients::register`). An ask round from a second endpoint would cut off a room the page is listening to, so a visit and a round share one (`web/listener/src/uplink.rs`). A test build with two endpoints got 2 audio frames in half a second while it asked. A browser's other tab cannot share it, so a tab does not ask while another listens (Web Locks), says so, and ends its round when another tab starts to listen.
- **Who is asked first.** An answering key moves to the front of its friend's list, and that friend to the front of the record. A round takes every friend's first key before any friend's second.
- **A new sign-in.** Another account's friends are deleted at once, and so is the list of a token without `relationships.read`. The same account's list stays until a new one comes, so that a rate-limited **Find new friends** does not empty it.
- **A token without the list** checks in with nothing: the answer would name nobody, and the page is asked by no one.
- **The name.** **Listen** joins under the name last typed in this browser, else the Discord name, cut to what a room takes.
- **A full room** reads **Ask for an invite link to join.**, as any room the visitor cannot walk into. The app says **Room is full**.
- **The copy of a join on a key** names no link: "That friend is not hosting a room now.", "The host changed. Look again.", "Your friend's room could not be reached. Look again." and "The host needs a newer version of AudioMosh. Ask your friend to update it."

## Threat model

| Who | What they get | What stops them |
|---|---|---|
| A stranger with no token | Nothing. Every route needs a device signature, and a check-in needs a token of our application. | |
| A signed-in stranger (no friend of yours) | Nothing about you. Their friends list does not hold you, and the request cannot name you. | |
| A Discord friend you would not give your IP to | Your device keys for 7 to 8 days after each check-in. With one, they can dial your friend link while your lobby is open or you are in a room: your app answers them, as it answers any friend, and iroh shows a connected peer your addresses. | Before, only a friend from a shared room held your key. Now any Discord friend who signs in does. The switch in Settings, and unfriending on Discord. A relay-only lobby endpoint would hide the addresses and is not built. |
| A friend you removed on Discord | The keys they read before. A device key is permanent. | Nothing new: the same holds for a room you shared. Keys that change per room would end it. `docs/discord.md` (What the join code gives away) leaves them for later. |
| Someone with your Discord token for AudioMosh (a copied `discord.json`) | They file their own key under your account and read your friends' keys. Your friends' lobbies then ask their device. | They can already take a pass for their key from `/v1/pass` and walk in as you. Hosts see the new-device notice. Sign out: it removes every row of the account, theirs included, before it revokes the token. Removing AudioMosh under Authorized Apps alone leaves their rows until they expire. |
| A read of the store alone (an export, a Cloudflare insider, a legal demand to Cloudflare) | The number of rows, which rows share an account hash, and expiry dates. | Hashes and sealed keys need the seed. |
| A write to the store alone | They can delete rows. A row copied under another account, another device hash or a later date does not open. | The seal's associated data. Deleting only hides friends for a while. |
| The store and the signing seed | For any Discord id they try: whether it was listed in the last 38 days and its device keys. | Nothing. With the seed they can forge any pass, which is worse. |
| A malicious deploy of the Worker | Tokens and friends lists in flight, as today, and the rows above. It can answer with keys of its choice. | The deploy path of `services/api/README.md`. A false key gets the asker's pass sent to a wrong device, which then knows the asker's Discord id and address. It admits nobody anywhere. |
| A friend who polls | The day a device of yours first checked in and the day it last did. | Expiry rounded to a day. |
| A modified client | It reads friends' keys and removes its own row at once. | Nothing. Its friends accepted it on Discord, and it could keep the keys anyway. |
| A flood | Spent Discord calls and Worker requests. | The limits above. |

**What Discord's policy asks.** The Developer Policy says not to use friend data "to profile Discord users... or their relationships". The service keeps no relationship: it stores rows a user filed about themselves, and reads a friends list only to answer its owner. Data about friends who never used AudioMosh passes through memory for one request and is not stored. The token already goes to this service for a pass. The owner should still weigh this, as `discord-friends.md` says.

## What the copy must now say

"AudioMosh has no server that stores anything" stops being true. Every place that says so changes in the PR that turns the check-in on:

- `README.md`, line 3: "No bot and no server" becomes "No bot, and no server carries your audio". Add one sentence: signing in with Discord files your device's key with AudioMosh's sign-in service for up to 7 days so friends can find you.
- `services/api/README.md`: "The service stores nothing: it has no KV, D1, queue or log" becomes what is stored, where and for how long, with the routes and the 30-day history. "The Worker has no storage, so it cannot count requests" (Before the first deploy) changes with the WAF rule.
- `services/api/src/index.ts`, lines 1 and 7: "one stateless endpoint" and "It stores nothing and logs nothing".
- `ARCHITECTURE.md`: the opening ("The one service is the pass service"), Passes ("It has no storage … so it knows no users"), The friend link ("That would take a directory … none is built") and Persisted files (`listed`).
- `docs/discord.md`: "The service stores nothing", "no server holds one" under Who shows, and "Two friends who never shared a room do not see each other yet". Add the hand check below.
- `docs/design/discord-friends.md`: "The service stores nothing", "The service is small and stores nothing" and the rejected "server that holds friends, presence and room addresses" get a pointer here. That alternative stays rejected: this is keys only.
- `docs/design/invites.md`, goal 4: "No central server of our own".

Settings, **Discord**, **Account**, signed in:

> **List this device for Discord friends** (switch, on)
> While this is on, AudioMosh keeps this device's AudioMosh key with its sign-in service, filed under a scrambled form of your Discord account, for about a week at a time. Your Discord friends who use AudioMosh can get it, so their app can find yours and show you in their lobby. With it they can also learn your IP address while AudioMosh is open, as anyone in a room with you can. Nothing else is kept: no name, no friends list, no rooms. Turn this off or sign out to remove it. Friends whose app already met this device can still find it. Backups at our host can hold the scrambled entry for 30 more days.

Signed out, under what signing in shares, one more line: "AudioMosh's sign-in service keeps this device's key for about a week so your friends can find you. You can turn that off."

## Alternatives rejected

| Option | Why not |
|---|---|
| Publish the key through Discord (a profile field, a message) | No API for it with these scopes. |
| Let a caller ask for ids it names | A guess oracle: anyone signed in could test whether an id uses AudioMosh. |
| Store plain Discord ids or plain device keys | A read of the store would list who uses AudioMosh and hand out dialable keys. |
| List at every `POST /v1/pass` | Old builds would be filed without the new copy, and a user could not have a pass without a row. |
| A read-only lookup beside the check-in | One more route for the same proof. It would not stop a lurker either way ("Who may read"). |
| A cap of 8 devices an account, as `friends::MAX_DEVICES` | Dead browser keys would fill it, and each costs every friend's lobby a 6 s ask a round. |
| A separate secret for the hashes | One more hand step and one more way to be misconfigured, for no gain: whoever reads the seed forges passes anyway. |
| Presence on the service (who has a room open) | It would store who is online. The friend link already answers that between two apps. |

## Implementation plan

Each step is one PR.

1. **This design.** Docs only.
2. **The Worker.** The `Directory` object and its migration in `wrangler.jsonc`, `POST /v1/directory`, `POST /v1/directory/remove`, tests under workerd with Discord as a stand-in, the probe's new questions, `services/api/README.md`. The CPU time of a check-in is measured again here, on the real code, before the route ships (Open risks). Rebased on the web sign-in session's CORS change, whichever lands first.
3. **`mosh-core`.** `listed` in `friends.json` with its fixture, the request message and the answer's parser with their limits.
4. **The app.** The check-in on the friends-list clock, the remove at sign-out, the book's order and the ranked round with their tests, the switch and its copy, and the README, `ARCHITECTURE.md` and `docs/discord.md` changes above.
5. **The web page's friends list.** "The web page" above: first the relay probe, then the listener's ask and join, then the page.

By hand, for the coordinator before step 2 deploys: change the WAF rate limiting rule `8d384db226d4436594588940f257bef2` to match `starts_with(http.request.uri.path, "/v1/")` on `api.audiomosh.party`.

## Hand check for the owner

Nobody can run this with test accounts. It takes two people, A and B, friends on Discord, who have **never shared a room**, each on the development build with a fresh config folder.

1. Both sign in. Settings shows the switch on, with its text.
2. Both sit in the lobby. Within two minutes each rail shows the other with **Has AudioMosh open**. Before the directory this never happened without a shared room.
3. A hosts a room. B's rail shows **A's room** with **Join**. B presses it and is in, with no link and no knock. A sees that B joined from a new device.
4. B leaves and turns the switch off. A still sees B, because A's app already met B's device. That is expected.
5. A third friend C, who has never shared a room with B, signs in now with a fresh config folder. C does not see B. B turns the switch on. Within 5 minutes of C's next lobby open, C sees B.
6. B signs out. C signs out and in again with a fresh config folder. C does not see B.
7. With a person D who is no friend of A on Discord: D never shows for A, and A never for D.

## Decisions for the owner

1. **On by default.** Decided 2026-12-29: on. Recommended: the switch is on for every sign-in, old and new. Signing in is already the act of wanting friends to find you, and only testers have signed in so far. The other choice is off until the user turns it on, which keeps the first-contact problem for everyone who does not find the switch.
2. **Any Discord friend can get your device key** while you are listed, and with it your address while your app is open. Recommended: accept, say it in the copy, and build the relay-only lobby endpoint later.
3. **The switch does not hide a device from friends who already met it.** Recommended: accept and say it in the copy. Hiding from them is a different feature: the friend link would have to stop answering.
4. **30 days of recoverable history** at Cloudflare for a scrambled row. Recommended: accept and say it. KV would avoid it and costs the limits in "Where".

## Open risks

- **CPU on the free plan.** A Worker request gets 10 ms of CPU there. A prototype measured workerd's process CPU on this machine, averaged over 300 requests, for a check-in with 1,000 friends in a 0.52 MiB list: 5.5 ms with none listed, 5.8 ms with 50 devices answered, 7.7 ms with 250, 15 ms with 1,000 and 34 ms with 8,000. A 3.9 MiB list with 50 answered took 12 ms. So the caps are 1 MiB and 128 devices answered, which lands near 7 ms here. This is a local stand-in for Cloudflare's CPU, and it leaves out TLS, `/oauth2/@me`, the call to the object and a cold start. Step 2 measures the real route. If it does not fit, the choices are lower caps or the paid plan at 5 dollars a month.
- **Discord's limits.** Each check-in is two calls to Discord from Cloudflare's addresses, where today's pass is one call in 7 days. The rate of `GET /users/@me/relationships` per token is not documented. The 5-minute clock and the per-account limit keep one user slow. A shared-address ban by Discord would stop passes too.
- `relationships.read` still needs Discord's approval on paper (`discord-friends.md`, Open risks). Without it the directory answers nobody.
- Nobody has run two real accounts through it. The hand check above is the proof.

## What the review changed

Four independent reviewers attacked the first draft on 2026-12-28, each with runs: a sketch of the routes in Node, tests against the real engine, and a prototype of the object under workerd. What they proved, and what this draft does about it:

| Finding | Change |
|---|---|
| A check-in waiting on Discord wrote its row after a removal had succeeded. | The `removed` table: removal wins for 10 minutes. |
| A user could not remove keys that a token thief filed, and 8 minted keys evicted the real device. | Account-wide removal, called at sign-out before the revoke. |
| After a seed change, removal missed old rows, which the old seed still opened. | The check word: a new seed wipes the table. `K` follows the seed, not `PASS_KEY_ID`. |
| A store writer could copy a row inside one account under a new hash and a far date. | `device` and `expires_ms` join the seal's associated data. |
| A captured check-in replayed with another token moved the device to that account. | The signature covers the token's hash. |
| "Nobody lurks" was false: check in with a throwaway key, read, remove. | The claim is gone. |
| "A caller cannot tell when a friend checked in" was false: the row's disappearance told the minute. | Expiry rounded to a UTC day, and the claim says what is still learned. |
| The switch did not hide a device from a friend who held its key (real `FriendLink`), so hand check step 4 failed. | The switch is named for what it does, the copy says so, and the hand check uses a third friend. |
| A friend's new key still starts in the strangers' limiter. | The claim that the directory closes that gap is gone. |
| The lobby's round cut whole friends at random past 512 keys and slowed under dead keys. The book's insertion order dropped vouched keys. | The cap of 4, the latest-first cut, the ranked round and the stated insertion order, each with a test in the app PR. |
| A listed key that asked was never saved. | It is saved as heard. |
| A statement takes 100 parameters. | One JSON parameter. |
| A lookup reads 2 rows a friend, so one account could pass the day's reads at one check-in every 30 s. | One every 5 minutes. |
| 10 ms of CPU is missed at 1,000 listed friends or a 4 MiB list. | Caps of 1 MiB and 128 devices answered. |
| Three "stores nothing" lines, a dangling reference, 2,884 not 2,880, two `MAX_FRIENDS`. | Fixed above. |

What held: neither a pass request's signature nor a removal's works as a check-in. First contact by an ask works today (`a_friend_who_asks_first`). `mosh-core` checks for `wasm32-unknown-unknown`. The object, its migration, its index and an alarm run under the service's vitest setup.

Not run by anyone: real Discord, a deployed Worker, the deploy token's permissions for a Durable Object, and CORS.
