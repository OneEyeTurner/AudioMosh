# AudioMosh architecture

AudioMosh lets a small group of friends share live audio from their computers into one room while they talk in Discord. There is no bot and no central server. One friend hosts a room, the others join with a ticket string, and audio travels peer to peer over encrypted QUIC.

This file is the design sketch. Change it in the same PR as any change that departs from it, and record who accepted the change.

## Goals and limits

- Rooms hold up to 16 members. The design targets 2 to 8.
- Music tolerates delay, conversation does not. Playout delay targets 150 ms to 250 ms, which buys simple, clean audio over low latency.
- Platforms: Linux and macOS are tested directly. Windows builds in CI and is tested by friends.
- The app is portable: one AppImage, one `.app`, one `.exe`. Nothing to install on a server.

## Stack

| Concern | Choice | Why |
|---|---|---|
| App shell | Tauri 2 + Svelte 5 + TypeScript | Small binary. The webview draws UI only, so its WebRTC support does not matter. |
| Networking | `iroh` 1.x | Peer-to-peer QUIC with hole punching, relay fallback, end-to-end encryption, Ed25519 identities. |
| Codec | Opus (`opus` crate, libopus) | 48 kHz stereo at 128 kbps. Built-in packet loss concealment and forward error correction. |
| Playback and input devices | `cpal` | Cross-platform device I/O. |
| App and system capture | PipeWire (Linux), Core Audio process taps (macOS 14.2+), WASAPI process loopback (Windows) | Per-app capture needs native APIs on every OS. |
| File decode | `symphonia` | Pure Rust decoders for common formats. |
| Resampling | `rubato` | Pure Rust. Used for device rate conversion and drift correction. |
| Wire format | `postcard` + `serde` | Compact, schema-in-code, bounded decoding. |

## Topology: host star with forwarding

Two shapes were sketched.

- **A. Host star (chosen).** The room creator is the host. Each guest holds one connection, to the host. The host owns the room state, applies every change, and forwards audio packets to the members who subscribe to each stream, without decoding them.
- **B. Full mesh with replicated state.** Every member connects to every other member, sends its audio directly, and replicates room state through gossip with conflict resolution.

A wins because room state has one owner and one write path (intent to host, host reducer, snapshot to all), and a guest needs one connection and no merge logic. B costs N² connections and a conflict-resolution scheme.

A's costs, accepted for now:

- The host's upload carries every forwarded stream. One 128 kbps stream to 7 listeners is about 1.1 Mbps with overhead. Four streams in mix mode to 7 listeners is about 4.2 Mbps.
- The room ends when the host leaves. Host handoff to the oldest member is a later upgrade.

The host is also a member. Its own sources and its own playback attach to its router through in-process channels, so the router has one code path for local and remote members.

## Crates

```
crates/mosh-core    pure logic: ids, wire format, room reducer, jitter buffer, drift control. No I/O, no async.
crates/mosh-audio   audio I/O: Opus codec, capture, playback, receive pipeline. No networking.
crates/mosh-engine  networking (iroh endpoint, host router) and the session glue between rooms and audio.
crates/mosh-cli     headless binary for hosting, joining and recording. The verification driver.
app/                Tauri app. src-tauri depends on mosh-engine. Commands stay thin.
```

`mosh-audio` and the networking half of `mosh-engine` do not depend on each other, so audio and networking build and test apart. `mosh-core` may depend on pure Rust libraries but never on sockets, threads, clocks or devices. Time enters as a `now_ms: u64` argument. That keeps every rule in the core testable without hardware or network.

## Core types (`mosh-core`)

