# Listen to a room from a web page

Status: signed off by the owner on 2026-12-22, with the answers under "What the owner decided". Being built in the four steps of "Implementation plan". A spike in `prototypes/web-listener/` proved the risky part.

## The problem

A friend who clicks an invite link without AudioMosh installed gets a page of downloads. To hear the room they must install an app, open it past Gatekeeper or SmartScreen, and join. Many friends only want to listen for an evening.

![The invite page today: Open AudioMosh and the downloads](web-listener/join-today.png)

*The invite page today, with an invite in its link: it can only open the app or point at the downloads.*

The owner asked for a web interface that is listen only. The native app stays the only way to host or share.

## Goals and non-goals

Goals:

1. A friend clicks the invite link, presses **Listen in the browser**, and hears the room in about a second, with nothing installed.
2. The page sounds as good as the app: the same Opus stream, the same 200 ms buffer, no more dropouts than a native guest on the same path.
3. The page works in current Chrome, Edge, Firefox and Safari on a computer.
4. Nothing on the wire changes for anyone who does not use the page, and the host stays the only judge of who gets in.

Non-goals, for this design and its first build:

- Sharing, queueing, hosting, YouTube fetching, room control, lasers, reactions and typed words. The page sends only `Hello`, `Subscribe`, `OwnDelay` and a leave.
- Phones. The page may work there, but nobody has tested it, and a locked phone stops Web Audio (see "Not measured").
- A server of our own, besides an optional relay.

## The answer from the spike

**Yes.** A page built from iroh's browser build joins a room hosted by the unchanged `mosh` CLI with a real `mosh2` ticket and plays its audio. QUIC datagrams cross the browser relay. It needed no change to the wire protocol, `mosh-core` or the engine: the spike compiles `mosh-core` and the engine's `ticket.rs` to WebAssembly as they are. The spike's `iroh = "1.6"` resolved to iroh 1.7.0; the host ran the app's 1.6.0.

The page:

1. Reads the ticket from the URL fragment and keeps it in memory.
2. Loads a 32-byte key from `localStorage`, or makes one.
3. Binds an iroh endpoint whose only path is a relay (the browser cannot send UDP).
4. Dials the host with ALPN `audiomosh/30`, sends `Hello`, waits for `Welcome` (or `Knocking`, then `Welcome`).
5. Sends `Subscribe` with the stage's keys, and again whenever the stage changes.
6. Parses each datagram with `mosh_core::wire::parse_datagram`, decodes the Opus frame with WebCodecs' `AudioDecoder`, and hands the samples to an `AudioWorklet` that holds a 200 ms buffer.

