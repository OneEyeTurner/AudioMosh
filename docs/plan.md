# AudioMosh build plan

This plan takes AudioMosh from an empty repository to a room where friends share app audio on Linux and macOS, with Windows built in CI. Each PR is one change with its own evidence. Check a box only with evidence linked or quoted in the PR.

## Landing order and dependencies

| PR | Title | Depends on | Branches from | Merged as |
|---|---|---|---|---|
| P0 | skeleton: docs, workspace, `mosh-core` stubs | none | initial commit on `main` | initial commit |
| P1 | `chore(app): scaffold Tauri app and CI` | P0 | `main` | #1 |
| P2 | `feat(core): room reducer and wire format` | P0 | `main` | #2 |
| P3 | `feat(core): jitter buffer and drift controller` | P0 | `main` | #3, #8 |
| P4 | `feat(engine): iroh host router and guest client` | P2 | `main` after P2 | #4 |
| P5a | `feat(audio): opus codec, receive pipeline, playback` | P2, P3 | `p5-audio-base` | #5, #7 |
| P5b | `feat(audio): Linux PipeWire capture` | P2 | `p5-audio-base` | #6, #7 |
| P6 | `feat(cli): host, join, publish and record` | P4, P5a, P5b | `main` after P5 | #8 |
| P7 | `feat(app): room UI on the engine` | P1, P6 | `main` after P6 | #11 |
| P8 | `chore(skills): project verification skill` | P6, P7 | `main` after P7 | #16 |
| P9 | `feat(engine): macOS process-tap capture` | P5 | `main` after P5 | #14 |
| P10 | `feat(engine): Windows process-loopback capture` | P5 | `main` after P5 | #15 |
| P11 | `feat(engine): file sources and queue playback` | P6 | `main` after P6 | #13 |
| P11b | `feat(app): queue local files from the app` | P7, P11 | `main` after P7 and P11 | #17 |
| P12 | `ci(release): build AppImage, dmg and exe on tags` | P7 | `main` after P7 | #10 |
| P13 | `feat(queue): effects on queued tracks` | P26 | `main` after P26 | #88 |
| P14 | `feat(app): update in place from GitHub Releases` | P12 | `main` after P12 | #34 |
| P15 | `feat(app): stage control bar` | P11b | `main` | #33 |
| P16 | `feat(queue): queue a pasted link` | P15 | `main` after P15 | #43 |
| P17 | `feat(core): invite gate` | design | `main` | #47 |
| P18 | `feat(engine): invites with knock and revoke on audiomosh/3` | P17 | `main` after P17 | #55 |
| P19 | `feat(app): open invite links from Discord` | P18 | `main` after P18 | #56 |
| P20 | `feat(app): invite panel, knocks and admit` | P19 | `main` after P19 | #57 |
| P21 | `feat(queue): one-click YouTube support` | P16 | `main` | #59 |
| P22 | `feat(room): carry what each share plays` | design | `main` | #60 |
| P23 | `feat(share): read what's playing from the shared player` | P22 | `main` after P22 | #64 |
| P24 | `feat(app): show what's playing` | P23 | `main` after P23 | #65 |
| P25 | `feat(presence): let Discord friends ask to join` | P20 | `main` after P20 | #63 |
| P26 | `feat(queue): repeat a song` | P21 | `main` | #74 |
| P27 | `feat(share): show a paused song` | P24 | `main` after P24 | #77 |
| P28 | `feat(library): save downloads and local files in a personal library`, then `feat(app): the Library panel` | P26 | `main` | #83, #101 |
| P29 | `feat(queue): pitch and speed apart` | P13 | `main` after P13 | #99 |
| P30 | `feat(room): let the room press Next, Previous and Play/Pause` | P15, P23 | `main` | #81 |
| P31 | `feat(app): media keys on the stage bar` | P30 | `main` after P30 | #109 |
| P32 | `feat(stage): bars that follow the music` | P24 | `main` | #78 |
| P33 | `feat(update): one app, with Get dev builds in Settings` | P14 | `main` | #98 |
| P34 | `feat(stage): theme the room from the song on stage` | P32 | `main` after P32 | #110 |
| P35 | `feat(theme): take the room's look from the album art` | P34 | `main` after P34 | #152 |
| P36 | `feat(room): make round robin turns follow the song` | P35, #144, #147 | `main` | #154 |

P1, P2 and P3 are independent and run in parallel. P4, P5a and P5b run in parallel: `mosh-audio` does not depend on networking. `p5-audio-base` is P2 plus P3 plus the empty `mosh-audio` crate. P7, P9, P10, P11 and P12 run in parallel. P9 and P10 touch only their own capture modules, and P10 owns input-device capture on macOS and Windows. On 2026-12-05 the owner asked for the finished app first and will refine it from there, so P7 merges after review and CI like the other PRs. The owner named effects (P13) as a later nicety, so P13 waited. On 2026-12-08 the owner asked for a way to loop a song or queue it several times (P26), then for effects on queued tracks (P13).

Status on 2026-12-09: every PR through P36 is merged. Open boxes fall in three groups. P9, P10, P14, P31 and the other Result lines that name macOS or Windows wait for the owner on a Mac and for friends on Windows. P12 and P33 wait for a tagged release that friends download and run. The rest could run on this machine but wait for a person: P5a's null-sink playback, P6's guarded self-capture test and P7's share of a real app between two app windows play sound into a null sink, so they wait for a run by hand with no Discord screen share live, and P11b's file drop needs a person at the window. Known follow-ups include issues #111, #112, #129, #130, #132 and #133. Work that came after the plan has no P number; the table below lists it with its design doc.

## Later work