```rust
// ids
pub struct PeerId(pub [u8; 32]);   // iroh endpoint public key
pub struct MemberIdx(pub u8);      // host-assigned, compact alias for a PeerId in this room
pub struct SourceId(pub u8);       // a member's source slot
pub struct StreamKey { pub member: MemberIdx, pub source: SourceId }

// room
pub struct RoomState {
    pub epoch: u64,                              // increments on every change
    pub members: BTreeMap<MemberIdx, Member>,
    pub mode: Mode,
    pub stage: Option<StreamKey>,                // the stream everyone hears by default
    pub queue: Vec<QueueEntry>,
    pub next_queue_id: u32,                      // id for the next QueueEntry
}
pub struct Member { pub peer: PeerId, pub name: String, pub sources: BTreeMap<SourceId, SourceInfo>, pub vote: Option<StreamKey> }
pub struct SourceInfo { pub label: String, pub kind: SourceKind }
pub enum SourceKind { Apps, System, Device, File }
pub enum Mode { Open, Elected, RoundRobin { turn_ms: u64, next_at_ms: u64 }, Queue }
pub struct QueueEntry { pub id: u32, pub owner: MemberIdx, pub title: String, pub duration_ms: Option<u32> }

pub enum Intent {
    Publish(SourceId, SourceInfo), Unpublish(SourceId),
    SetMode(ModeKind), TakeStage(StreamKey), Vote(Option<StreamKey>),
    Enqueue { title: String, duration_ms: Option<u32> }, RemoveQueued(u32), Skip, TrackEnded(u32),
}

pub fn join(state: &mut RoomState, peer: PeerId, name: String) -> Result<MemberIdx, Reject>;
pub fn leave(state: &mut RoomState, who: MemberIdx);
pub fn apply(state: &mut RoomState, from: MemberIdx, intent: Intent, now_ms: u64) -> Result<(), Reject>;
pub fn tick(state: &mut RoomState, now_ms: u64) -> bool;   // advances round robin; true when state changed
```

Mode rules:

- **Open.** Any member may `TakeStage` any published stream. When the stage is empty or its stream is no longer published, it moves to the lowest published non-queue stream (the pick round robin uses), so a friend who starts sharing in an empty room is heard.
- **Elected.** Each member holds at most one vote. The stage is the plurality winner. A tie keeps the current stage if it is one of the tied leaders, else the lowest tied leader wins. With no votes, a still-published stage stays.
- **RoundRobin.** The stage rotates through publishing members in `MemberIdx` order every `turn_ms`.
- **Queue.** The stage follows the head of the queue. The entry's owner plays the file on its reserved queue source. The owner sends `TrackEnded` at the end. `Skip` pops the head. Entries of a member who leaves are dropped. Queue intents work in every mode. Only the stage following the queue needs `Queue` mode.

Every mutation goes through `join`, `leave`, `apply` or `tick`, and each one that changes state increments `epoch`. Removing a source or member clears any votes that point at it, and a stage that pointed at it is recomputed by the mode rules above: Open and RoundRobin move it to another published stream, Elected to the vote winner, Queue to the head's queue source. It clears when the mode finds no published stream.

Solo and mix are local. A listener's subscription set decides what the host forwards to it: by default `[stage]`, in solo one chosen stream, in mix several. Per-stream volume is local too.

## Wire protocol

ALPN is `audiomosh/0`. A version mismatch fails the handshake.

**Control** runs on one reliable bidirectional QUIC stream per guest. Frames are a `u32` little-endian length followed by a postcard body, capped at 256 KiB, which fits the largest valid `RoomState`.

```rust
pub enum GuestMsg { Hello { secret: RoomSecret, name: String }, Intent(Intent), Subscribe(Vec<StreamKey>), Bye }
pub enum HostMsg  { Welcome { you: MemberIdx, state: RoomState }, State(RoomState), Rejected(Reject), Kicked }
```

The host sends full `RoomState` snapshots. They are a few KB, idempotent, and need no ordering logic beyond `epoch`.

**Audio** runs on QUIC datagrams, one 20 ms Opus frame per datagram.

```
byte 0     kind/version (0x01)
byte 1     member  (MemberIdx; the host overwrites it with the sender's real index)
byte 2     source  (SourceId)
bytes 3-6  seq     (u32 little-endian, per stream, wraps)
bytes 7..  Opus payload (at most 1100 bytes)
```

## Audio pipeline

Fixed format on the wire: 48 kHz, stereo, 20 ms frames (960 samples per channel).

**Send:** capture callback, SPSC ring, encode thread (resample to 48 kHz stereo if needed, effects later, 960-sample frames, Opus encode), datagram to host. Live sources are paced by the capture device. File sources are paced by the sender's monotonic clock.

