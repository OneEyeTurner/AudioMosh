# AudioMosh build plan

This plan takes AudioMosh from an empty repository to a room where friends share app audio on Linux and macOS, with Windows built in CI. Each PR is one change with its own evidence. Check a box only with evidence linked or quoted in the PR.

## Landing order and dependencies

| PR | Title | Depends on | Branches from |
|---|---|---|---|
| P0 | skeleton: docs, workspace, `mosh-core` stubs | none | initial commit on `main` |
| P1 | `chore(app): scaffold Tauri app and CI` | P0 | `main` |
| P2 | `feat(core): room reducer and wire format` | P0 | `main` |
| P3 | `feat(core): jitter buffer and drift controller` | P0 | `main` |
| P4 | `feat(engine): iroh host router and guest client` | P2 | `main` after P2 |
| P5a | `feat(audio): opus codec, receive pipeline, playback` | P2, P3 | `p5-audio-base` |
| P5b | `feat(audio): Linux PipeWire capture` | P2 | `p5-audio-base` |
| P6 | `feat(cli): host, join, publish and record` | P4, P5a, P5b | `main` after P5 |
| P7 | `feat(app): room UI on the engine` | P1, P6 | `main` after P6 |
| P8 | `chore(skills): project verification skill` | P6, P7 | `main` after P7 |
| P9 | `feat(engine): macOS process-tap capture` | P5 | `main` after P5 |
| P10 | `feat(engine): Windows process-loopback capture` | P5 | `main` after P5 |
| P11 | `feat(engine): file sources and queue playback` | P6 | `main` after P6 |
| P12 | `ci(release): build AppImage, dmg and exe on tags` | P7 | `main` after P7 |
| P13 | `feat(engine): send-side effects` | P5 | `main` after P5 |

P1, P2 and P3 are independent and run in parallel. P4, P5a and P5b run in parallel: `mosh-audio` does not depend on networking. `p5-audio-base` is P2 plus P3 plus the empty `mosh-audio` crate. P9, P10, P11 and P13 are independent of each other. P7 changes the interaction and waits for the owner's review before merge.

## P1: Tauri app and CI

- [ ] Depends on: P0.
- [ ] Files: `app/**`, `.github/workflows/ci.yml`, root `Cargo.toml` (`members`).
- [ ] Change: Tauri 2 + Svelte 5 + TypeScript app that opens one window, with strict CSP and no plugins beyond the defaults. CI runs fmt, clippy and tests on Linux, macOS and Windows, and builds the app on Linux.
- [ ] Result: `npm --prefix app run tauri dev` opens an AudioMosh window.
- [ ] Unit: `cargo test --workspace` passes.
- [ ] Live: launch the dev app on Linux and screenshot the window.
- [ ] Perf: n/a, no runtime path yet.

## P2: room reducer and wire format

- [ ] Depends on: P0.
- [ ] Files: `crates/mosh-core/src/{ids,room,wire}.rs`.
- [ ] Change: the types and functions in `ARCHITECTURE.md` (Core types, Wire protocol), with every limit enforced at decode.
- [ ] Result: the reducer implements all four modes. Control frames and datagram headers round-trip and reject bad input.
- [ ] Unit: table tests for each intent in each mode. Round-trip tests for every message. Rejection tests for oversized frames, long names, bad datagram kinds. A property test that `epoch` rises on every change and that no stage or vote points at a missing stream.
- [ ] Live: n/a, pure library. P6 drives it end to end.
- [ ] Perf: n/a.

## P3: jitter buffer and drift controller

- [ ] Depends on: P0.
- [ ] Files: `crates/mosh-core/src/playout.rs`.
- [ ] Change: `JitterBuffer` (reorder by wrapping `seq`, report `Packet`, `Lost`, `NotYet`, bounded size) and `DriftController` (smoothed fill to a resample ratio within ±0.5%).
- [ ] Result: a simulated sender and receiver with clocks 0.1% apart keep the delay near target for 10 simulated minutes, and return to it when playback resumes after an outage.
- [ ] Unit: reorder, loss, duplicate, late, wraparound, stall skip and far-jump confirmation cases. The simulated drift test above, in both directions, with 5% random loss and up to 60 ms jitter, and outages of 0.6 s, 1.2 s and two 0.6 s drops 0.4 s apart.
- [ ] Live: n/a, pure library.
- [ ] Perf: the simulation measures delay itself as the PCM queue plus the jitter buffer's pending sequences, not the controller's own error. After a 5-second settle the delay stays at most 60 ms above target, the mean of the last 5 minutes is within 5 ms of target and within 2 ms across clock offsets, and the queue never runs dry. After an outage the delay is within 60 ms of target once playback resumes. `lost` minus `late` equals the packets the simulation dropped. Fails on any.