These landed after P36 or beside the plan, each with its own design doc where one exists. The work still in open PRs is on the pinned "In-flight work" issue (#91), and `node .claude/skills/inflight/scripts/inflight.cjs` prints it.

| Feature | Merged as | Design |
|---|---|---|
| The invite page on `audiomosh.party`, beside the GitHub address | #284 | `docs/design/invites.md`, "The page on audiomosh.party" |
| Stage hand-off: pause or mute the shared app while someone else is on stage | #36, #106, #149 | `docs/design/stage-handoff.md` |
| Host migration and transfer host | #49, #52, #155 | `docs/design/host-migration.md` |
| Discord Rich Presence | #41, #50 | `docs/discord.md` |
| Settings, then Settings in categories | #42, #48, #148 | |
| Rejoin your room after an update | #62 | |
| Ask sharers to keep the player at full volume | #95 | |
| Personal queues | #97, #146 | |
| One place for each room fact | #107 | `docs/design/room-layout.md` |
| Favorites | #82, #100, #169 | `docs/design/favorites.md` |
| Aliens: avatars, talk, cheers, more lines, temperament and feelings | #86, #94, #102, #105, #159, #160 | |
| On-stage marks for each alien | #157 | `docs/design/proposals/onstage-indicators/` |
| Alien looks: parts, part colors and saved looks | #158 | |
| Saucers | #153 | `docs/design/proposals/alien-saucers/` |
| Lasers at each change to the room | #163 | `docs/design/action-lasers.md` |
| Song progress and seek | #144, #178 | `docs/design/song-progress.md` |
| Ready to play: any queue plays from a list under the stage | #147 | |
| Stage visuals | #150 | `docs/design/stage-visuals.md` |
| Multi: a stage with up to four seats | #151 | `docs/design/multi-stage.md` |
| Keep the song on stage | #165 | |
| Keep a queued download | #156 | |

## P1: Tauri app and CI

- [x] Depends on: P0.
- [x] Files: `app/**`, `.github/workflows/ci.yml`, root `Cargo.toml` (`members`).
- [x] Change: Tauri 2 + Svelte 5 + TypeScript app that opens one window, with strict CSP and no plugins beyond the defaults. CI runs fmt, clippy and tests on Linux, macOS and Windows, and builds the app on Linux.
- [x] Result: `npm --prefix app run tauri dev` opens an AudioMosh window.
- [x] Unit: `cargo test --workspace` passes.
- [x] Live: launch the dev app on Linux and screenshot the window.
- [x] Perf: n/a, no runtime path yet.

## P2: room reducer and wire format

- [x] Depends on: P0.
- [x] Files: `crates/mosh-core/src/{ids,room,wire}.rs`.
- [x] Change: the types and functions in `ARCHITECTURE.md` (Core types, Wire protocol), with every limit enforced at decode.
- [x] Result: the reducer implements all four modes. Control frames and datagram headers round-trip and reject bad input.
- [x] Unit: table tests for each intent in each mode. Round-trip tests for every message. Rejection tests for oversized frames, long names, bad datagram kinds. A property test that `epoch` rises on every change and that no stage or vote points at a missing stream.
- [x] Live: n/a, pure library. P6 drives it end to end.
- [x] Perf: n/a.

## P3: jitter buffer and drift controller

- [x] Depends on: P0.
- [x] Files: `crates/mosh-core/src/playout.rs`.
- [x] Change: `JitterBuffer` (reorder by wrapping `seq`, report `Packet`, `Lost`, `NotYet`, bounded size) and `DriftController` (smoothed fill to a resample ratio within ±0.5%).
- [x] Result: a simulated sender and receiver with clocks 0.1% apart keep the delay near target for 10 simulated minutes, and return to it when playback resumes after an outage.
- [x] Unit: reorder, loss, duplicate, late, wraparound, stall skip and far-jump confirmation cases. The simulated drift test above, in both directions, with 5% random loss and up to 60 ms jitter, and outages of 0.6 s, 1.2 s and two 0.6 s drops 0.4 s apart.
- [x] Live: n/a, pure library.
- [x] Perf: the simulation measures delay itself as the PCM queue plus the jitter buffer's pending sequences, not the controller's own error. After a 5-second settle the delay stays at most 60 ms above target, the mean of the last 5 minutes is within 5 ms of target and within 2 ms across clock offsets, and the queue never runs dry. After an outage the delay is within 60 ms of target once playback resumes. `lost` minus `late` equals the packets the simulation dropped. Fails on any.

## P4: iroh host router and guest client

- [x] Depends on: P2.
- [x] Files: `crates/mosh-engine/**` (new crate), root `Cargo.toml` dependencies.
- [x] Change: endpoint with a persistent key, ticket create and parse, host accept loop with `Hello` secret check, control loop over the reducer, datagram forwarding with stamping, validation and the 100 packets per second cap. Guest connect, control client, datagram send and receive.
- [x] Result: two in-process endpoints join a room, exchange state and forward datagrams.
- [x] Unit: wrong secret rejected. A forged `member` byte is restamped. Datagrams for unpublished sources are dropped. The rate cap holds.
- [x] Live: two `mosh-engine` test endpoints on this machine connect through iroh with relays on.
- [x] Perf: host forwarding adds under 2 ms at p99 on loopback, measured over 10,000 datagrams.

## P5a: codec, receive pipeline, playback

- [x] Depends on: P2, P3.
- [x] Files: `crates/mosh-audio/src/{codec,receive,playback,send}.rs`.
- [x] Change: Opus encode and decode at 48 kHz stereo 20 ms with FEC. Per-stream receive pipeline (jitter buffer, decode with FEC and PLC, drift-corrected resample, mix). `cpal` playback fed through an SPSC ring. Send framing into 960-sample Opus frames.
- [x] Result: packets in, continuous audio out at the device rate.
- [x] Unit: a sine survives encode and decode at its frequency. The receive pipeline, fed packets with loss and jitter, renders without gaps.
- [ ] Live: playback into a null sink, recorded back with `pw-record`, holds the tone. Nothing plays on the owner's speakers.
- [x] Perf: encode plus decode per 20 ms frame under 1 ms on this machine.

## P5b: Linux PipeWire capture

- [x] Depends on: P2.
- [x] Files: `crates/mosh-audio/src/capture/**`.
- [x] Change: list apps, capture chosen apps, capture everything except AudioMosh and excluded apps, capture an input device. Stubs that return an unsupported error on macOS and Windows.
- [x] Result: 48 kHz stereo samples from a chosen app arrive through an SPSC ring.
- [x] Unit: app matching by binary and by name. Exclusion always contains AudioMosh's own process.
- [x] Live: a `pw-play` tone into a null sink, captured by app name, holds 440 Hz. Everything-except mode skips an excluded app.
- [x] Perf: n/a, the capture rate is set by PipeWire.

## P6: session glue and CLI

- [x] Depends on: P4, P5a, P5b. Branch `p6-session-cli` is P4 with P5a and P5b merged.
- [x] Files: `crates/mosh-engine/src/session.rs` (new) and small changes to `room.rs` there, `crates/mosh-cli/**` (new), `crates/mosh-core/src/room.rs` (Open-mode auto stage), `crates/mosh-audio/src/capture/**` (Discord share detection).
- [x] Change: a `Session` that joins a `Room` to audio. Published sources run capture or a test tone through `Sender` into `send_audio`. Received audio goes to a device, a WAV file or nowhere. Subscriptions follow the listen mode and the stage. The `mosh` CLI drives it. In Open mode an empty stage goes to the first published stream. `capture::discord_share_active()` reports a Discord screen share that captures every output stream. The UI will warn with it, and live tests refuse to play sound while it is true.
- [x] Result: two `mosh` processes on this machine share a tone through a room, and nothing is audible.
- [x] Unit: argument parsing. Listen mode to subscription set. Open-mode auto stage in the reducer.
- [x] Live: `mosh host --name host --publish tone:440 --output none` and `mosh join - --name guest --output wav:<file> --duration 30` with the ticket on stdin, with relays disabled and again with relays on. Both default to the name in `$USER`, and the room refuses a second member with a name already taken, so each gets its own `--name`. The recording holds 440 Hz within 1 Hz, with no gap longer than 40 ms after the prebuffer.
- [ ] Live, guarded: with real playback into a null sink and `--publish everything`, AudioMosh's own playback is not captured. Runs only when `discord_share_active()` is false.
- [x] Perf: end-to-end delay from send to WAV output between 150 ms and 250 ms, measured with timed tone bursts.

## P7: room UI on the engine

- [x] Depends on: P1, P6.
- [x] Files: `app/**`, `crates/mosh-engine/src/session.rs` and its tests, `ARCHITECTURE.md` (Session, App shell).
- [x] Change: Tauri commands over `Session` for hosting, joining, leaving, publishing, unpublishing, the listen mode, per-stream volume, the output device, room intents (mode, take stage, vote, skip, remove queued), kicking, app and device lists, stats and the Discord share check. Room state and room events reach the UI as Tauri events. The Svelte UI has a lobby (name, host, join) and a room view (members and their sources, the stage, the listen mode, mode controls, the queue, your shares, the invite, status). `Session` gains per-stream gain, output switching and a signal when a source stops, and runs its blocking calls off the async worker threads. `Output::None` subscribes to nothing. The capability list holds only what the UI uses. A hook that exists only in debug builds runs a JavaScript file in the webview and prints what it reports, for P8.
- [ ] Result: two friends on Linux host and join from the app and hear each other's shared apps.
- [x] Unit: session tests for gain, output switching, a stopped source, and `Output::None` subscribing to nothing. `npm run build` type-checks the frontend.
- [x] Live: the app hosts and shares a test tone, and `mosh join` records it to WAV at 440 Hz within 1 Hz. The app joins a `mosh host --publish tone:440` room with its output in a null sink, and its stats show packets played with no underruns. Screenshots of the lobby and the room. Runs only while `discord_share_active()` is false.
- [x] Perf: n/a, the UI adds no audio path.

## P8: project verification skill

- [x] Depends on: P6, P7.
- [x] Files: `.claude/skills/verify/**`.
- [x] Change: a project skill that builds the app and the CLI, never plays sound (the app and the CLI record to WAV or play to no output at all, which is stricter than a null sink), refuses to run while a Discord share is live, drives the app through the P7 debug hook against a `mosh` peer, records what the app hears, and screenshots the app window.
- [x] Result: one documented run proves host, join, share and hear on this machine.
- [x] Unit: n/a.
- [x] Live: the skill's own run, with its report quoted in the PR.
- [x] Perf: n/a.

## P9: macOS process-tap capture

- [x] Depends on: P5.
- [x] Files: `crates/mosh-audio/src/capture/macos.rs` (a `macos/` folder if it grows), `crates/mosh-audio/Cargo.toml` (macOS-only dependencies), `ARCHITECTURE.md` (Capture).
- [x] Change: list apps from Core Audio process objects. Capture chosen apps with a `CATapDescription` stereo mixdown, or everything except the excluded apps and AudioMosh with a global tap, through a private aggregate device, into the SPSC ring at 48 kHz stereo. Before macOS 14.2, return the unsupported error. Input devices are P10's.
- [ ] Result: on macOS 14.2 or later, samples from a chosen app arrive through the ring.
- [x] Unit: process-to-`AppInfo` mapping and the exclusion of AudioMosh, on the macOS CI runner.
- [ ] Live: an ignored test captures an `afplay` tone and checks 440 Hz. The owner runs it on a Mac. It cannot run on the Linux machine.
- [x] Perf: n/a, the capture rate is set by Core Audio.

## P10: Windows process-loopback capture

- [x] Depends on: P5.
- [x] Files: `crates/mosh-audio/src/capture/windows.rs` (a `windows/` folder if it grows), `crates/mosh-audio/src/capture/device.rs` (new), `crates/mosh-audio/src/capture/mod.rs` (dispatch), `crates/mosh-audio/Cargo.toml` (Windows-only dependencies), `ARCHITECTURE.md` (Capture).
- [x] Change: list apps from the audio sessions of the default render endpoint. Capture each chosen app with WASAPI process loopback (include the process tree) and mix them, or capture everything except AudioMosh with one exclude-tree loopback. Before Windows 10 build 20348, return the unsupported error. Input devices on macOS and Windows go through `cpal` in `device.rs`.
- [ ] Result: on Windows 10 build 20348 or later, samples from a chosen app arrive through the ring.
- [x] Unit: session-to-`AppInfo` mapping and the mix of per-process buffers, on the Windows CI runner.
- [ ] Live: an ignored test captures a tone. Friends run it. It cannot run on the Linux machine.
- [x] Perf: n/a, the capture rate is set by WASAPI.

## P11: file sources and queue playback

- [x] Depends on: P6.
- [x] Files: `crates/mosh-audio/src/file.rs` (new), `crates/mosh-audio/Cargo.toml` (`symphonia`), `crates/mosh-engine/src/session.rs` and its tests, `crates/mosh-cli/src/main.rs`, `ARCHITECTURE.md` (Audio pipeline).
- [x] Change: decode a local file (WAV, FLAC, MP3, Ogg Vorbis, AAC in MP4) to 48 kHz stereo, paced by the monotonic clock. `Session::enqueue(path)` sends `Enqueue` with the file's title and duration and keeps the path on this machine. When the head of the queue is mine and the room is in Queue mode, the session publishes queue source 255, plays the file on it, and sends `TrackEnded` at the end. A skip or a removal stops it. The CLI gains a repeatable `--queue <file>` on `host` and `join`.
- [x] Result: in Queue mode, each member's queued files play to the room in order.
- [x] Unit: a generated WAV decodes to 440 Hz at 48 kHz. The title comes from the tags, else the file name. Queue entries map back to local paths. Playback stops on a skip.
- [x] Live: `mosh host --mode queue --queue a.wav --queue b.wav --output none` and `mosh join - --output wav:<file>`. The recording holds both tones in order.
- [x] Perf: decoding stays ahead of real time by at least 20 times for an MP3 on this machine.

## P11b: queue local files from the app

- [x] Depends on: P7, P11.
- [x] Files: `app/**`, `ARCHITECTURE.md` (App shell).
- [x] Change: add files to the queue from a file dialog or by dropping them on the window. The queue panel shows each entry's owner, title and duration, and lets the owner remove it.
- [ ] Result: a friend drops songs on the window and the room hears them in turn.
- [x] Unit: `npm run build`.
- [x] Live: through the P8 skill, the app queues a WAV file in Queue mode and a `mosh` guest records it.
- [x] Perf: n/a.

## P12: release builds

- [x] Depends on: P7.
- [x] Files: `.github/workflows/release.yml` (new), `app/src-tauri/tauri.conf.json` (bundle targets, macOS `Info.plist` and minimum version), `README.md` (download and first launch).
- [x] Change: on a `v*` tag, build an AppImage on Ubuntu 24.04, a `.dmg` for Apple Silicon, and an NSIS `.exe`, and attach them to a draft release. A manual run uploads them as workflow artifacts only. The AppImage uses the host's PipeWire client library instead of bundling one.
- [ ] Result: each friend downloads one file for their OS and runs it.
- [x] Unit: n/a.
- [x] Live: a manual run produces the three files, and the AppImage starts on this machine.
- [x] Perf: n/a.

## P13: effects on queued tracks

No longer deferred: the owner asked for effects on 2026-12-08.

- [x] Depends on: P26.
- [x] Files: `crates/mosh-core/src/{room,wire,controls}.rs`, `crates/mosh-audio/src/effects.rs`, `crates/mosh-audio/examples/effects_proof.rs`, `crates/mosh-engine/src/session/queue.rs`, `crates/mosh-engine/tests/queue.rs`, `app/src-tauri/src/{view,commands}.rs`, `app/src/lib/{api.ts,store.svelte.ts,effects.ts,effects.test.ts,EffectsPanel.svelte,StageBar.svelte,QueuePanel.svelte,Icon.svelte}`, the verify skill's queue journey and effects charts, `.github/workflows/ci.yml`, `ARCHITECTURE.md` (core types, Queue mode, Wire protocol, queue playback, Stage controls, Security, App shell, Later).
- [x] Change: an effects chain in the owner's queue playback thread, between `FileSource::read` and `Sender::push`: speed as a `rubato` resample (nightcore at 125 %), bass boost as a low-shelf biquad, and Freeverb reverb, then a peak limiter. One-click presets (Nightcore, Slowed + reverb, Bass boost) and sliders on the stage bar and on each queue entry. Every member sees the effects on the stage card and in the queue. The owner and the host change them (`SetEffects`, a field on `QueueEntry`). Wire change: `audiomosh/11`.
- [ ] Result: a friend turns on Nightcore and the room hears the track faster and higher.
- [x] Unit: DSP tests that measure the output: nightcore at 1.25× turns 440 Hz into 550 Hz in 1/1.25 of the time, slowed lowers both, bass boost raises 60 Hz by its gain and leaves 1 kHz within 0.5 dB, reverb rings on past the end, the limiter turns a loud boost down without distortion, each speed keeps its own anti-alias filter, a speed change has no gap or click, no effects pass audio through bit for bit. Reducer and wire tests for the limits, the stage bar's `effects` flag against the reducer, and `effects.ts` under `node --test`. Engine tests record nightcore at the host (550 Hz in four fifths of the packets) and a change while the track plays.
- [x] Live: the proof gallery's queue journey turns on Nightcore from the stage bar and Slowed + reverb on a queued entry, and screenshots both; charts measure each preset before and after.
- [x] Perf: the chain runs on the playback thread, one 20 ms frame at a time; with every effect off it copies the frame. A speed change builds one resampler.

## P14: in-app updates

- [x] Depends on: P12.
- [x] Files: `app/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,tauri.dev.conf.json,capabilities/default.json,src/main.rs,src/update.rs}`, `app/src/{App.svelte,lib/update.ts,lib/update.test.ts,lib/updater.svelte.ts,lib/UpdateBanner.svelte,lib/Lobby.svelte,lib/Icon.svelte}`, `app/package.json`, `.github/workflows/{bundle,release,dev,ci}.yml`, `.github/scripts/*`, `ARCHITECTURE.md` (Updates), `README.md`, `docs/releasing.md`.
- [x] Change: installed apps check `releases/latest/download/latest.json` after launch and every 6 hours, show a banner when a newer signed version exists, and download, verify, install and restart when the user asks. AudioMosh Dev, a separate app built from each push to `main`, follows the rolling `dev` prerelease every 30 minutes and downloads before it asks. The workflows refuse to run without the signing key or with the placeholder public key. Builds sign with a throwaway key, and a separate job signs with the release key, checks every signature against the public key, and writes `latest.json`.
- [ ] Result: a friend on each OS gets the next release from the banner without downloading anything by hand.
- [x] Unit: `update::blocker` (debug builds and Linux outside its AppImage never update), the channel, and the banner's transitions in `update.ts`. The manifest script, run on files signed with a throwaway key, refuses a wrong key, a tampered file, a missing or unversioned signature, and a missing platform.
- [ ] Live: install vN, publish vN+1, and the banner updates and relaunches the app on Linux, Windows and macOS. The same for two AudioMosh Dev builds.
- [x] Perf: n/a, one small request every 6 hours (every 30 minutes for dev).

## P15: stage control bar

- [x] Depends on: P11b.
- [x] Files: `crates/mosh-core/src/controls.rs` (new), `app/src-tauri/src/view.rs`, `app/src/lib/{StageCard,StageBar}.svelte`, `ARCHITECTURE.md` (Stage controls).
- [x] Change: `stage_controls(state, me)` derives what the stage offers this member (kind, role, entry, skip, volume). `RoomView.nowPlaying` carries it. A bar under the stage shows a Live or Queued badge, elapsed and total time of a queued track, a local volume and Skip, each only when allowed. No wire change.
- [ ] Result: a friend sees what plays, how far in it is, turns it down for themselves and skips it.
- [x] Unit: table tests per role and kind, and a property test that `skip` matches what the reducer accepts and `volume` matches `audible_to`. `npm run build` type-checks the bar.
- [ ] Live: the owner runs the app in Queue mode with two queued files and a live share.
- [x] Perf: n/a.

## P16: queue a pasted link

- [x] Depends on: P15.
- [x] Files: `crates/mosh-engine/src/fetch/` (new), `crates/mosh-engine/src/session{,/queue}.rs`, `crates/mosh-audio/src/file.rs`, `crates/mosh-cli/src/{args,main}.rs`, `app/src-tauri/src/commands.rs`, `app/src/lib/LinkBox.svelte` (new), `ARCHITECTURE.md` (Links).
- [x] Change: a link pasted into the queue downloads on the paster's machine only, through `reqwest` for media files and a user-installed `yt-dlp` for web pages, then queues like a local file. The URL never goes on the wire. No wire change.
- [ ] Result: a friend pastes a song link and the room hears it at its turn.
- [x] Unit: URL checks, routing, redaction, `yt-dlp` arguments and metadata, size and time caps against a local HTTP server and a stub `yt-dlp`, temp files deleted with their entry, one fetch at a time, cancel and leave.
- [ ] Live: the owner pastes a direct MP3 link and a YouTube link with `yt-dlp` installed, in Queue mode.
- [x] Perf: n/a.

## P17: invite gate

- [x] Depends on: the design in `docs/design/invites.md`.
- [x] Files: `crates/mosh-core/src/{lib,invite}.rs`, `crates/mosh-core/src/invite/tests.rs`, `ARCHITECTURE.md` (Invites).
- [x] Change: a pure `Gate` holds the host's invites (random tokens with expiry, use limit, approval and label), knocks, and the admitted, known, kicked and denied devices. It answers each arrival with join, knock or a refusal, and gives the handshake a `DoorList` that runs the same checks. `Gate::vouch` lets a host that took over a room admit its members on their keys (`host-migration.md`). No wire change.
- [ ] Result: the engine can enforce expiry, revocation, use limits and approval with no rule of its own.
- [x] Unit: 49 tests, one per rule in the design's plan, and a property test against a model over random operations, with the clock stepping back, floods that reach the table's caps and pruning, and the door list checked both ways. 20,000 cases pass locally.
- [x] Live: n/a.
- [x] Perf: n/a, at most 64 records, 8 knocks and 256 devices per set, each scanned linearly.

## P18: invites on the wire

- [x] Depends on: P17.
- [x] Files: `crates/mosh-core/src/{wire,room,invite}.rs`, `crates/mosh-engine/src/{host,guest,room,ticket,invite_tests}.rs`, `crates/mosh-engine/tests/*`, `crates/mosh-cli/src/*`, `app/src-tauri/src/commands.rs`, `app/src/lib/{util.ts,Lobby.svelte}`, `ARCHITECTURE.md` (Wire protocol, Security, Invites, App shell), the verify skill's leak check.
- [x] Change: ALPN `audiomosh/3`. `Hello` carries an invite token, `Knocking` and the new refusals join the protocol, and tickets become `mosh2` with a bounded address. One parser takes a bare ticket, a deep link or a page link. The host actor owns the gate, the handshake checks the door list, and knocks wait for Admit or Deny. A member that takes over the room vouches for the old host and every member, so they follow on their keys, the old host closes its knocks with `CLOSE_MOVED`, and only the host invites. The CLI and the app host with one invite without approval.
- [ ] Result: a host makes links that expire, can be turned off, and can ask before letting someone in.
- [x] Unit: engine tests over real connections for each refusal, the knock and its races, rejoins on a key, a new host that lets its room back in on their keys and no one else, a knock at a host that hands off, the door turning tokens away before the actor, the guest's close-code messages, and the parser.
- [x] Live: a `mosh` host and guest join with a `mosh2` ticket over loopback, without audio.
- [x] Perf: n/a.

## P19: open invite links from Discord

- [x] Depends on: P18.
- [x] Files: `site/` (new), `.github/workflows/pages.yml` (new), `.github/CODEOWNERS` (new), `.github/workflows/ci.yml`, `app/src-tauri/{Cargo.toml,build.rs,capabilities/default.json,tauri.conf.json,tauri.dev.conf.json,src/*}`, `app/src/lib/{invite.ts,api.ts,store.svelte.ts,Lobby.svelte}`, `ARCHITECTURE.md` (App shell, Distribution).
- [x] Change: a static page on GitHub Pages opens `audiomosh://join/...` from the link's fragment and offers downloads. The app registers the scheme on each OS, keeps the invite in Rust, and fills the join form without joining.
- [ ] Result: a friend clicks a link in Discord and presses Join. On Linux the app, opened with a link and then handed a junk link and a second room's link by second instances, filled the lobby, refused the junk, asked about the second link, and joined only on the click. The Discord click waits for the page to be live.
- [x] Unit: link handling refuses junk and never replaces a pending invite silently. The page's fragment check (`node --test`).
- [ ] Live: the owner clicks a Dev link on each OS with the app closed and open.
- [x] Perf: n/a.

## P20: invite panel, knocks and admit

- [x] Depends on: P19.
- [x] Files: `crates/mosh-core/src/wire.rs`, `crates/mosh-engine/src/{room.rs,host.rs}`, `app/src-tauri/{Cargo.toml,build.rs,capabilities/default.json,src/*}`, `app/src/lib/*`, `.claude/skills/verify/*`, `ARCHITECTURE.md` (App shell, Invites), `docs/design/invites.md`.
- [x] Change: the host copies links from Rust, sets expiry, approval and one-person links, turns links off, and admits or denies knocks. A guest waits with Cancel. Tickets no longer reach the UI.
- [ ] Result: a host shares a link in Discord and lets friends in with one click each, once per device.
- [x] Unit: store tests for invites and knock cards, the known-devices file, the pending join.
- [ ] Live: the verify skill hosts with an invite and a `mosh` guest joins.
- [x] Perf: n/a.

## P21: one-click YouTube support

- [x] Depends on: P16.
- [x] Files: `crates/mosh-engine/src/tools/` (new), `crates/mosh-engine/src/fetch/{mod,http,ytdlp}.rs`, `crates/mosh-engine/tests/tools_live.rs` (new), `app/src-tauri/src/{tools,commands,main,e2e}.rs`, `app/src/lib/{youtube.ts,youtube.svelte.ts,YouTubeOptIn,YouTubeSettings,InstallYourself,LinkBox,Settings}.*`, the verify skill (journey C), `ARCHITECTURE.md` (Stack, Links, Security, App shell, YouTube links, Settings), `README.md`.
- [x] Change: "Enable YouTube links" in the queue panel downloads the standalone yt-dlp and Deno from their GitHub releases into the app's own folder, checks each file against the SHA-256 sums of the same release and yt-dlp's sums against its embedded OpenPGP key, and swaps files in only once checked. A yt-dlp the user installed wins. AudioMosh's runs with its Deno through `--js-runtimes`. Updates check yt-dlp daily and Deno weekly while links are in use, never while a fetch runs. Settings shows the versions with Update now and Remove. No wire change.
- [ ] Result: on a fresh install on Linux, macOS and Windows, one click installs both and a YouTube link queues and plays.
- [x] Unit: asset choice per OS and CPU, both Deno checksum formats, yt-dlp's real signature and refused tampering, mismatch and signature refusals that leave nothing, version comparison, the daily and weekly rules, retries after a failure, the atomic swap, no swap during a fetch, precedence and `--js-runtimes`; the UI's words with `node --test`.
- [ ] Live: `cargo test -p mosh-engine --test tools_live -- --ignored` downloads and verifies the real files.
- [x] Perf: n/a, a fetch takes a read lock once.

## P22: carry what each share plays

- [x] Depends on: the design in `docs/design/now-playing.md`.
- [x] Files: `crates/mosh-core/src/{lib,playing,wire}.rs`, `crates/mosh-engine/src/{host,guest,room,router}.rs`, `crates/mosh-engine/tests/playing.rs`, `ARCHITECTURE.md` (Core types, Wire protocol, What's playing, Security), `docs/design/now-playing.md`.
- [x] Change: ALPN `audiomosh/5`. `GuestMsg::Playing` and `HostMsg::Playing` carry a share's song (title, artist, a JPEG of at most 128 × 128 and 24 KiB), checked at decode on both sides. The host's `Board` takes songs only from a share's owner for a listed live share, at most one change per share every 2 s with the last one landing, and each writer sends only what changed, after the state that lists the share. `Room::set_playing` and `Room::playing`, restated to every new host.
- [ ] Result: once the readers and the UI land, every member sees the song on a share.
- [x] Unit: the limits and the JPEG check, URLs, paths and other formats refused, the board's rate limit, both messages round-trip and refuse over-limit songs, and loopback tests for forwarding, the limit, clears, late joiners, refusals and a host change.
- [x] Live: n/a, no reader yet.
- [x] Perf: n/a, one frame of at most about 25 KiB per change per listener.

## P23: read what's playing from the shared player

- [x] Depends on: P22.
- [x] Files: `crates/mosh-audio/src/playing/` (new), `crates/mosh-audio/src/control/linux/`, `crates/mosh-engine/src/playing/` (new), `crates/mosh-engine/src/session.rs`, `crates/mosh-engine/tests/watching.rs`, `crates/mosh-cli/src/*`, `app/src-tauri/Info.plist`, `ARCHITECTURE.md`, `docs/design/now-playing.md`.
- [x] Change: MPRIS on Linux, SMTC on Windows and AppleScript for Spotify and Music on macOS, matched to the shared app; the art scaled and re-encoded on the sharer; one watcher per share.
- [ ] Result: `mosh host --publish app:spotify --show-playing` puts Spotify's song in the room.
- [x] Unit: matching players to shares, parsing each OS's answers, the art pipeline, a fake MPRIS player on a private bus.
- [ ] Live: the owner shares Spotify on Linux and macOS, and a friend on Windows.
- [x] Perf: n/a.

## P24: show what's playing

- [x] Depends on: P23.
- [x] Files: `app/src-tauri/src/{playing,commands,main}.rs`, `app/src-tauri/{build.rs,capabilities/default.json,Cargo.toml}`, `app/src/lib/*`, `.claude/skills/verify/**`, `.github/workflows/ci.yml` (mpv in the proof job), `ARCHITECTURE.md` (App shell, Security), `docs/design/now-playing.md`.
- [x] Change: the stage card and the control bar show the song, and each app or everything share has a "Show what's playing" switch, on by default only for known music players.
- [ ] Result: every member sees the song on the stage and it changes with the track.
- [x] Unit: the view, the defaults, art re-encoded before the webview.
- [x] Live: journey D shares mpv through mpv-mpris, a real MPRIS player, and screenshots the stage card before and after a track change.
- [x] Perf: n/a.

## P25: let Discord friends ask to join

- [x] Depends on: P20.
- [x] Files: `crates/mosh-core/src/invite.rs` (`always_ask`), `crates/mosh-engine/src/{ticket.rs,lib.rs}`, `crates/mosh-engine/tests/live.rs`, `app/src-tauri/{Cargo.toml,tauri.conf.json,tauri.dev.conf.json}`, `app/src-tauri/src/{presence/*,invite_link.rs,invites.rs,settings.rs,main.rs}`, `app/src/lib/{settings.ts,settings.test.ts,PresenceSetting.svelte}`, `ARCHITECTURE.md` (Discord Rich Presence, App shell, Settings), `docs/discord.md`.
- [x] Change: a host setting, off by default, puts the address-less join code of an ask-first `Discord` invite on the profile, so friends get Ask to Join; known devices knock through it too. It rotates every 10 minutes and is revoked when the setting, presence or the host role goes, or the room ends. Discord's Join opens the friend's app through `discord-<app id>://`, and the code fills the join form like a link. No wire change.
- [x] Result: a friend clicks Ask to Join on the host's profile, then Join, and the host sees the knock card.
- [x] Unit: the join code and its parse limits, the activity's secret, the IPC events, subscribe and answers, the offer's mint, rotate and withdraw rules, the task's ask, decline and listen flows, the follower over a real host, the reserved label, the scheme, the setting.
- [x] Live: the owner's steps in `docs/discord.md`, passed on 2026-12-08 with AudioMosh 0.3.0.
- [ ] Live: `cargo test -p mosh-engine --test live -- --ignored` for the dial by id alone.
- [x] Perf: n/a.

## P26: repeat a song

- [x] Depends on: P21.
- [x] Files: `crates/mosh-core/src/{room,wire,controls}.rs`, `crates/mosh-engine/src/session/queue.rs`, `crates/mosh-engine/tests/queue.rs`, `app/src-tauri/src/{view,commands}.rs`, `app/src/lib/{api.ts,store.svelte.ts,repeat.ts,repeat.test.ts,StageBar.svelte,QueuePanel.svelte,Icon.svelte}`, the verify skill's queue journey, `ARCHITECTURE.md` (core types, Queue mode, Wire protocol, Stage controls, queue playback, App shell).
- [x] Change: a queue entry can play again: Loop on the stage bar until someone turns it off, and Play again (×2 to ×10) and Loop on each queue entry. Only the entry's owner and the host set it (`SetRepeat`). A repeat goes back in as its owner's next track in the owner's own slots, so friends still take turns, and an entry counts once against its owner's share. `TrackEnded` names its play. Wire change: `audiomosh/7`.
- [ ] Result: a friend loops a song, or queues it three times, and the room hears it between friends' tracks.
- [x] Unit: reducer tests per rule, a property test that every requeue leaves each slot's owner as an `Enqueue` would, the stage bar's `repeat` flag against the reducer, and `repeat.ts` under `node --test`. Engine tests record a guest's track set to ×3 at the host (440 Hz for three times its length) and loop a track until it is turned off.
- [x] Live: the proof gallery's queue journey loops the track on stage and sets a queued entry to ×3, and screenshots both.
- [x] Perf: n/a, one requeue per play.

## P27: show a paused song

- [x] Depends on: P24, and the owner's ask on 2026-12-08: "on the open play when your music is paused, include a preview of the song information that you have paused or currently selected."
- [x] Files: `crates/mosh-core/src/{playing,wire}.rs`, `crates/mosh-audio/src/playing/{mod,linux,windows,osa}.rs`, `crates/mosh-engine/src/playing/*`, `crates/mosh-engine/tests/{playing,watching}.rs`, `crates/mosh-cli/src/main.rs`, `app/src-tauri/src/{playing,commands}.rs`, `app/src/lib/{api.ts,store.svelte.ts,StageCard,StageBar,SourceRow,YourAudio}.svelte`, `app/src/app.css`, `.claude/skills/verify/**`, `ARCHITECTURE.md` (Core types, Wire protocol, What's playing, Security), `docs/design/now-playing.md`.
- [x] Change: ALPN `audiomosh/8`. `Playing` gains `paused`. When no player of an app share plays, the reader falls back to a paused one of the shared apps: MPRIS `Paused`, SMTC `Paused`, AppleScript `paused`. A stopped player, or one with no track, still shows nothing, and a share of everything never falls back. The host paces flips like any change. The stage card and the share rows show a paused song with dimmed art, and they and "Your audio" show a Paused badge, and the stage card says Paused instead of Playing.
- [ ] Result: a paused Spotify share on Linux shows its song as paused to every member and flips to playing on resume.
- [x] Unit: the board paces flips, the wire refuses a paused byte other than 0 or 1, every OS's pick prefers a playing player and keeps what shows beside a late one, the Linux reader against fake MPRIS players (paused, playing again, stopped, no track, a paused shared player against an unshared playing one), the watcher says each flip once with the same art, the app keeps the art across a flip, and loopback tests for the flag reaching every member and the pacing.
- [x] Live: journey D pauses mpv and screenshots the stage card and the share row with the paused song, then plays it again.
- [x] Perf: n/a.

## P28: a personal library

- [x] Depends on: P20, P21, P26.
- [x] Files: `crates/mosh-engine/src/fetch/{mod,ytdlp,http}.rs`, `crates/mosh-engine/src/{session.rs,session/queue.rs,lib.rs}`, `crates/mosh-audio/src/file.rs`, `crates/mosh-engine/tests/{queue,queue_url}.rs`, `app/src-tauri/src/{library,files,commands,settings,main}.rs`, `app/src/lib/settings{.ts,.test.ts}`, `ARCHITECTURE.md` (Links, Library, Settings), then the panel: `app/src/lib/{library.ts,library.test.ts,library.svelte.ts,LibraryPanel,LibrarySettings,LibraryButton}`, with `App`, `Lobby`, `QueuePanel`, `Settings`, `Icon`, `api.ts`, `dialog.ts` and `store.svelte.ts`, and the verify skill's queue journey.
- [x] Change: an opt-in switch, "Save every download to my library", off by default, moves a fetched link into a library folder in the app's local data folder, under a random name with its media extension, and indexes it in `library.json`. Local files the user picks join the same index by path, never copied. A pasted link the library holds queues its saved file with no download. Removing a saved download deletes its file once the queue lets go; removing a local file only forgets it. No wire change.
- [ ] Result: a pasted YouTube song stays in the library after it plays and queues again with no download; local files can be added; every entry and the total show sizes; big or old downloads can be removed from the panel.
- [x] Unit: the index's field-by-field load, its limits, the damaged file kept aside, dedupe by key, totals, kept files outliving their track and the session, a temporary download living through its repeats and a loop, removal of downloads but never local files, holds shared by queued copies, missing files. `library.ts` under `node --test`: sizes, days, search, sort, and the removals the limit suggests.
- [x] Live: the proof gallery's queue journey turns on saving in Settings, pastes a link to a local server, adds a local file, screenshots the panel with sizes and the total, queues the saved song from the panel and pastes its link again while the server sees one download, then removes both: the saved file goes, the local file stays.
- [x] Perf: n/a, a listing stats each file once.

## P29: pitch and speed apart

- [x] Depends on: P13.
- [x] Files: `crates/mosh-core/src/{room,wire}.rs`, `crates/mosh-audio/{Cargo.toml,src/effects.rs,examples/effects_proof.rs}`, `crates/mosh-engine/tests/queue.rs`, `app/src-tauri/src/{view,commands}.rs`, `app/src/lib/{api.ts,effects.ts,effects.test.ts,EffectsPanel.svelte}`, the verify skill's queue journey and effects charts, root `Cargo.toml` (dev opt-level), `ARCHITECTURE.md` (core types, Wire protocol, queue playback, Stage controls, Security, Later).
- [x] Change: `Effects` gains `pitch: Option<i8>`: `None` moves the pitch with the speed as P13 does, and semitones (-12 to 12) set it apart through `audio-stretch` (MIT, pure Rust), so the speed keeps the pitch and the pitch keeps the speed. Each way through the chain keeps its own place in the track, so a change of way picks the track up where it plays. The panel gains a pitch slider and a "Pitch moves with speed" box. Wire change: `audiomosh/13`.
- [ ] Result: a friend speeds a song up without the chipmunk voice, or moves its key without its tempo.
- [x] Unit: pitch +12 semitones at 100 % turns 440 Hz into 880 Hz in the same 2 s (and -12, +7 within 10 cents); 125 % at the same pitch keeps 440 Hz in four fifths of the time; a change of way lands within 4 frames of where the old way played; a stretch starts and stops where the track is, with no gap; a stretch follows a new pitch in place. The engine records +12 semitones at the host: 880 Hz over the same 100 packets. Reducer and wire tests for the pitch limit; `effects.ts` labels and limits under `node --test`.
- [x] Live: the proof gallery's queue journey unticks "Pitch moves with speed" on the Nightcore track and raises the pitch 2 semitones (`c-effects-pitch`); charts measure pitch and tempo apart before and after.
- [x] Perf: the stretcher runs on the playback thread, one 20 ms frame at a time, built only while the pitch is apart; `audio-stretch` and `rustfft` build optimized in dev builds too.

## P30: let the room press Next, Previous and Play/Pause

- [x] Depends on: P15 (stage controls), P23 (players matched to a share).
- [x] Files: `crates/mosh-core/src/{remote,room,wire,controls,handoff,lib}.rs`, `crates/mosh-audio/src/control/`, `crates/mosh-engine/src/{room,host,guest,session,lib}.rs`, `crates/mosh-engine/src/handoff/`, `crates/mosh-engine/tests/remote.rs` (new), `crates/mosh-cli/src/*`, `.claude/skills/verify/**` (journey F), `ARCHITECTURE.md` (Core types, Wire protocol, Stage controls, Room control, Security).
- [x] Change: ALPN `audiomosh/15`. A member presses a fixed `MediaAction` on the stage share; the host checks who may, limits the rate and passes it to the sharer alone; the sharer runs it in the share's hand-off task on its matched MPRIS player, only while the share holds the stage, and the answer goes back to the presser alone. The sharer publishes what its player offers and whether guests may press (off by default). `StageControls` gains `next`, `previous` and `play_pause`. The CLI gains `--let-room-press` and `--keys-from-stdin`.
- [x] Result: on Linux a member presses Next on the stage card and the sharer's player skips (the app's keys landed in P31).
- [x] Unit: permissions, rate limits, forwarding to the sharer alone, answers to the presser alone, the flood cap, the stage flags against the desk, the press and the hand-off in a model test, MPRIS keys on a private bus, the sharer's own consent check.
- [x] Live: journey F, `mosh host --publish app:mpv --let-room-press` and `mosh join --keys-from-stdin` pressing Next on mpv through mpv-mpris, in CI's proof job.
- [x] Perf: n/a, a press is a few bytes, at most one per share per second.

## P31: media keys on the stage bar

- [x] Depends on: P30.
- [x] Files: `app/src-tauri/{build.rs,capabilities/default.json}`, `app/src-tauri/src/{main,commands,handoff,settings,view}.rs`, `app/src/lib/{presses.ts,presses.test.ts,StageBar.svelte,AudioSettings.svelte,Icon.svelte,api.ts,store.svelte.ts,settings.ts,settings.test.ts}`, `.claude/skills/verify/**` (journey J), `ARCHITECTURE.md` (Stage controls, Room control, Settings).
- [x] Change: Previous, Play/Pause and Next on the stage bar for a live share, each only when `StageControls` allows it. A press waits for its answer, shows a tick when done and a toast when refused. The app serves the room's presses and announces each share's keys. Settings gains "Let the room control my player" (`roomControl`), off by default, applied to live shares at once. No wire change.
- [x] Result: on Linux a member presses Next on the stage card and the sharer's MPRIS player skips; the host refuses a guest until the sharer lets the room.
- [x] Unit: the stage flags in `RoomView` per member and consent, the press answers' text, the settings field, the setting reaching a new share and every live share at this member and the host, the press state machine (wait, tick, refusal, give up, host change), and every registered command allowed in `build.rs` and the capability.
- [x] Live: journey J, the app and a `mosh join` guest pressing mpv's keys through mpv-mpris, in CI's proof job.
- [x] Perf: n/a.
- [ ] Windows and macOS: their keys landed in #106 (`control::media`), so the bar offers them there too. Tested live on Linux only; the owner tests macOS and friends Windows.

## P32: bars that follow the music

- [x] Depends on: P24 (the stage card's song and art).
- [x] Files: `crates/mosh-audio/{Cargo.toml,src/levels.rs,src/receive.rs,src/playback.rs,src/lib.rs}`, `crates/mosh-engine/src/session.rs`, `crates/mosh-engine/tests/session.rs`, `app/src-tauri/src/{levels.rs,commands.rs,main.rs}`, `app/src-tauri/{build.rs,capabilities/default.json}`, `app/src/lib/{StageCard.svelte,levels.ts,levels.test.ts,api.ts}`, `.claude/skills/verify/**` (journeys B and G), `.github/workflows/ci.yml` (matplotlib for G's chart), `ARCHITECTURE.md` (Stack, Audio pipeline, Stage visualizer, App shell).
- [x] Change: each member measures the stage it hears after decode, or its own live share on stage from what it sends, in seven log-spaced bands with attack and decay, off the audio callback. The app sends the levels as `stage://levels` about 30 times a second while the stage card shows and the stage sounds, and the bars follow them in place of the canned animation. Reduced motion holds a calm level. The bars take the hue of the song's art. No wire change.
- [ ] Result: the owner sees the bars follow a song on Linux and macOS, and a friend on Windows.
- [x] Unit: a 60 Hz tone lifts the lowest band and leaves the top band low, 5 kHz does the reverse, silence falls to 0 within 500 ms, equal sines read equally in every band and at every device rate, nothing is measured unasked, the mixer measures only the analyzed stream, a loopback guest and host follow the stage, the frames sent, the bar heights, when the page asks, the art's hue.
- [x] Live: journey B reads the bar heights while `mosh host` plays 440 Hz, and the gallery shows the stage card. Journey G has `mosh host` play a beat from its queue: the app samples its bars for 10 s, and `beat.py` correlates each bar with its band of the recording, with a chart and a close-up GIF in the gallery. The cloud session ran the proof job itself on a private PipeWire with only a null sink.
- [x] Perf: 5 to 6 µs per 10 ms block at 48 kHz, about 0.06% of one core, adding 3 to 6 µs to a one-stream mix block of 32 to 35 µs, and nothing while no one shows the bars.

## P33: one app, with Get dev builds

- [x] Depends on: P14 (updates), the move notice in AudioMosh Dev's last builds, the downgrade check, and the owner's ask on 2026-12-08: "lets make it so that the prod and dev versions can be 'the same client' and I just have a checkbox that lets me pick the dev branch for updates and if I uncheck that toggle I can go back to the last stable prod release."
- [x] Files: `app/src-tauri/{Cargo.toml,tauri.conf.json,capabilities/default.json,src/{update,settings,links,invites,invite_link,e2e,main}.rs}` (`tauri.dev.conf.json` and `MoveNotice.svelte` go), `app/src/lib/{update.ts,updater.svelte.ts,settings.ts,api.ts,UpdateSettings,UpdateBanner,AboutSettings,Lobby,App}.svelte`, `.github/scripts/{channel-version,check-signing,updater-manifest,publish-dev,test-channels}.sh`, `.github/workflows/{bundle,dev,ci}.yml`, `.claude/skills/verify/**`, `ARCHITECTURE.md` (Updates, Distribution, Settings), `docs/releasing.md`, `README.md`.
- [x] Change: dev builds are AudioMosh itself. `updateChannel` in `settings.json` picks the endpoint at run time: `latest.json` of the newest release, or `update.json` on the `dev` prerelease. A comparator allows an older version only for a dev build going back to stable, never below its base. `dev/latest.json` and AudioMosh Dev's files stay frozen for its old installs.
- [ ] Result: the owner ticks the box on a stable install, gets a dev build, unticks it and goes back to stable, on Windows, macOS and Linux.
- [x] Unit: the comparator (dev to stable only, no older stable, no older dev), the endpoint per channel, the settings round trip, the channel's versions, manifests and publish rules (`test-channels.sh`), the checkbox's labels and the switch in `update.test.ts`.
- [x] Live: journey A screenshots Settings, About, Updates with the box off and on.
- [x] Perf: n/a.

## P34: theme the room from the song on stage

- [x] Depends on: P32 (the stage bars) and P24 (the song's art).
- [x] Files: `app/src/lib/{theme.ts,theme.test.ts,bars.ts,bars.test.ts,album.svelte.ts,StageBars.svelte,StageCard.svelte,appearance.ts,appearance.test.ts,css.test-util.ts,levels.ts,levels.test.ts,settings.ts,settings.test.ts,AppearanceSettings.svelte}`, `app/src/{App.svelte,app.css}`, `app/tsconfig.json`, `app/src-tauri/src/settings.rs`, `downgrade/fixtures/settings.json`, `.claude/skills/verify/**` (journeys D and G, `beat.py`, `verify.sh`, `ci.sh`), `ARCHITECTURE.md` (Stage visualizer, App shell, Settings).
- [x] Change (built in #110; P35 later replaced the glow and haze with its drifting fields): the stage card shows a 112 px cover with a soft glow in its two leading colors. A new accent choice, Album art, on by default and saved as its own field, `albumAccent`, so older builds still read `accent`, takes the app's accent from the cover, moving only lightness until every token meets the WCAG AA rules `app.css`'s accents meet, and a very slow haze of the two colors drifts behind the window; the colors fade over 2 s when the song changes, and reduced motion stops the drift. A button on the stage card cycles the bars through four styles (bars, mirror, peaks, wave), saved per device as `stageBars`. Nothing goes on the wire. Five journey G nits: a chart failure never changes `beat.py`'s verdict, `rec_card` clamps its crop to the screen, G's host runs 120 s of a 150 s beat, `beat.js` reads an untransformed bar as idle, and G pastes only into a masked field and says so.
- [ ] Result: the owner sees the room change color with the song on Linux and macOS, and a friend on Windows.
- [x] Unit: the palette of a cover (two hues, one hue, gray, dark, a throwing canvas), `albumTokens` against the AA rules for about 1,500 palettes in both themes, the style cycle, the peak caps and their fall in a silence, the wave's path and the still frames, the grounds `theme.ts` checks against `app.css`'s, the accent group's choice saved as `albumAccent` beside `accent`, and the Rust settings parse `albumAccent` and `stageBars` field by field: Album art is on in a new file and in an older build's file left on violet, and off where that file holds another color.
- [x] Live: journey D reports each cover's accent and mood and checks they differ and that white on the strong accent is 4.5:1 or better, with a clip across the song change. Journey D also shows Settings with Album art picked. Journey G presses the style button and checks each style drew itself and moved with the beat, and that the peaks caps land on their bars in a rest of the beat, with a clip of each.
- [x] Perf: the web process's CPU in the proof rig (Xvfb with no GPU, WebKitGTK 2.52), 20 s samples, 3 or more each. The first haze, a 150% layer drifting every frame, cost 89 to 94% of one core with nothing else moving, against 0.4 to 0.6% still. Stepped once a second in the window's own background it costs 2.2 to 2.5% against 0.7% still. In a room the status dots' pulse, which `main` has, already repaints the window every frame (63 to 67% with no cover), and the haze's gradients raise that to 91%.

## P35: the room's look from the album art

- [x] Depends on: P34 (the cover's palette and Album art).
- [x] Files: `app/src/lib/{theme.ts,theme.test.ts,drift.ts,drift.test.ts,Backdrop.svelte,album.svelte.ts,appearance.ts,appearance.test.ts,Lobby.svelte,Wordmark.svelte,StageCard.svelte,Members.svelte,QueuePanel.svelte,YourAudio.svelte,Header.svelte,StatusBar.svelte}`, `app/src/{App.svelte,app.css}`, `.claude/skills/verify/**` (journey D), `ARCHITECTURE.md` (Stage theme), `docs/design/album-theme.md` and its before and after shots.
- [x] Change: the cover's colors become four soft fields that drift behind the whole window, tone-mapped into a band where text keeps its contrast, and the room's regions lose their panels and borders. With no cover, or Album art off, the window shows a default ground of dim violet and teal on navy. Reduced motion holds a still frame and a hidden window paints nothing. The lobby follows the home screen of the Settings prototype. No wire or settings change.
- [ ] Result: the owner sees the room take each song's colors on Linux and macOS, and a friend on Windows.
- [x] Unit: the swatches of known covers, the look of 320 generated covers in both themes and the default ground under each named accent against the WCAG rules on both corners, the band, the fallbacks, the layer alphas `app.css` draws, the drift paths.
- [x] Live: journey D reports each cover's accent, mood and ground, checks they differ, that the backdrop drifts, that white on the strong accent keeps 4.5:1 and the text 7:1 on the ground.
- [x] Perf: the CPU of the app and the X server in the proof rig (Xvfb with no GPU, WebKitGTK 2.52, debug build), 20 s samples. Each update of the drift repaints the whole window. In the 1100 × 720 lobby the drift at 12 updates a second cost 18 to 20% of one core against 4.2% stopped, the same with the canvas shrunk to 64 × 40 CSS px, and 33 to 36% filling a 1920 × 1080 screen. At 6, the build's rate, three interleaved rounds give medians of 10.5% in the lobby against 4.1% on `main`, 26.6% in a hosted room against 19.9%, and 18.6% filling a 1920 × 1080 screen against 4.2%. Reduced motion and a minimized window cost 0.1% at most.

## P36: round robin turns that follow the song

- [x] Depends on: P35's room look, #144's `/21` and song progress, and #147's Ready to play list.
- [x] Files: `crates/mosh-core/src/{turns.rs,songwatch.rs,room.rs,wire.rs}`, `crates/mosh-engine/src/{host.rs,guest.rs,room.rs}`, `crates/mosh-engine/tests/turns.rs`, `crates/mosh-cli`, `app/src-tauri/src/{view.rs,commands.rs,settings.rs}`, `app/src/lib/{turns.ts,sequencer.ts,ready.ts,TurnStatus.svelte,TurnSlots.svelte,Sequencer.svelte,ReadyList.svelte,SourceRow.svelte,ModeControl.svelte,StageCard.svelte,HostSettings.svelte}`, `downgrade/fixtures/settings.json`, `.claude/skills/verify/**` (journey S), `ARCHITECTURE.md` (Round robin turns, Settings), `docs/design/round-robin-turns.md`.
- [x] Change: in round robin the stage moves when the member's songs end, not on a timer. The host builds a sequence of member blocks in a step-sequencer dialog, or picks In turn, Snake or Shuffle, with song or time slots, and sets the defaults in Settings. Ready to play shows the round as one bar of marked slots, a status line with Now and Next, and each row's turns. A 0.4.0 peer sees a plain round robin.
- [ ] Result: the owner hosts a round with friends on Linux and macOS, and a friend on Windows joins it.
- [x] Unit: the presets, Shuffle's order, each way a song and a turn end and their marks, joins, leaves, sit-outs and away members, a saved change mid-round, the hand-off, the limits a frame is parsed with, the `/20` view, the settings fields, the letters and the sequencer's keyboard.
- [x] Live: journey S builds "A A BBB C" in the sequencer with the mouse and the keyboard, plays a round where songs end by themselves, with a Skip and a Pass, and has a member join and leave; the stage went ada, bo, cy, ada, bo, cy with each turn as long as its songs.

## Invite links on audiomosh.party

The app writes `https://audiomosh.party/join/#<ticket>` into new links. The owner asked for it on 2027-01-01 ("invite links generated in the app still use the github link"), ahead of the first condition below. Design: `docs/design/invites.md`, "The page on audiomosh.party".

What was to be true first, and where each stood on 2027-01-01:

- [ ] A stable release that contains #278 has been the latest for two weeks. Not met: 0.5.0, the latest release, is older than #278, and so is every build numbered 0.5.1. So a friend on 0.5.1 or older who pastes a new link into the join box gets "That is not a valid AudioMosh invite." Clicking the link works, because the page hands the app `audiomosh://join/<ticket>`, and the page's copy says so. The next stable release closes this through the updater.
- [x] `node site/test/served.cjs https://audiomosh.party` passes, and the last `site-cloudflare` run on `main` is green (run on `fcb8727`).
- [ ] The zone is hardened: Always Use HTTPS, minimum TLS 1.2, SSL Full (strict), DNSSEC, and Rocket Loader, Email Address Obfuscation, Web Analytics injection and Bot Fight Mode off. The domain renews by itself and the registrar and Cloudflare accounts use two-factor sign-in. Owner's check: not verified by the PR.
- [ ] The owner has closed or accepted the Cloudflare token risk in the design ("Residual risks the domain adds"). Owner's call.
- [ ] Nothing but the `audiomosh-site` Pages project answers on `audiomosh.party`: no Worker route and no rule on the apex. Owner's check: not verified by the PR.

The change:

- [x] `crates/mosh-engine/src/ticket.rs`: `JOIN_PAGE` is `https://audiomosh.party/join/`. Both entries of the accepted-pages list stay, GitHub's included, for good.
- [x] `ARCHITECTURE.md` (Tickets, Invite links), `docs/design/invites.md` (section 8, "What the join box and the deep link accept", "When links moved") and `docs/discord.md`: the written address.
- [x] `site/join/index.html`: a line for the friend whose older AudioMosh refused a pasted link.
- [x] `.github/workflows/pages.yml` and the GitHub Pages setting are untouched. Links in Discord history point there and must work for as long as their invites do. Never set a custom domain on the repository's GitHub Pages: it would redirect those links to the domain.
- [ ] Live: a link copied from the new build opens the page on `audiomosh.party` and the app from it, on each OS, and a link copied from 0.5.0 still opens the page on GitHub.