**Receive, per stream:** `JitterBuffer` (reorders by `seq`, reports `Packet`, `Lost` or `NotYet`), Opus decode (`Lost` uses FEC from the next packet when present, else PLC), PCM queue, drift-corrected resample to the device rate, mix of all subscribed streams, SPSC ring, `cpal` output callback.

**Stalls.** When more than the 200 ms target is pending in the jitter buffer after an outage or a stall, `pop` skips the older sequences and the gap before the next held packet. Playback resumes at the target delay instead of playing the backlog late, because drift correction recovers only 5 ms per second. A jump of more than 64 sequences resyncs only after the next sequence confirms it, so one stray packet cannot reset a stream.

**Drift.** Sender and receiver sound cards never run at exactly the same rate. Each stream's `DriftController` reads its smoothed PCM queue fill and returns a resample ratio within ±0.5% that steers the fill back to the target. This is a pure function in the core, tested with simulated clocks that disagree by up to 0.1%.

The output callback never locks, allocates or blocks.

**Session.** `mosh-engine::Session` joins a `Room` to this pipeline. A thread per published source (tone or capture) feeds a `Sender` into `Room::send_audio`. `Session::publish` waits up to 3 s for the host to list the source before that thread starts. If the host does not list it in time, `publish` fails and unpublishes the source again. `publish` refuses a label that fails `wire::valid_label` before it sends anything, because the host drops a guest whose label it cannot decode. A source whose capture stops for good unpublishes itself, so it cannot hold the stage in silence. One task hands received packets to the output (device, a clock-paced WAV writer, or nothing). Another task derives the subscription set from the listen mode (stage, solo, mix) and the room state, and calls `subscribe` when the set changes. If the command queue is full, `Room::subscribe` returns false, and the task tries the same set again every 100 ms. The output gets a set only after the room has queued it, and drops packets for streams outside it. `Room::recv_audio` and `next_event` take `&self`, so receiving and sending share one `Room`. `capture::discord_share_active()` reports a Discord screen share, which would also broadcast AudioMosh's playback.

## Capture

```rust
pub enum CaptureTarget { Apps(Vec<AppRef>), EverythingExcept(Vec<AppRef>), Device(DeviceRef) }
```

Apps are matched by `application.process.binary`, then `application.name`. On Linux no node carries a process id or binary on its registry global, so both come from the info of the stream's PipeWire client. A native client's pid is its socket pid, which the server reads from the socket. A pipewire-pulse client's socket pid is pipewire-pulse's own, so its pid is the one the pulse client reports. Everything else a client says about itself, `client.api` included, is a courtesy, not a security boundary: a native client can claim to be a pulse client and report any pid. A client is AudioMosh's own when its socket pid is AudioMosh's pid, or when it reports both AudioMosh's pid and AudioMosh's binary: inside a pid namespace (firejail, Flatpak, a container) the server reads AudioMosh's host pid from the socket, while AudioMosh knows only its namespace pid. The binary must match too, because a native app under Proton can report the same small namespace pid. A foreign client that spoofs both is hidden from capture. A pipewire-pulse app's pid is the one it reports, and `selected` also drops any app whose pid is AudioMosh's, so while AudioMosh itself runs in a pid namespace, a pulse app reporting the same namespace pid cannot be captured. A stream counts as an app only once its client's info has arrived, so AudioMosh's own playback never passes for a foreign app.

On Linux, a prototype on 2026-12-05 recorded a 440 Hz tone at full level from an app that played into a silent null sink, through a capture stream targeting the app's node serial.

Each OS module exposes the same functions (`list_apps`, `list_input_devices`, `open`) behind `cfg`. There is no trait object. On macOS and Windows the module captures apps only: `capture::list_input_devices` and `open(Device)` go to `device.rs`, which uses `cpal`, and the OS module's `list_input_devices` is never called.

Capturing "everything" would also capture AudioMosh's own playback, which loops the room back into itself, and Discord's voice output, which echoes friends' voices into the room. So AudioMosh never captures itself, and the default share is a picked list of apps. "Everything except" excludes AudioMosh and Discord where the OS allows it.

