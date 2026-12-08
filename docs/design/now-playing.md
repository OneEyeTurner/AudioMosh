# What's playing: show the song on a share

Status: built for v0.3.0: the wire, the host and the guest (`feat(room)`), the readers (`feat(share)`) and the UI (`feat(app)`). Paused songs (`feat(share)`, `audiomosh/8`) came after: on 2026-12-08 the owner asked that the room see the song a member has paused or selected, so a paused player now shows its song, marked paused (see Which player).

## The problem

A member shares Spotify, Apple Music or Cider, and the room hears it. Nobody can see what it is. The owner asked that everyone in the room see the song on that member's share: title and artist, with album art where it fits, updated when the track changes.

- Read the song only on the sharer's machine, from the player it shares.
- Never report a player the member is not sharing.
- The room sees nothing until the sharer allows it.

## What the user sees

- The stage card shows the song of the share on stage: small art, the title in place of the share's label, and the artist beside the owner. The stage control bar shows the share's label beside the song, since the title took the label's place, and its volume slider names the song. With no song, both look as they do today. A queued track keeps its own title.
- The share sheet has a switch, **Show what's playing**, for an app share and for "Everything". It is on by default for an app share whose apps are all known music players (Spotify, Music, iTunes, Cider), and off by default for everything else, a whole-output share included: a browser or a video player shows whatever its tab or file is called. Input devices and the test tone have no player and show no switch.
- Each live share in "Your audio" keeps the switch, so it can change while sharing, and shows the song the room sees for it. Turning it off clears the song for the room at once (within the 2 s limit below).
- Each share in "In the room" shows its song under its label, in every mode, with small art. In Open mode that is what a member reads before putting a share on stage.
- **Paused.** While the sharer's player holds the song paused, the room still sees it: the stage card and the share's row in "In the room" keep the title and artist and dim the art, "Your audio" keeps the title and artist, and all three show a **Paused** badge. The stage card says Paused where it says Playing, since a paused capture may still send silence, and the stage bars can read `store.stagePaused`. When the sharer presses play, the same song goes live: only the flag flips, the art is not decoded again, and nothing clears in between.
- Nothing goes to Discord. The Rich Presence strings stay constant, as #41 decided.

## The wire

A song is not part of `RoomState`. Snapshots go to every member after every intent, and the largest valid one already fills most of a 256 KiB frame. Art for every share would need 16 × 8 × 24 KiB, 3 MiB. So a song travels in a message of its own, one per share, and the host sends each guest only the songs that changed.

```rust
pub struct Playing { pub title: String, pub artist: String, pub art: Option<Art>, pub paused: bool }
pub struct Art(pub Vec<u8>);   // a small JPEG

GuestMsg::Playing(SourceId, Option<Playing>)    // what one of my live shares plays, or None
HostMsg::Playing(StreamKey, Option<Playing>)    // what a share plays, or None
```

It adds a variant to both enums. A peer on the old protocol cannot decode it and would drop the connection, so the ALPN moves from `audiomosh/4`, which fail-over took, to `audiomosh/5`. Nothing after `audiomosh/1` has shipped in a release (v0.2.0 speaks `audiomosh/1`), so the order of these bumps only matters to dev builds. The `paused` field came later and changed the song's bytes, so the ALPN moved again, from `audiomosh/7` (the queue's repeat) to `audiomosh/8`.

**Limits, checked when a frame is decoded, by the host and by every guest** (`mosh_core::playing::check`):

| Field | Rule |
|---|---|
| `title` | 1 to 128 characters that pass `text_ok`, as a queue title, and show something: not only spaces or invisible characters such as joiners (`shows_text`) |
| `artist` | empty, or as `title` |
| `art` | at most 24 KiB, and a JPEG of at most 128 × 128 pixels, checked marker by marker to the end: SOI first; one baseline (SOF0) or progressive (SOF2) frame with 8-bit samples and 1 or 3 components, before the first scan; only DQT, DHT, DRI, APP0 (JFIF) and APP14 (Adobe) segments and scans around it, so no second frame, no DNL, no other APPn (Exif, ICC, XMP) and no comment; EOI as the last two bytes |
| `paused` | one byte, 0 or 1: postcard refuses any other value when it decodes a `bool`, so the frame fails |