## P4: iroh host router and guest client

- [ ] Depends on: P2.
- [ ] Files: `crates/mosh-engine/**` (new crate), root `Cargo.toml` dependencies.
- [ ] Change: endpoint with a persistent key, ticket create and parse, host accept loop with `Hello` secret check, control loop over the reducer, datagram forwarding with stamping, validation and the 100 packets per second cap. Guest connect, control client, datagram send and receive.
- [ ] Result: two in-process endpoints join a room, exchange state and forward datagrams.
- [ ] Unit: wrong secret rejected. A forged `member` byte is restamped. Datagrams for unpublished sources are dropped. The rate cap holds.
- [ ] Live: two `mosh-engine` test endpoints on this machine connect through iroh with relays on.
- [ ] Perf: host forwarding adds under 2 ms at p99 on loopback, measured over 10,000 datagrams.

## P5a: codec, receive pipeline, playback

- [ ] Depends on: P2, P3.
- [ ] Files: `crates/mosh-audio/src/{codec,receive,playback,send}.rs`.
- [ ] Change: Opus encode and decode at 48 kHz stereo 20 ms with FEC. Per-stream receive pipeline (jitter buffer, decode with FEC and PLC, drift-corrected resample, mix). `cpal` playback fed through an SPSC ring. Send framing into 960-sample Opus frames.
- [ ] Result: packets in, continuous audio out at the device rate.
- [ ] Unit: a sine survives encode and decode at its frequency. The receive pipeline, fed packets with loss and jitter, renders without gaps.
- [ ] Live: playback into a null sink, recorded back with `pw-record`, holds the tone. Nothing plays on the owner's speakers.
- [ ] Perf: encode plus decode per 20 ms frame under 1 ms on this machine.

## P5b: Linux PipeWire capture

- [ ] Depends on: P2.
- [ ] Files: `crates/mosh-audio/src/capture/**`.
- [ ] Change: list apps, capture chosen apps, capture everything except AudioMosh and excluded apps, capture an input device. Stubs that return an unsupported error on macOS and Windows.
- [ ] Result: 48 kHz stereo samples from a chosen app arrive through an SPSC ring.
- [ ] Unit: app matching by binary and by name. Exclusion always contains AudioMosh's own process.
- [ ] Live: a `pw-play` tone into a null sink, captured by app name, holds 440 Hz. Everything-except mode skips an excluded app.
- [ ] Perf: n/a, the capture rate is set by PipeWire.

## P6: session glue and CLI

- [ ] Depends on: P4, P5a, P5b. Branch `p6-session-cli` is P4 with P5a and P5b merged.
- [ ] Files: `crates/mosh-engine/src/session.rs` (new) and small changes to `room.rs` there, `crates/mosh-cli/**` (new), `crates/mosh-core/src/room.rs` (Open-mode auto stage), `crates/mosh-audio/src/capture/**` (Discord share detection).
- [ ] Change: a `Session` that joins a `Room` to audio. Published sources run capture or a test tone through `Sender` into `send_audio`. Received audio goes to a device, a WAV file or nowhere. Subscriptions follow the listen mode and the stage. The `mosh` CLI drives it. In Open mode an empty stage goes to the first published stream. `capture::discord_share_active()` reports a Discord screen share that captures every output stream. The UI will warn with it, and live tests refuse to play sound while it is true.
- [ ] Result: two `mosh` processes on this machine share a tone through a room, and nothing is audible.
- [ ] Unit: argument parsing. Listen mode to subscription set. Open-mode auto stage in the reducer.
- [ ] Live: `mosh host --name host --publish tone:440 --output none` and `mosh join - --name guest --output wav:<file> --duration 30` with the ticket on stdin, with relays disabled and again with relays on. Both default to the name in `$USER`, and the room refuses a second member with a name already taken, so each gets its own `--name`. The recording holds 440 Hz within 1 Hz, with no gap longer than 40 ms after the prebuffer.
- [ ] Live, guarded: with real playback into a null sink and `--publish everything`, AudioMosh's own playback is not captured. Runs only when `discord_share_active()` is false.
- [ ] Perf: end-to-end delay from send to WAV output between 150 ms and 250 ms, measured with timed tone bursts.

## P7 to P13

Sections are written when each PR's dependencies land, using the same boxes.