| OS | Apps | Everything except |
|---|---|---|
| Linux | PipeWire: one AudioMosh capture stream, not autoconnected, plus a link from each chosen app's output ports to its input ports (FL to FL, FR to FR, mono to both). PipeWire mixes the apps, and each app keeps playing to its own output | Same, linking every `Stream/Output/Audio` node except excluded ones and AudioMosh's own pid. A stream in a `node.link-group` is no app: it is the playback half of a loopback, filter-chain, echo-cancel or combine-stream sink, and carries apps that are captured already. Links follow the registry as apps start and stop |
| macOS 14.2+ | `CATapDescription` mixdown of chosen processes | Global tap with an exclude list |
| Windows 11 or Server 2022 (build 20348+) | One WASAPI process-loopback client per chosen app, include-tree mode. One thread drains them all into a mixer that sums what every live stream has queued | One loopback client in exclude-tree mode for AudioMosh's own process. Windows excludes one tree only, so Discord stays in and the CLI warns. The app's warning lands with the app UI |

**Windows.** `list_apps` reads the audio sessions of the default render device, with one app per process and no system sounds or AudioMosh. `binary` is the executable name without `.exe`, `name` is the session's display name (the binary when it has none or names a resource string), and `node` is the pid. An app that plays to another device is not listed, though loopback could capture it. Each client is activated with `ActivateAudioInterfaceAsync` on `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` and initialized shared, loopback and event-driven with an explicit 48 kHz stereo `f32` format, because a process-loopback client has no mix format. Before build 20348, `list_apps` and `open` of apps return `OsTooOld`, whose text names Windows 11 or Windows Server 2022 build 20348. No Windows 10 release reaches that build.

Departures from Linux. `open(Apps)` captures the apps that match at that moment and does not follow apps that start later, and it fails when none match. On a GitHub Windows runner (build 26100, no sound card) a loopback sent packets while nothing played, and the engine accepted the `f32` format with automatic conversion. No doc promises the packets, so the mixer waits only for streams that delivered in the last 50 ms, and a stream rejoins the wait when its data returns. Each client is initialized with a buffer length and period of 0, as event-driven shared mode requires. Its event-driven buffer is about 30 ms, so the capture thread asks MMCSS for the Pro Audio task. Unverified until a friend runs the ignored live tests: that a real tone comes through, per app and for everything except AudioMosh, because no runner has an output device. A loopback in include-tree mode also captures every descendant of its process. So `open(Apps)` reads the parent of each process from one ToolHelp snapshot and leaves out two kinds of chosen app. An ancestor of AudioMosh, such as the terminal that started `mosh`, is left out because its tree plays AudioMosh's own output. An app inside another chosen app's tree is left out because that tree carries it already, so no audio is heard twice. When only ancestors match, `open` fails and says why. A chosen app that quits before its capture starts is skipped, and any other start error fails `open`. A capture ends, and `is_running` turns false, when every captured root process has exited or its audio fails. A chosen app left out because it runs inside another chosen app's tree stops being heard when that app exits, as when a launcher quits while its game plays.

**Input devices on macOS and Windows.** `device.rs` opens the default input config of a device named by the same ID string as `playback::list_output_devices`, or of the default device. It refuses a device that cannot record with `DeviceNotFound`, because `cpal` turns an input stream on an output device into a loopback of everything that device plays, AudioMosh included. `convert.rs` turns what the device delivers into 48 kHz stereo: a mono device feeds both channels, a device with more than two channels contributes its first two, and a device not at 48 kHz goes through a `rubato` resampler whose buffers are sized once, so the `cpal` callback never locks, allocates or blocks. `Convert` also takes left and right frames from a planar block, at any rate from 8 to 384 kHz, so the macOS tap can share it. A full ring drops the newest samples, and a failed resample drops its chunk. Both count in `dropped`. A stream error other than a reroute, an xrun or a refused real-time priority ends the capture.

## Security