![The spike page playing a room's tone](web-listener/page.png)

*The spike page in headless Chromium, 120 s into a clean trial: 180 ms buffered, 0 missing, 0 stalls, 11 ms round trip to the host through the local relay.*

Two findings shape the design:

- **The relay checks the URL the browser dialed.** A browser client signs the relay's challenge for the relay URL it dialed (relay handshake v3), and the relay checks that against its own `relay_urls` list. Native clients authenticate from the TLS session instead, so they never hit this. A relay reached through a proxy or another port must list each URL, or every browser is refused with "signature invalid". Our own relay must list its public URL.
- **The invite page's Content Security Policy blocks the listener.** `site/join/index.html` allows scripts from `'self'` and no connections. WebAssembly needs `'wasm-unsafe-eval'` in `script-src`, and the relay needs `connect-src` for its `wss:` and `https:` URLs (see "Security").

## Measurements

### Method

Everything runs on one Linux machine, in a private PipeWire with three null sinks, so no sound reaches a speaker:

- A tone app plays into `mosh-null`: a 440 Hz pilot, plus a 10 ms 3 kHz click every second.
- `mosh host --publish app:spike-tone` shares it, with its home relay forced to a local `iroh-relay` (TLS on `localhost:3443`).
- The web listener: the spike page in Playwright's headless Chromium 159, its audio routed to `mosh-web`.
- The native listener: `mosh join` with the same relay and no direct paths (`MOSH_SPIKE_RELAY_ONLY=1`), playing to `mosh-native`. That forces it through the relay the way the browser must go. A native guest at home would usually go direct.
- One recorder takes all three monitors in one 3-channel file, so one clock times every click.
- `harness/analyze.py` finds each click in each listener's channel and matches it to the source click: that difference is the end-to-end delay. A dropout is the pilot falling below half its level for any span, with spans under 30 ms apart merged. Time to first sound ends at the first pilot in the listener's channel. For the app it starts at process launch; for the page, at page load, on the same wall clock.

Two link conditions, alternating clean, rough, clean, rough, 5 trials each, 120 s per trial:

- **Clean:** both listeners and the host dial the relay directly.
- **Rough:** every relay connection runs through `harness/relay-link.py`, a userspace link model (this kernel has no `netem`). Each TCP read waits 20 ± 5 ms; 0.5% of reads stall 150 ms; 0.05% stall 600 ms. A frame crosses it twice, host to relay and relay to listener. The relay runs over TCP, so a stall delays everything behind it in order, as a congested Wi-Fi or mobile uplink does. The model is a stand-in, not a measured path.

The host and both listeners use the same relay, so the comparison is web against native on the same path, not web against a native guest's usual direct path.

### Results

Five clean and five rough trials of 120 s, alternating. Each cell is the median of the trials' own values, with the lowest and highest trial in brackets.

| | Web page, clean | App, clean | Web page, rough | App, rough |
|---|---|---|---|---|
| End-to-end delay, ms | 270.5 (261.1 to 274.5) | 263.8 (263.4 to 264.1) | 462.5 (453.2 to 467.8) | 308.9 (307.9 to 310.1) |
| Time to first sound, ms | 421 (409 to 432) | 350 (283 to 351) | 938 (909 to 954) | 689 (644 to 788) |
| Dropouts per minute | 0 | 0 | 3.6 (1.6 to 4.2) | 4.1 (2.6 to 5.7) |
| Silence per minute, ms | 0 | 0 | 990 (471 to 1228) | 1646 (865 to 1861) |
| Longest dropout, ms | none | none | 401 (398 to 407) | 411 (402 to 421) |
| CPU, % of one core | 15.0 (13.9 to 17.7) | 3.3 (3.1 to 3.9) | 14.6 (12.1 to 19.3) | 3.4 (2.8 to 4.4) |

The page's time to first sound runs from page load. The app's runs from process start. The page's CPU is all of headless Chromium; the app's is the `mosh join` process.

`harness/summary.py` prints this table and draws the chart from a series folder.

![End-to-end delay, time to first sound and dropouts for the web and native listeners](web-listener/measured.svg)

*On a clean relay path the page is 7 ms behind the app (270.5 against 263.8 ms) and starts in 421 ms. On the rough link its delay climbs to 462.5 ms, for somewhat less silence than the app.*

### What the numbers mean

- **Delay on a clean path.** Most of it is the 200 ms buffer, which both players hold. The page starts playing once 10 frames are queued, so it plays 180 ms behind the newest frame. Then come one 20 ms Opus frame, the host's capture, the relay (11 ms round trip) and the output device. Both land within 7 ms of each other because they share everything but the player. Nothing measured came near 200 ms, which would have meant the buffer was not working.
- **Why the page's delay does not move inside a trial.** It plays each frame in its sequence slot from one starting point, and on one machine the host and the page share a clock. Across trials it lands between 261 and 275 ms, probably by where in an output block playback started (not checked). The app's drift controller holds it within about a millisecond.
- **Time to first sound.** The page's 421 ms has three parts, from its own timings in the five clean trials. First, 142 to 160 ms to its first audio frame: 80 ms to load and compile the WebAssembly from localhost, then binding, the relay, the QUIC handshake and `Welcome`. Then 180 ms while nine more frames arrive, 20 ms apart, to fill the 10-frame buffer. The rest, about 90 ms, is the way out. The page's own clock puts the first audible sample at the speaker 60 to 72 ms after the tenth frame arrives: 21 ms of that is the `AudioContext`'s reported base and output latency, and decoding, the hop to the worklet and the worklet's next 128-sample block take the rest, not split further. The recording then hears it 5 to 39 ms later than the page's own estimate, also not split further. The app spends the same 180 ms filling its buffer. Served from GitHub Pages, the page's 1.2 MB download comes first (see "Bundle size"). On the rough link every round trip costs at least 40 ms more (20 ms each way per hop), and the page's start takes more of them than the app's: the WebSocket upgrade and TLS to the relay come before QUIC.
- **Dropouts.** None on the clean path in 10 minutes of each listener. On the rough link they come from its 600 ms stalls (8 to 19 per trial across all connections): 600 ms of nothing, minus the 200 ms buffer, is the 400 ms first dropout both players show. After that the page plays 360 ms behind (see "Playback"), so later stalls cost it less. That is why it had less silence than the app in each of the five paired trials, at 150 ms more delay.
- **CPU.** In a separate 40 s run, a profile of the page's main thread puts its JavaScript and the WebAssembly network stack under 1% of samples. The main thread's 6% of a core is mostly the browser drawing the level meter and the stats. WebCodecs decoding, the compositor and the audio thread take 1 to 1.6% each. Headless Chromium draws in software, so a desktop browser will differ. One tab at 15% of one core is no concern.
- **Errors and whether it happened.** The page lost no frame over the relay in any trial (0 of 59,816) and had no decode errors. Every click was matched in the clean trials (120 of 120), and 115 to 119 of 120 on the rough link, where the rest fell into dropouts. Each listener's channel holds the pilot at its own level: the page plays it at 80%, its slider's default.
- **What is compared.** Both sides are release builds. The page's buffer policy is not the app's, so the rough delay compares two policies, not two implementations. The version of iroh differs too: the spike's `iroh = "1.6"` resolved to 1.7.0, while the host, the app's listener and the relay ran 1.6.0.

### Not measured

- **n0's public relays.** This container's network refuses WebSocket upgrades, so neither listener could reach them. `harness/trial.sh` takes any relay URL: with `CA` unset and one of n0's relay URLs it should run over n0 from a home connection. Nobody has tried that yet.
- **Two machines.** On one machine the host and the listener share a clock. Across machines their sound cards drift apart by tens of parts per million, which the native player corrects by resampling (`DriftController`, 5 ms per second at most). The spike's player does not. At 50 parts per million it would gain or lose a 20 ms frame about every 7 minutes, then skip or rebuffer (estimated, not measured; see "Playback").
- **Other browsers.** Only Chromium ran. Firefox and Safari have WebCodecs Opus decoding by version (see "Decoding"), but nobody has played a room in them.
- **Phones.** iOS and Android suspend Web Audio when the screen locks or the tab goes to the background.

## What the page shows and does

The invite page gains a second button under **Open AudioMosh**: **Listen in the browser**. Nothing heavier loads until the friend presses it, unless the visitor is signed in and the page keeps friends to ask: then the listener loads with the page (`friend-directory.md`, "The web page").

<img src="web-listener/listen-button.png" width="260">

The page then shows, in the app's dark palette:

- The room: who is hosting, and who and what is on stage, with each member's alien.
- A name field, filled from the last visit, before the first join.
- **Waiting for the host to let you in** while the host's approval is pending, with **Leave** beside it, and for a signed-out visitor an offer to sign in with Discord (`discord-friends.md`, "Sign in on the invite page").
- A volume slider and a level meter.
- **Leave**, which closes the connection with code 7, so the host drops the member at once rather than after 20 s away. Closing the tab leaves too, except in Firefox, which drops the socket first: its host waits out the idle timeout (28 s measured with Firefox 155).
- A line under it: "Listen only. To share music, get AudioMosh.", linking to the downloads that are already on the page.

Errors each get one sentence and the downloads: the invite expired or was used up, the host refused, the host needs a newer AudioMosh (the page's first join takes `audiomosh/31` and newer only), the room ended, the relay could not be reached, or this browser cannot decode Opus.

Browsers start audio only after a click, so **Listen in the browser** is also the click that creates the `AudioContext`.

When the host leaves, the page follows the room to the next host as an app guest does, with the same checks (`mosh_core::migrate::accepts`, which compiles to WebAssembly).

Step 2 shows the room as text: who hosts and who is on stage. The aliens come with the room view in step 3. In Chromium, playing, waiting for the host, and refused by an older host:

<img src="web-listener/listen-playing.png" width="260"> <img src="web-listener/listen-knocking.png" width="260"> <img src="web-listener/listen-old-host.png" width="260">

## The ticket

The page already holds the ticket: `https://audiomosh.party/join/#<ticket>`. The fragment never reaches a server, and today's script already checks it, removes it from the address bar and keeps it in memory. The listener takes it from there. It decodes the ticket with `ticket.rs` compiled to WebAssembly, the same parser the app uses, with the same limits.

The ticket and the invite token never leave the page except inside the QUIC handshake to the host, which the relay cannot read. The page never logs or stores them.

## Identity

The page keeps one 32-byte endpoint key in `localStorage` (`audiomosh.web.identity`). It is the friend's `PeerId`, as the app's key file is.

The host's gate (`crates/mosh-core/src/invite.rs`) treats it as any device's key. What it admits:

- **The room, usually for the room's whole life.** A key the host admitted from a knock is vouched: it rejoins on its own, with any token, until a kick or until the host revokes every invite (`Gate::admit` makes the device known, `Gate::joined` marks it vouched, and `rejoins_until` gives a vouched device no end). Invites ask the host first by default, so this is the common case. After any hand-off or fail-over the new host vouches for every member (`Gate::vouch`, called from `crates/mosh-engine/src/room.rs`), so from then on every member's key rejoins that room for good. Only a key that came in through a link with no approval step, that the host did not know and that no host change vouched for, stops at its invite's expiry.
- **The host's later rooms, without Admit.** The host's app saves the devices it admitted (`Gate::known`). In a later room of the same host, a known key with any live link that asks for approval joins without knocking, unless the host set that link to always ask. It still needs a live link.
- **A full member, not a listener.** The host has no notion of a listener today, and the `listen_only` flag of this design is only what the client says in `Hello`. Whoever holds the key can join with the app instead of the page, leave the flag out, and share or queue like anyone else.

So a reload, a dropped Wi-Fi or a closed tab comes back on the same key, with the same member index inside the 20 s away window. Clearing site data, a private window or another browser gives a new key: a new device to the host, which knocks again on a link that asks. A kick stays on the key, so clearing storage gets a kicked friend a new key, the same as deleting the app's key file; host approval, on by default, is what stops them.

**The shared origin, judged against that.** This paragraph judges the first address, which links from 0.5.1 and older still open; a new link opens `https://audiomosh.party`, an origin with no other site, where the listener keeps a key of its own. At the first address `localStorage` belongs to `https://oneeyeturner.github.io`, so a script on any of the owner's Pages sites can read the key whenever the friend opens that site. The page does not keep the room's address, so the key alone opens nothing. Whoever holds it also needs the room's address from an invite, which anyone in the channel where the invite was posted has. With both, they get in as the friend, a full member, without a knock, for as long as that key rejoins the room. In that host's later rooms they skip Admit on any live link they hold. Only the owner publishes to those sites, and `invites.md` already trusts them with the invite page itself and forbids a root site ("The page"). The key adds one exposure: it outlives the visit, so a later bad deploy of any of the owner's Pages sites could read keys saved earlier. That is the same people and the same code, trusted for longer. The design keeps the key in `localStorage` and accepts this. On `https://audiomosh.party`, which serves the same page (`invites.md`, "The page on audiomosh.party"), the origin is the page's own, and a key saved there is a separate key, kept apart from the one saved on GitHub Pages. A host could also leave keys that joined as listeners out of the devices it saves, so that a copied key could not skip Admit in later rooms. This design does not do that.

WebCrypto cannot keep the key non-extractable, because iroh needs the raw bytes for its TLS handshake.

**Sign in with Discord.** A friend can also sign in on the page at `https://audiomosh.party`. The page then keeps a pass for this key, with the Discord name and picture, in `localStorage` (`audiomosh.web.discord`) until sign out or until the pass expires. It never keeps a Discord token. A host that counts the account as a friend lets the page in with no knock. `discord-friends.md`, "Sign in on the invite page", has the design. A signed-in visitor also sees Discord friends' rooms and joins them with no invite at all (`friend-directory.md`, "The web page").

## What the host must change

The spike joined an unchanged host, and the host treated the page as any guest. Three things still need a change:

- **A member that cannot host must not be picked.** `audiomosh/31` added `listen_only` to `Hello` and `Member`, and `succession`, `move_target` and `may_host_next` skip it. A member before `/31` does not read the flag, so the state it gets shows every listener as joined after every app member (ARCHITECTURE.md, Host migration).
- **The 16-member limit.** A listener takes a member slot like anyone else. For a room of friends 16 is enough, and a separate listener pool would mean a second kind of connection in the host. Keep the limit. The host's upload is the real bound: each listener costs it one more copy of each stream on stage, about 167 kbit/s for one 128 kbit/s stream, measured at the host's connection to the relay.
- **Untrusted input.** The page sends only messages the host already parses at its boundary, with the same limits. Nothing new reaches the host. The page itself parses the host's frames with `mosh-core`'s decoders. Album art must not reach the page's DOM as raw peer bytes. The page shows no art at first; showing it later means compiling the app's art re-encoder to WebAssembly.

The page should also send `OwnDelay` (its buffer plus `AudioContext.outputLatency`), so the host's latency table shows it like any app guest. In the spike it reads "network only".

## Relays and cost

A browser reaches the host only through a relay, for the whole session. An app guest usually goes direct after hole punching and uses the relay only to start. So each web listener is relay traffic that the app does not make today.

Measured over 30 s of a clean 60 s run, at the client end of each TCP connection to the relay: the relay sent each listener 176.6 kbit/s for one 128 kbit/s stream, and got 19.4 kbit/s back. The host sent it 167 kbit/s per listener. With the acknowledgements it passes back to the host, the relay sends about 200 kbit/s per listener per stream on stage, or 90 MB an hour. The rest above 128 kbit/s is QUIC, the relay's framing, WebSocket and TLS. IP and TCP headers add a few percent more.

The options:

| Relay | Cost | Risk |
|---|---|---|
| n0's public relays, as the app uses now | Free | n0 calls them "suitable for development and testing", rate limited, with no uptime guarantee ([docs](https://docs.iroh.computer/concepts/relays)). Not measured here. |
| n0 Pro shared relays | $19 a month with 100 GB egress, then $0.09/GB ([pricing](https://www.iroh.computer/pricing)) | 100 GB is about 1,100 listener-hours of one stream. Needs relay auth in the page. |
| Our own `iroh-relay` on a small server | A server and its traffic | Ours to run, patch and keep up. Its `relay_urls` must list its public URL. |

Start on n0's public relays, because the app already depends on them and nothing changes for app guests. Measure a real evening on them first, with the harness. Move the page, and only the page, to a relay of our own if they throttle it.

## Decoding

The spike decodes with WebCodecs: `AudioDecoder` configured for `opus`, 48 kHz, two channels. Raw Opus frames need no description. In 120 s trials it decoded every frame it got (59,816 frames, 0 errors). It adds nothing to the download.

Support, per caniuse, not tested here except Chromium: Chrome and Edge 94+, Firefox 130+, Safari 26+. The page checks `AudioDecoder.isConfigSupported` before it joins and shows the downloads when it fails.

WebCodecs has no loss concealment and no FEC. A lost frame plays as 20 ms of silence, where the app's player decodes the next packet's in-band FEC or conceals it. Over a relay, frames are rarely lost, because the relay runs over TCP: the page lost none in ten trials, the rough ones included. Stalls, not losses, cause the dropouts. So WebCodecs is enough.

The alternative is libopus compiled to WebAssembly, with concealment, FEC and support in any browser with WebAssembly. The `opus-decoder` package on npm (0.7.12) unpacks to 207 KB. Keep it as the fallback if a browser that matters lacks WebCodecs Opus.

## Playback

The spike's `AudioWorklet` plays each frame in its sequence slot once 10 frames (200 ms) are buffered, like the app's jitter buffer. A missing slot plays silence. Three empty slots in a row stall it, and it buffers 200 ms again. It drops the oldest frames only when more than 18 are queued, and never plays faster to catch up.

The rough trials show what that costs. A 600 ms stall releases its frames in one burst. The page keeps 18 of them, and from then on plays 360 ms behind instead of 200 ms: its delay steps from about 310 ms to about 465 ms at the first long stall and stays there. The app drops the oldest audio back to its target and pulls the rest in at 5 ms per second, so it stays near 309 ms. The page's larger buffer then hides more of each later stall, which is why it had less silence than the app in every paired trial. It is a different point on the delay and dropout tradeoff, not a better player.

Before it ships, the worklet needs the app's buffer policy: after a burst, drop to the 200 ms target; resample by up to ±0.5% to hold it there, which also absorbs the drift between two sound cards. The app's `JitterBuffer` and `DriftController` live in `mosh-core` (`playout.rs`), which the spike already compiles to WebAssembly, so the worklet can run the same code. The resampler, `rubato` in `mosh-audio`, is pure Rust too; nobody has built it for WebAssembly yet. It also needs one buffer per stage seat, mixed, for a Multi stage. The spike plays one stream and starts over whenever the frames' stream changes, so with two seats on stage it would start over on almost every frame.

## Reusing the Svelte UI

The app's UI talks to its Rust backend through `api.ts` (`invoke` and events). Counted at `main` 51fa29c by `prototypes/web-listener/tauri-reach.py`: of the 97 `.svelte` files under `app/src`, 78 reach `@tauri-apps` through their imports, followed through every relative module, with type-only imports left out because the build erases them. The page cannot use those as they are.

What carries over unchanged: the palette and type in `app.css`, and the other 19, among them `Avatar.svelte` (the alien), `Icon.svelte`, `LevelSlider.svelte`, `LatencyBars.svelte`, `PopPanel.svelte` and `Wordmark.svelte`. `StageMark.svelte` and `Saucer.svelte` reach Tauri only through the beat (`beat.svelte.ts`, `levels.svelte.ts`, `api.ts`), so they carry over once the page feeds the beat from its own level meter.

The page builds its view from the room state in WebAssembly, the way `app/src-tauri/src/view.rs` builds `RoomView`. The page needs a small part of it: members, host and stage. Two ways:

1. A small listen-only `RoomView` in the page's Rust crate. Less to share, some duplication.
2. Move the read-only part of `view.rs` into a crate that both the app and the page build. No duplication, but a refactor of the app before the page needs it.

Start with the first, and move to the second if the two drift.

The page would be a separate Vite entry beside the app, importing the shared components by path, and built into `site/join/`.

## Bundle size

Nothing loads until **Listen in the browser** is pressed, or until a signed-in visitor's friends list asks. Then:

| Part | Raw | gzip -9 | Brotli |
|---|---|---|---|
| Listener WebAssembly (`web/listener`) | 3,400,552 B | 1,146,487 B | 862,769 B |
| Player WebAssembly (`web/player`) | 92,090 B | 36,266 B | 31,300 B |
| wasm-bindgen JS glue | 48,558 B | 9,133 B | 7,897 B |
| `listen.js` and `player-worklet.js` | 14,384 B | 5,502 B | 4,701 B |

These are the files `web/build.sh` stages. `wasm-opt -Oz` from binaryen 108 shrinks the listener to 2.35 MB, but the module it writes fails at startup (`Table.set()`), so the page ships without it. An earlier version of this table gave a `-Oz` size for the spike, from a module the spike never loaded.

GitHub Pages serves gzip, so a friend downloads about 1.2 MB once, then from cache. Almost all of it is iroh and its TLS and crypto stack, which the page cannot do without. The Svelte page and its components would add tens of kilobytes.

## Security

The invite page reads every token clicked while it is served, which already makes `site/` part of the trusted base (`invites.md`, "The page"). The listener adds to that base:

- The WebAssembly and its build. It must be built by the Pages workflow from the pinned lockfile, as the rest of `site/` is.
- The CSP widens: `script-src 'self' 'wasm-unsafe-eval'` and `connect-src` for the relays. List the relay hosts rather than `wss:`. The page refuses a ticket whose host relay is not on the list, so a crafted ticket cannot make it connect elsewhere.
- Peer text (names, titles) goes into the DOM only as text, as Svelte does by default. The page shows no art (see "What the host must change").
- The page never logs the ticket, the token or the key. The spike logs nothing to the console.
- Sign in with Discord adds `discord.com`, `api.audiomosh.party` and Discord's picture CDN to the CSP, and a callback page with a narrower one (`discord-friends.md`).

## Out of scope

- Sharing, queueing, hosting, YouTube fetching, room control and lasers. These stay in the app.
- Reactions and typed words. They would be easy to add later, but each is a new thing a browser sends.
- A listener pool beyond 16 members.
- Phones, until someone tests them.

## Implementation plan

Each step is one PR:

1. `audiomosh/31`: `listen_only` in `Hello` and `Member`, skipped by `succession`, `move_target` and `may_host_next`. Tests in `mosh-core`.
2. The `web/` crates and the page's script, `web/www/listen.js`: the listener from the spike, with drift control, a Multi-stage mix, `OwnDelay` and host migration, on n0's public relays and with no album art, behind the second button on the invite page. The Pages workflow builds it. The CSP changes in the same PR.
3. The room view on the page, with the shared Svelte components.
4. A browser test in CI: headless Chromium joins a `mosh` host through a local relay and hears its tone, as the spike's harness does.

## What the owner decided

On 2026-12-22:

1. Build it now.
2. Relays: n0's public relays first. The page moves to a relay of our own only if they throttle it.
3. A web listener takes one of the room's 16 member slots.
4. No album art at first.

## The spike

`prototypes/web-listener/` holds the spike and its harness. It is not part of the workspace, the app, the release or required CI. `README.md` there says how to build the page and run a trial. `harness/mosh-spike-relay.patch` is the only change to `mosh` the harness needs: it lets the CLI pick one relay and drop direct paths, so a native listener goes the way a browser must.