A frame that breaks a limit is a protocol error, like any other. There is no URL or path field, and the art check refuses anything that is not a JPEG, so a URL, a path, a `data:` URL or another image format cannot pass. `Room::set_playing` runs the same check before it sends, because the host would drop a sender over it. It also refuses a source the member has not published or has unpublished since, so a song a watcher read just before its share stopped never lands on a later share that reuses the id: intents and songs leave in the order they pass the member's record.

**Art at the receiver.** The JPEG check reads every marker but not the compressed data inside a scan. Before the art reaches the webview, the app decodes it with a pure Rust decoder (`image`, through `zune-jpeg`), with its size limit set to 128 × 128 so a decoder that reads a size the check missed allocates nothing large, and encodes it again, so the platform's image decoder only ever reads JPEGs that AudioMosh wrote. Art that does not decode is dropped and the song shows without it.

**No peer ever makes a member fetch anything.** A song carries no URL, and the receiving side never resolves one. The only fetch is the sharer's own, below.

## The host

The host keeps a `Board` (`mosh_core::playing`, pure, time as `now_ms`):

- It takes a song only from the share's owner: the key is the sender's index from its connection and the source it names. The room must list that source, and it must be a live share, not the queue source, whose title is its queue entry already.
- **Rate limit.** A share changes what it shows at most once per 2 s (`MIN_GAP_MS`). A song that comes sooner waits, and a newer one replaces it, so the last one always lands, at most 2 s and one host tick (250 ms) late, unless its guest sends faster than the reader passes songs on (see Cost). The host reads the clock when each command or tick wakes it. A clear waits like any change, and a share that cleared waits before it shows again. A flip between paused and playing is a change too, so a member who taps play and pause quickly shows the last state 2 s after the first. An update equal to what shows changes nothing.
- A share the room stops listing, or a member who leaves, takes its song along at once.

The board publishes `BTreeMap<StreamKey, Arc<Playing>>` on a watch, beside the state. Each guest's writer sends `Welcome`, then every song that shows, then each change. It tells changes apart by allocation, since the board makes a new `Arc` for each. A slow guest skips songs it had no time for, as it skips snapshots, and only the newest goes out. The actor publishes a state before the songs it allows. The writer reads each song when its turn comes and only then checks for a newer state, which it sends ahead of that song, so a guest never hears of a song before the state that lists its share. Reading in the other order would leave a gap in which the actor could publish both, and the guest would drop a song the writer counts as sent.

**Cost.** One change costs each listener one frame of at most about 25 KiB, and with the limit a share sends at most one every 2 s. A track changes every few minutes, so an honest room costs nearly nothing. The board limits each share, and a guest could make fresh shares to dodge it, so the host also passes on at most 4 songs a second from each guest connection, after a burst of 16: 8 shares that each change every 2 s. Faster songs wait at the guest's reader, only the newest for each source and at most 16 sources (past that the oldest is dropped), while the reader goes on reading the guest's intents, `Bye` and the stream's end, so a flood never holds up the rest of the protocol and the last song of each share still lands. Since intents pass waiting songs, the reader drops a source's waiting song when it reads that source's `Unpublish`: the app gives a new share the lowest free id, and the old song must not land on it. The command queue never fills with art faster than the actor drains it. So a hostile member costs each listener at most about 100 KiB/s after a burst of about 400 KiB, which the host's per-connection send window (512 KiB) caps for a listener that falls behind. Like the intent limit, the song limit belongs to the connection: a guest that rejoins starts with a full burst, which a rejoin's handshake slows but does not stop.

## The guest