- **Transport.** iroh QUIC uses TLS 1.3 with Ed25519 endpoint keys. Traffic is end-to-end encrypted. Relays forward ciphertext only.
- **Identity.** Each install keeps one endpoint secret key in the app config directory, so a friend's `PeerId` stays stable across sessions. The `mosh` CLI keeps a second key, `join.key`, for `join`. iroh refuses to connect an endpoint to itself, so a host and a guest on one machine need distinct keys.
- **Joining.** A ticket is the host's endpoint address plus a random 128-bit room secret, encoded as text with a `mosh1` prefix. A guest sends the secret in `Hello`. The host compares it in constant time and closes the connection on mismatch. Anyone holding the ticket can join, so share it only with the group. A join the room refuses, for example `RoomFull` or `NameTaken`, gets `Rejected` with the reason before the host closes the connection.
- **Handshakes.** A new connection must send `Hello` within 4 s, which leaves room for two lost handshake flights. At most 64 connections can wait for their `Hello` at once. One more evicts the oldest instead of being refused, so idle connections cannot lock out a guest. Residual risk: a flood of more than 64 connections during one guest's handshake can still evict that guest. A slot is taken as soon as the host accepts a connection's first packet, so this costs an attacker one QUIC Initial with a valid TLS ClientHello per connection. One process on loopback made about 1,800 such connections per second, enough to evict every guest whose `Hello` took 100 ms. Anyone who has held a ticket knows the host's address, because it stays the same for each install.
- **Removal.** The host can kick. A kicked member, or one who leaves or breaks the protocol, is removed from the room at once, and the host closes its connection 1 s later whether or not `Kicked` arrived. A kick closes with its own close code, so the guest learns it was kicked even when the close arrives first or `Kicked` could not be queued. The close ends every host task that serves the connection.
- **Transport limits.** Every endpoint lets a peer open one bidirectional stream, the control stream, and no unidirectional streams. The stream and connection receive windows are 320 KiB, which fits one full control frame. The datagram receive buffer is 128 KiB. So one connection, with or without the secret, can make an endpoint hold about 450 KiB in QUIC receive buffers, plus the one control frame being decoded. On the send side an endpoint keeps at most two full control frames, 512 KiB, unacknowledged per connection, plus QUIC's default 1 MiB datagram send buffer, so a peer that withholds ACKs cannot make the host queue more than about 1.5 MiB for it. A guest refuses every incoming connection, and its control writes give way to `leave`, so a host that withholds stream credit cannot keep it running.
- **Untrusted input.** Everything a peer sends is parsed at the boundary with size limits: control frames 256 KiB, names 32 characters, labels 64 characters, titles 128 characters, queue 200 entries, members 16. Names, labels and titles must not contain control characters, line or paragraph separators, interlinear annotation characters, or bidi embeddings, overrides and isolates, because those can break or hide the text around them. Names also must not contain the direction marks LRM, RLM and ALM, which are invisible but reorder the emoji and punctuation around them; titles and labels keep them for Hebrew and Arabic text. Other invisible characters such as joiners stay allowed, because emoji and Persian text need them. Two names clash when they match case-insensitively after removing every default-ignorable character and collapsing whitespace; a clash is refused with `NameTaken`, and a name made only of invisible characters is `BadName`. Lookalikes that need no invisible character are not detected: letters from other scripts (Cyrillic а for Latin a), composed and decomposed accents, blank-looking symbols such as U+2800, and right-to-left letters that draw in another order. The `Hello` name is not checked when the message is decoded: `join` checks it, so a bad name gets a typed `BadName`. The host drops datagrams that are malformed, oversized, or for a source the sender has not published. The host caps forwarding per source at 100 packets per second, so one member cannot use fan-out to flood the room. A receiver plays only the streams it subscribed to, at most 128, and drops packets for any other stream, so a host cannot make it build a player per stream key. Guest commands wait in one bounded queue. The host's own commands use a separate queue, so a guest flood cannot crowd them out.
- **Files.** Peers never send file paths. A queue entry is a title and an owner. Only the owner's engine knows which local file it maps to.
- **App shell.** Strict CSP with no remote content, no shell or filesystem plugins, and only AudioMosh's own commands in the Tauri capability list. Commands validate their arguments. The UI draws every peer string isolated (`<bdi>`, or `unicode-bidi: isolate` with `dir="auto"`), so a name or title cannot reorder the text around it.

## Distribution

GitHub Actions builds an AppImage on Linux, a `.dmg` on macOS and an `.exe` on Windows for every release tag. The macOS build is unsigned, so the first launch needs right-click, Open. macOS also asks once for audio capture permission (`NSAudioCaptureUsageDescription`).

## Later

Effects on the send path (pitch, EQ, reverb, speed for file sources), URL sources, host handoff, mesh audio for large rooms.