The guest keeps the songs it hears in the same watch (`Room::playing`). It keeps a song only for a live share its latest state lists, and drops it when a snapshot no longer lists the share. That bounds what a hostile host can make it keep to the state's own limits. Each new host starts an empty board, so on a host change the songs vanish for a moment and come back as members restate them: each member remembers what its own shares play and sends it to every new host after its sources, as it does with its sources.

## The sharer: reading the player

`mosh_audio::playing` reads the song on the sharer's machine, behind `cfg(target_os)`. Each call blocks for up to about 2 s, so the engine runs it on a blocking thread.

**Which player.** A playing player wins. When none of the share's players plays, an app share shows the first one that holds a song paused, with its title, artist and art and `paused` set, so the room still sees what waits. A stopped player, or one with no track loaded (no title), shows nothing. When none plays and a player did not answer in time, the read fails and what shows stays, because the late one may be the one that plays.

- An app share takes only the players of the shared apps, matched as the stage hand-off matches them (`control::players` on Linux, below for the others). Its paused player is never another app's: a paused Spotify share shows Spotify's paused song even while Firefox plays.
- A share of everything takes the first playing player, in a fixed order, that is not AudioMosh's own and not an excluded app's (Discord, Vesktop). It never falls back to a paused one (`playing::shows_paused`): every app is shared, so a browser tab paused hours ago could stand for the share. Each reader counts a paused player as quiet before it asks for its song, so such a share asks no more than it did before paused songs showed, and a paused player that hangs does not keep a stale song.
- An input device or the test tone has no player.

The owner asked for this on 2026-12-08: "when your music is paused, include a preview of the song information that you have paused or currently selected." Before, a paused player showed nothing. The stage hand-off pauses a share's player while another share holds the stage, so such a share now shows its song as paused, which is what it is.

The share sheet could preview the song each listed app has loaded before the member shares it. It does not: on macOS that read raises the Automation prompt for every running player as soon as the sheet opens, and only a share whose switch is on may ever ask.

| OS | Source | Matching | Art |
|---|---|---|---|
| Linux | MPRIS `PlaybackStatus` (`Playing`, or `Paused` for a paused song; `Stopped` shows nothing), then `Metadata` on the session bus: `xesam:title`, `xesam:artist` (a list, or a string from players that bend the spec), `mpris:artUrl`. zbus, the blocking connection of `control`, 1 s per call. Connecting gives up after 2 s, and while a connect given up on still runs no other starts, so a dbus-daemon that hangs holds one thread. A player that fails is skipped. When none plays, a player that did not answer in time, or every player failing, fails the read, so what shows stays, as on macOS | `control::players`: the pid of the process that owns the bus name or an ancestor that runs the same program, then by name | `file://`: the sharer reads the file the player wrote (browsers write one). `https://`: the sharer fetches it, as below. `data:image/…;base64,` (mpv-mpris, for a cover embedded in the file): the bytes, at most 8 MiB, decoded only when the art loads. Anything else: no art |
| Windows 10 1809+ | `GlobalSystemMediaTransportControlsSessionManager`: each session's `PlaybackStatus` (`Playing`, or `Paused` for a paused song; `Stopped`, `Closed`, `Opened` and `Changing` show nothing), then `TryGetMediaPropertiesAsync` for title, artist and `Thumbnail`. A session whose call fails is skipped, and when none plays and every one failed, the read fails. Each call has 1 s and finding the sessions 2 s, polled rather than joined, and a read asks sessions for at most 4 s. When none plays, a session that did not answer in time fails the read, so what shows stays, as on Linux | the session's `SourceAppUserModelId`: an executable name (`Spotify.exe`) against the app's binary, a bare id (`Chrome`, `MSEdge`) against the binary, a packaged id (`SpotifyAB.SpotifyMusic_…!Spotify`) against `GetApplicationUserModelId` of the app's processes, the last part of an Electron app's reverse-DNS id (`com.squirrel.Discord.Discord`, `dev.vencord.vesktop`) against the binary | the thumbnail stream, a PNG or JPEG, up to 8 MiB. A read only names it, by the session's AUMID and title, and the art load finds the first session of that app with that title again and reads it, 2 s to open and 2 s to load. WinRT runs on a thread of its own in the multithreaded apartment, since the caller's may be an STA. Firefox names its session by a hash of its folder, which matches nothing, so a Firefox share shows no song |
| macOS | AppleScript through `/usr/bin/osascript`, for Spotify (`com.spotify.client`) and Music (`com.apple.Music`; iTunes, `com.apple.iTunes`, before 10.15): `player state` `playing`, or `paused` for a paused song, then the current track; `stopped`, and Music's `fast forwarding` and `rewinding`, show nothing. A script that names an app compiles only against an installed one, so AudioMosh first asks `NSRunningApplication` whether the player runs, and the script checks `running` again, so it never launches a player. AppKit updates what `NSRunningApplication` lists only on the main run loop, which the app runs; the `mosh` CLI runs its program on another thread so its main thread can run it too. Each run gets 3 s and 64 KiB of output (art: 16 MiB of hex), and the players of one read 4 s in all. A player that fails, such as one the user has not allowed AudioMosh to control, is skipped, so it does not hide the other. When none plays, a player that did not answer in time fails the read, so what shows stays, and so does every player failing | the app's bundle id among the apps that play (`node_name`), or the share's name (`Spotify`, `Music`, `Apple Music`, `iTunes`), so a Music share matches on a Mac in another language | Spotify: `artwork url of current track`, an `https` URL the sharer fetches. Music: `raw data of artwork 1 of current track`, which `osascript` prints as hex |

The private MediaRemote framework refuses apps outside Apple since macOS 15.4, so macOS has no general now-playing source. The first read makes macOS ask once per player whether AudioMosh may control it (Automation), so the app's `Info.plist` gains `NSAppleEventsUsageDescription`. Only a share whose switch is on ever asks.

**Cider.** On Linux it is an MPRIS player (`cider`, from its main process) and works like any other. On macOS it has no AppleScript dictionary. Its local REST API (port 10767) needs an app token the user makes in Cider, as the hand-off design found; its docs site could not be reached on 2026-12-06 to check again. So on macOS Cider shows nothing, and on Windows it shows a song only if it reports an SMTC session. Reading its API with a token the user pastes would be an opt-in for later.

**Art the sharer fetches.** A Linux player such as Spotify names its art by an `https` URL, and so does Spotify's AppleScript. That URL comes from the sharer's own player, never from a peer, and only while the switch is on. The sharer fetches it with the client the queue's links use (`rustls` with the platform's verifier): `https` only, redirects only to `https`, at most 5, 10 s in all, at most 2 MiB. A `file://` path must name a regular file of at most 8 MiB. It is checked before it is opened, because opening a device has effects (a serial port resets many boards) and a FIFO can block, and again once open, in case it was swapped in between; a swap in that moment is opened before the second check refuses it. Closing that gap needs `O_PATH` and a reopen through `/proc`, which only Linux has. It opens without blocking and never as a controlling terminal. Any file AudioMosh may read counts: a sandboxed player, such as a Flatpak, can name a host image it cannot read itself, and the room sees it as art, scaled to 128 × 128. Refusing paths outside the player's sandbox would need each sandbox's layout, and the art is already a small picture the room sees anyway. The engine decodes whatever it got (JPEG, PNG or WebP, at most 4096 pixels a side and 96 MiB of memory) with the `image` crate, scales it to fit 128 × 128, and encodes a baseline JPEG at quality 85, stepping down to 40 until it fits 24 KiB. Art that does not fit or decode is left out. Each art reference is fetched and encoded once per track (the reference, title and artist, since Music's reference names the player) and kept while it stays the same. Art that takes more than 8 s, fetch and encode together, is left out of that track.

**Text.** Title and artist go through `wire::clean_text` to 128 characters. A player with no title shows nothing, and so does one whose title is only spaces or invisible characters; such an artist is left out. Several artists join with ", ".

## The engine: one watcher per share

`mosh_engine::playing::Watcher` runs one task per tracked share beside the `Session`, as the hand-off does. The app tracks an app or everything share after `publish` and untracks it on stop, leave and exit. Before each `publish` it lets go of any reading left for that id, so the song of a share that stopped never lands on the next share to take its id, and a share whose capture stopped on its own is untracked once the room drops it (under the share lock, unless a new share took the id meanwhile). Each task reads the player every 2 s on a blocking thread, gives up on a read after 5 s, and sends through `Room::set_playing` only when the song changed. With the switch off it reads nothing and clears the song once. Turning it off acts at once, without waiting for the next read: a read or art fetch in flight is dropped, and a lock shared with the switch keeps anything it found from reaching the room once `set_show(false)` returns. Untracking a share, or tracking it again, drops its switch under the same lock, so its old task says nothing after. A read that fails or times out changes nothing, so a slow player does not make the song flicker. A read that timed out or was dropped keeps its thread, and the next reads are skipped until it ends, so a hung player cannot pile up threads. A system with no reader shows nothing. When `set_playing` errs (a full guest queue), the task says the song again at the next read. The app and the CLI build the watcher with `Session::announce_playing`, which holds the room weakly, so a watcher closed before `Session::close` never keeps the room from saying goodbye.

## Matching, in detail

The rule that matters is the last one in the problem: never report a player the member is not sharing.

- App shares never fall back to "whatever plays". If the shared app has no player, or its player is stopped, the share shows nothing even when another player plays. If its player is paused, the share shows that player's paused song, never another app's playing one.
- A share of everything already sends the room every app's sound but the excluded ones, so a playing player that is not excluded is one the member shares.
- Linux name matching (rule 3 of the hand-off) only runs when no player matches by pid, and only against the share's own apps. Electron apps register as `chromium`, so a Chromium share whose own player is gone or unseen (a Flatpak) can show an Electron app's song, the same trade the hand-off makes.

## Privacy

- Nothing leaves the sharer's machine while its switch is off, and the default is off unless the share is only known music players.
- The sharer's machine fetches art only from its own player's URL. Members never fetch.
- Titles are peer text: the UI draws them isolated, as every peer string.
- Nothing about the song goes to Discord.

## Tests

- `mosh_core::playing`: the limits, the JPEG check (sizes, frame types, truncation, bad lengths, a scan before the frame, a second frame or DNL, data after EOI, restarts with fill bytes and tables between scans, only APP0 and APP14 among application segments, whatever they hold, and no comment), titles and artists with nothing visible, URLs, paths and other formats refused, and the board's rate limit, held updates, clears and pruning, with flips between paused and playing paced like any change.
- `mosh_core::wire`: both messages round-trip, paused or not, every over-limit song is refused both ways, and so is a paused byte other than 0 or 1.
- `mosh-engine` on loopback (`tests/playing.rs`): a song reaches every member with its art and clears, a paused song reaches every member with its flag and playing again lands only after the 2 s gap, without the song ever leaving the share, the host's own song reaches guests, one change per 2 s with the last one landing, unpublishing and leaving clear at once, a late joiner gets every song, songs for unlisted or queue shares are dropped, an over-limit song ends the sender's session, a flood of songs never holds up the guest's intents or its leaving and the last song still lands, a waiting song never lands on a later share with the same id, nor a song said after its share stopped, and a new host hears every song again (a new allocation, not the old entry).
- The readers (`mosh_audio::playing`): metadata to a song, art URLs to files or `https`, art files within their cap (a FIFO and a link to one refused without being opened, and a device refused), Spotify's and Music's AppleScript answers, playing or paused (and a paused player with no track answers nothing), and `«data …»` art, a playing player beating a paused one and a late one keeping what shows on every OS's pick, only an app share showing a paused player, which players an app or everything share asks on macOS, Windows AUMID matching, and the `osascript` runner's timeout and output cap (against `/bin/sh`). These run on every OS. The Linux reader against two fake MPRIS players on a private D-Bus daemon: the shared one's song, paused with its flag while the other one plays, playing again, a track change, stopped or paused with no track showing nothing, a playing player beating a paused one, and the other one never; a player that never answers, which fails the read unless another player plays, even beside a paused one, and one that refuses every call, which fails it unless another player answers. `live_reads_what_this_machine_plays` is `#[ignore]`, reads the real players and plays no sound.
- The watcher (`mosh_engine::playing`): a song said once and again on each change, pausing and playing again said once each with the same art, fetched once, nothing read with the switch off and a clear at once when it goes off, a read or art in flight dropped then, art encoded once per track, `https` art fetched once and failing art left out, a failed read keeping what shows, a busy room hearing it later, text cleaned to the room's rules, and untrack. Over a loopback room (`tests/watching.rs`), a session closed beside its watcher still says goodbye. The art pipeline: scaling, quality steps for art that will not fit, non-images and huge images refused, the receiver's re-encode taking only small JPEGs, and only plain `https` URLs fetched. `tests/watching.rs` runs a watcher over a fake player into a loopback room: art reaches every member as a 128 × 128 JPEG, and the song follows the track, a pause and the switch.
- The app (`app/src-tauri/src/playing.rs`, `commands.rs`): a song reaches the page with its art decoded and encoded again as a `data:` URL and its paused flag, art that is not a small JPEG left out, only changed songs encoded again and a flip between paused and playing keeping the art it made, the switch's default for each kind of share, `knownPlayer` in the app list, a new share never carrying the song of a stopped share with its id, and a stopped share no longer read unless a new share took its id. The share sheet's switch follows the picked apps and starts over on each tab.
- Journey D of the verify skill, in CI's proof gallery: mpv with mpv-mpris plays two tagged tracks, silent and into the null sink. The app shares mpv, turns the switch on in the share sheet (it starts off for mpv) and puts it on stage. The stage card shows the title, artist and 128 × 128 art, and follows a track change. mpv pauses: the stage card says Paused with the art dimmed, and the share's row and "Your audio" keep the song marked Paused. mpv plays again: the same song goes live. The song clears when the switch goes off, and a `mosh join` guest prints both songs, the pause, the play and the clear.

## What ships and what follows

1. `feat(room)`: this document, `mosh_core::playing`, the wire messages and `audiomosh/5`, the host's board and the guest's record, `Room::set_playing` and `Room::playing`.
2. `feat(share)`: the readers, the art pipeline and the per-share watcher, and `mosh host --publish app:spotify --show-playing` to check it from a terminal. A member running `mosh join` prints each song the room shows.
3. `feat(app)`: the stage card, the control bar, "Your audio" and the switch, `room://playing` with re-encoded art, and journey D.

## What the owner tests by hand

1. Linux, Spotify (deb or Flatpak) shared as an app: the song and its art show on every member's stage within about 2 s, and change when the track changes. Pause: within about 4 s every member sees the same song, dimmed and marked Paused, on the stage card and the share's row. Play: it goes live again, with no gap.
2. Turn the switch off while sharing: the song goes away for everyone. On again: it comes back.
3. Share Firefox with the switch on, while Spotify plays too: only Firefox's tab shows, never Spotify's song.
4. Share everything with the switch on: the playing player shows; Discord's never does.
5. macOS, Spotify and Music: the Automation prompt appears once, then the song and art show. Pause each: the song stays, marked Paused.
6. Windows, Spotify: the song and art show. Pause: the song stays, marked Paused.
7. Share everything with Spotify paused and nothing else playing: the share shows nothing, since a share of everything never falls back to a paused player.
