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
- **Queue.** The stage follows the head of the queue. The entry's owner plays the file on its reserved queue source. The owner sends `TrackEnded` at the end. Any member may `Skip` in `Queue` mode, which pops the head. Outside `Queue` mode nothing plays, so the head is only the next entry waiting, and `Skip` gets `WrongMode`. Only an entry's owner or the host may remove it with `RemoveQueued`. Anyone else gets `NotYours`. Entries of a member who leaves are dropped. `Enqueue` and `RemoveQueued` work in every mode, so a queue can fill before the room switches to `Queue` mode.

Every mutation goes through `join`, `leave`, `apply` or `tick`, and each one that changes state increments `epoch`. Removing a source or member clears any votes that point at it, and a stage that pointed at it is recomputed by the mode rules above: Open and RoundRobin move it to another published stream, Elected to the vote winner, Queue to the head's queue source. It clears when the mode finds no published stream.

Solo and mix are local. A listener's subscription set decides what the host forwards to it: by default `[stage]`, in solo one chosen stream, in mix several. A member never hears its own live sources, and the host never forwards them back even if asked. The queue source is the one exception: whoever queued a track subscribes to it, and the host forwards it back, so the owner hears the track with the same delay as the rest of the room (`StreamKey::audible_to`). Per-stream volume is local too.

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

**Start.** A stream stays silent until its PCM queue holds the 200 ms target, both at first and after an underrun. At that point it drops the oldest audio past the target, counting pending sequences, since no one has heard it yet. The excess comes from packets that arrive late and together. When the 10th packet waits behind a late sender, as on a loaded CI runner, the packets sent meanwhile arrive with it. Kept, they would hold the delay above the target until drift correction removed them at 5 ms per second. Packets of the same backlog that arrive after the start fall to the stall rules below.

**Stalls.** After a stall the receiver can hold more than its 200 ms target, part of it decoded in the PCM queue and part pending in the jitter buffer. Pending counts every sequence from the expected one to the newest, held or still awaited. `pop` caps the delay with two rules, and neither skips the newest sequence. When more than 200 ms is pending, as after an outage, it skips the older sequences and the gap before the next held packet at once. When the queue, counted in whole 20 ms frames, and the pending sequences add up to 260 ms or more on 50 calls in a row, about a second of playback, it skips the oldest pending sequences by the least that sum exceeded 200 ms during the run. The lowest point of the run then lands on the target, or 20 ms above it when only the newest sequence stays pending. Two cases persist that long: a stall backlog that arrives over several blocks after its first part has refilled the queue, and a network path that gets about 100 ms or more faster. Both heal in about a second instead of the 5 ms per second that drift correction recovers. Excess that clears within a second never trims: jitter, an early packet, or a mix thread that renders the blocks it missed back to back. The first rule trusts the newest sequence, so one stray packet 10 to 64 sequences ahead reads as an outage backlog. Only the stream's sender or the host can send one, because the host stamps the member. A packet more than 64 sequences away resyncs the stream only after the next sequence confirms the jump. Both rules assume the output renders in real time, which is why the WAV writer applies each packet at its arrival time.

**Drift.** Sender and receiver sound cards never run at exactly the same rate. Each stream's `DriftController` reads its smoothed PCM queue fill and returns a resample ratio within ±0.5% that steers the fill back to the target. It steers the fill, not the delay, so packets that arrive late on average, such as from a sender whose timer wakes late, play that much later than the target. This is a pure function in the core, tested with simulated clocks that disagree by up to 0.1%.

The output callback never locks, allocates or blocks.

**Session.** `mosh-engine::Session` joins a `Room` to this pipeline. A thread per published source (tone or capture) feeds a `Sender` into `Room::send_audio`. `Session::publish` waits up to 3 s for the host to list the source before that thread starts. If the host does not list it in time, `publish` fails and unpublishes the source again. `publish` refuses a label that fails `wire::valid_label` before it sends anything, because the host drops a guest whose label it cannot decode. `publish` and `unpublish` refuse the queue source, which belongs to the queue task. A source whose capture stops for good unpublishes itself, so it cannot hold the stage in silence. One task hands received packets to the output (device, a clock-paced WAV writer, or nothing). The WAV writer renders each 10 ms block from the packets that had arrived by that block's time, so a writer thread that falls behind and catches up writes what an on-time thread would have. It holds a packet back at most 5 s, so a writer slower than real time keeps a bounded queue. Another task derives the subscription set from the listen mode (stage, solo, mix) and the room state, and calls `subscribe` when the set changes. If the command queue is full, `Room::subscribe` returns false, and the task tries the same set again every 100 ms. The output gets a set only after the room has queued it, and drops packets for streams outside it. `Room::recv_audio` and `next_event` take `&self`, so receiving and sending share one `Room`. `capture::discord_share_active()` reports a Discord screen share, which would also broadcast AudioMosh's playback. macOS cannot tell, so there it always reports a share, and the app and the CLI warn.

`Session::start` is async. It and the other calls that block (`publish` opening a capture, `set_output`, `close`) run on `spawn_blocking`, so a slow device never holds a tokio worker. `Session::set_gain` keeps a local volume per stream. The mixer resets a stream to gain 1 when it subscribes, so the session sends the stored gains again after every subscription change and every output switch, and forgets the gains of streams that are no longer published. `Session::set_output` opens the new output first and swaps it in while the session runs, so a failure leaves the old output playing. The tasks read the current output through a watch channel. `Output::None` subscribes to nothing, so the host forwards that member no audio. `Session::next_stopped` resolves with the source id and a reason when a capture dies and its source unpublishes itself. `set_gain` and the `follow` task take the sink guard before the `gains` lock, never the other way, so a pending `set_output` cannot deadlock them. `Session::close_shared` closes a session that calls still hold, such as a `publish` waiting for the host: it waits up to 5 s for them to let go, so the goodbye still goes out.

**File sources and queue playback.** `mosh_audio::file::FileSource` decodes a local file with `symphonia` (WAV, FLAC, MP3, Ogg Vorbis, AAC in MP4) to 48 kHz interleaved stereo `f32`. Mono is doubled, channels past the second are dropped, and any other rate from 8 to 384 kHz goes through a `rubato` FFT resampler that drops its own delay, so the output length is exact. `open` refuses a rate outside that range, because the resampler sizes its FFT from the rate and a crafted rate could ask for gigabytes. `open` decodes up to the first audio, so a file that cannot play fails when it is queued, not when its turn comes. A bad packet is skipped. A read error, or any other decoder error, ends the track. The title is the `TrackTitle` tag, else the file stem, cleaned with `wire::clean_text` to a valid title of at most 128 characters. `symphonia` 0.6 drops RIFF INFO tags, so a WAV is titled by its name unless an ID3v2 tag precedes it.

`Session::enqueue(path)` opens the file off the async threads, sends `Intent::Enqueue { title, duration_ms }`, and returns once the host lists the entry. The path stays in the session's `Files` table. The host applies one member's intents in order, so a queue task gives each new entry of mine, in queue order, the oldest pending path. Enqueues run one at a time, and the path is pending before the intent leaves, so an entry never shows up without a path waiting. The room's rejections go to whoever reads `Room::next_event`, and a full event queue drops them, so the session does not rely on them: an entry that is not listed within 5 s fails `enqueue` with `NotListed` and gives its path back. An entry of mine that finds no pending path (the host listed it after that timeout) is removed. Entries that leave the queue forget their path.

While the room is in Queue mode and the head of the queue is mine, the queue task publishes the queue source (`SourceId::QUEUE`, `SourceKind::File`, label = the title cut to 64 characters) and a thread plays the file on it in 20 ms frames on the monotonic clock, through one `Sender` that lives as long as the task, so the sequence numbers run on from track to track. Playback that falls more than 100 ms behind its clock, after a stall, plays on from now: a burst of the missed frames would overrun the host's per-source rate limit. At the end the thread sends `TrackEnded(id)`. Unless the next entry is mine, it first waits 250 ms (the listeners' 200 ms jitter target plus 50 ms), so their buffers play the tail out before the stage moves. A skip, a removal, or a mode change makes the head something else, and the task stops the thread at once without `TrackEnded`. It joins the thread on the blocking pool, so a slow read never blocks an async thread. `close` signals the task instead of aborting it, so the task stops and joins the thread the same way, and the session leaves the room only after the thread lets go of it. A read that never returns, from a FIFO or a dead network share, holds a skip or `close` until it returns. When my next entry becomes the head, the task keeps the source published and only republishes its label, because the reducer follows the head's owner to the queue source and an `Unpublish` between my tracks would drop the stage. The task unpublishes the source when the head is no longer mine. If the host does not list a new label within 3 s, the task unpublishes the source and skips the track, so a late listing cannot leave a silent source on the stage. A member who already publishes 8 sources has no room for the queue source, so its track is skipped at once with a message. A file that cannot be opened at its turn is skipped with `TrackEnded`.

## Capture

```rust
pub enum CaptureTarget { Apps(Vec<AppRef>), EverythingExcept(Vec<AppRef>), Device(DeviceRef) }
```

Apps are matched by `application.process.binary`, then `application.name`. On Linux no node carries a process id or binary on its registry global, so both come from the info of the stream's PipeWire client. A native client's pid is its socket pid, which the server reads from the socket. A pipewire-pulse client's socket pid is pipewire-pulse's own, so its pid is the one the pulse client reports. Everything else a client says about itself, `client.api` included, is a courtesy, not a security boundary: a native client can claim to be a pulse client and report any pid. A client is AudioMosh's own when its socket pid is AudioMosh's pid, or when it reports both AudioMosh's pid and AudioMosh's binary: inside a pid namespace (firejail, Flatpak, a container) the server reads AudioMosh's host pid from the socket, while AudioMosh knows only its namespace pid. The binary must match too, because a native app under Proton can report the same small namespace pid. A foreign client that spoofs both is hidden from capture. A pipewire-pulse app's pid is the one it reports, and `selected` also drops any app whose pid is AudioMosh's, so while AudioMosh itself runs in a pid namespace, a pulse app reporting the same namespace pid cannot be captured. A stream counts as an app only once its client's info has arrived, so AudioMosh's own playback never passes for a foreign app.

On Linux, a prototype on 2026-12-05 recorded a 440 Hz tone at full level from an app that played into a silent null sink, through a capture stream targeting the app's node serial.

On macOS, `list_apps` reads the Core Audio process objects (`kAudioHardwarePropertyProcessObjectList`) and lists those that play output. `node` is the process object id, `node_name` the bundle id, and `name` the app's localized name from `NSRunningApplication`, else its `binary`. `binary` is the name of the outermost `.app` that holds the process's executable, or the executable's own name outside an app. Chromium and Electron apps play from helper executables deep inside their bundle, so a helper takes its app's `binary`, and the default exclusion of "Discord" reaches the process that carries its voices. `open` matches against every process object, playing or not, because a tap built from a paused player picks it up when it starts. A tap holds the process objects that exist when `open` runs. With apps, an app that starts or restarts later is not heard, and `open` fails when no chosen app has a process object. With everything except, an excluded app that starts or restarts later is captured. If that app is Discord, friends hear their own voices. Discord, an Electron app, may start the helper that plays voices only when it joins a call, so on macOS the UI tells the user to open Discord and join the call before sharing everything, and to share again if Discord restarts, as it warns on Windows. Rebuilding the tap when a matching process appears would close the gap, but it needs a process-list listener and a tap swap during capture, and no CI runner can run IO to test either. Apps use a stereo mixdown (`initStereoMixdownOfProcesses`). Everything-except uses a global stereo tap that excludes the matching apps' process objects and AudioMosh's own. A process has no object until it first talks to Core Audio, so after the tap runs `open` looks up AudioMosh's own object again and, if the tap lacked it, rebuilds the tap with it excluded. The tap is private and unmuted, so the apps keep playing. A private aggregate device lists the tap, with tap auto start. It has no sub-device: a real device there adds its own input streams to what the IO proc reads, so a headset's microphone or BlackHole's loopback would land in the capture. The test `tap_device_builds_and_reads_only_the_tap` checks that the aggregate's input is the tap's two channels. An IO proc on the aggregate hands each cycle's buffers, planar or interleaved, to the shared `Convert` (below). `open` builds it before IO starts, for the aggregate's nominal rate rounded to whole hertz. The tap must deliver 32-bit float samples, or `open` fails. Dropping the capture stops the proc, then destroys the aggregate device and the tap. `is_running` is false once the aggregate device is gone, its nominal rate differs from the rate `Convert` was built for, or the proc has panicked. The rate check makes the session unpublish instead of sending audio at the wrong pitch. `is_running` does not notice a device that stays alive but stops delivering. If stopping or removing the IO proc fails, the proc's state is leaked instead of freed, because Core Audio may still call the proc. Before macOS 14.2, `list_apps` and `open` return `Unsupported`. The capture module does not link `AudioHardwareCreateProcessTap` or `AudioHardwareDestroyProcessTap`. It looks them up with `dlsym` the first time it needs them, caches the pointers, and finds `CATapDescription` by class name at run time. A missing symbol or class also gives `Unsupported`. cpal, which plays the room, still calls `AudioHardwareDestroyProcessTap` in a destructor, so the binary imports that symbol: `nm -um` on the `mosh-audio` test binary on the CI runner lists it as a plain (not weak) external from CoreAudio. That binary uses `LC_DYLD_INFO_ONLY` with a minimum of macOS 11.0, so a direct call like cpal's is bound lazily, and cpal makes it only for loopback input, which AudioMosh never opens. So the binary should launch on macOS 11 to 14.1. Only a launch on an older macOS proves it.

The first capture makes macOS ask for audio capture permission (`NSAudioCaptureUsageDescription`, listed under Screen & System Audio Recording), and the app bundle's `Info.plist` carries that key. The `mosh` CLI is no app bundle, so the prompt names the terminal that started it. `open` blocks while the prompt is up, so a caller on an async runtime should run it on a blocking thread and show the user that it waits. Building a tap needs no permission: the CI runner builds one without it. When creating or starting the IO proc fails, the error tells the user to turn on recording in System Settings > Privacy & Security > Screen & System Audio Recording. A refused permission may instead give a running capture that delivers silence, which nothing detects (unverified).

CI proves less than a Mac does. On the GitHub macOS runner (macOS 26, virtual audio devices), a global tap and its aggregate device build at 48 kHz, and `list_apps` works. The aggregate's input, read without starting IO, is one buffer of two channels. The runner's default output device has no inputs, so CI cannot show what a device with inputs would add. `AudioDeviceCreateIOProcID` then never returns: a sample of the stuck process showed it waiting on a Mach message to coreaudiod, most likely for permission that no one can give on a runner. So CI has not run the IO callback, the resampler on real data, or `is_running` against a live device. The ignored test `capture::macos::live` does that, and the owner runs it on a Mac with `MOSH_TEST_TONE=1`. macOS has no null sink, so that test plays its tone out loud, and without the variable it skips.

Each OS module exposes the same items (`list_apps`, `discord_share_active`, `open` and a `Handle` type) behind `cfg`. There is no trait object. Only the Linux module also has `list_input_devices` and opens input devices. On macOS and Windows the module captures apps only: `capture::list_input_devices` and `open(Device)` go to `device.rs`, which uses `cpal`.

Capturing "everything" would also capture AudioMosh's own playback, which loops the room back into itself, and Discord's voice output, which echoes friends' voices into the room. So AudioMosh never captures itself, and the default share is a picked list of apps. "Everything except" excludes AudioMosh and Discord where the OS allows it.

| OS | Apps | Everything except |
|---|---|---|
| Linux | PipeWire: one AudioMosh capture stream, not autoconnected, plus a link from each chosen app's output ports to its input ports (FL to FL, FR to FR, mono to both). PipeWire mixes the apps, and each app keeps playing to its own output | Same, linking every `Stream/Output/Audio` node except excluded ones and AudioMosh's own pid. A stream in a `node.link-group` is no app: it is the playback half of a loopback, filter-chain, echo-cancel or combine-stream sink, and carries apps that are captured already. Links follow the registry as apps start and stop |
| macOS 14.2+ | `CATapDescription` stereo mixdown of the chosen process objects, read through a private aggregate device | Global stereo tap that excludes the excluded apps' process objects and AudioMosh's own |
| Windows 11 or Server 2022 (build 20348+) | One WASAPI process-loopback client per chosen app, include-tree mode. One thread drains them all into a mixer that sums what every live stream has queued | One loopback client in exclude-tree mode for AudioMosh's own process. Windows excludes one tree only, so Discord stays in and the CLI warns. The app's warning lands with the app UI |

**Windows.** `list_apps` reads the audio sessions of the default render device, with one app per process and no system sounds or AudioMosh. `binary` is the executable name without `.exe`, `name` is the session's display name (the binary when it has none or names a resource string), and `node` is the pid. An app that plays to another device is not listed, though loopback could capture it. Each client is activated with `ActivateAudioInterfaceAsync` on `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK` and initialized shared, loopback and event-driven with an explicit 48 kHz stereo `f32` format, because a process-loopback client has no mix format. Before build 20348, `list_apps` and `open` of apps return `OsTooOld`, whose text names Windows 11 or Windows Server 2022 build 20348. No Windows 10 release reaches that build.

Departures from Linux. `open(Apps)` captures the apps that match at that moment and does not follow apps that start later, and it fails when none match. On a GitHub Windows runner (build 26100, no sound card) a loopback sent packets while nothing played, and the engine accepted the `f32` format with automatic conversion. No doc promises the packets, so the mixer waits only for streams that delivered in the last 50 ms, and a stream rejoins the wait when its data returns. Each client is initialized with a buffer length and period of 0, as event-driven shared mode requires. Its event-driven buffer is about 30 ms, so the capture thread asks MMCSS for the Pro Audio task. Unverified until a friend runs the ignored live tests: that a real tone comes through, per app and for everything except AudioMosh, because no runner has an output device. A loopback in include-tree mode also captures every descendant of its process. So `open(Apps)` reads the parent of each process from one ToolHelp snapshot and leaves out two kinds of chosen app. An ancestor of AudioMosh, such as the terminal that started `mosh`, is left out because its tree plays AudioMosh's own output. An app inside another chosen app's tree is left out because that tree carries it already, so no audio is heard twice. When only ancestors match, `open` fails and says why. A chosen app that quits before its capture starts is skipped, and any other start error fails `open`. A capture ends, and `is_running` turns false, when every captured root process has exited or its audio fails. A chosen app left out because it runs inside another chosen app's tree stops being heard when that app exits, as when a launcher quits while its game plays.

**Input devices on macOS and Windows.** `device.rs` opens the default input config of a device named by the same ID string as `playback::list_output_devices`, or of the default device. It refuses a device that cannot record with `DeviceNotFound`, because `cpal` turns an input stream on an output device into a loopback of everything that device plays, AudioMosh included. A stream error other than a reroute, an xrun or a refused real-time priority ends the capture.

**One converter.** `convert.rs` turns what a capture delivers into 48 kHz stereo, for the `cpal` input devices on macOS and Windows and for the macOS tap. `Convert::push` takes interleaved frames: mono feeds both channels, and past two channels only the first two count. `Convert::push_frames` takes left and right pairs, which the macOS IO proc makes from a planar block, repeating the left channel when the right is missing. A rate other than 48 kHz goes through a `rubato` resampler with the settings in `resample.rs`, for any rate from 8 to 384 kHz. Its buffers are sized once, so neither the `cpal` callback nor the IO proc locks, allocates or blocks. A full ring drops the newest samples, and a failed resample drops its chunk. Both count in `dropped`. Windows process loopback asks for 48 kHz stereo `f32`, so it skips `Convert` and writes its mix through the same `write_ring`.

## Security

- **Transport.** iroh QUIC uses TLS 1.3 with Ed25519 endpoint keys. Traffic is end-to-end encrypted. Relays forward ciphertext only.
- **Identity.** Each install keeps one endpoint secret key in the app config directory, so a friend's `PeerId` stays stable across sessions. The `mosh` CLI keeps a second key, `join.key`, for `join`. iroh refuses to connect an endpoint to itself, so a host and a guest on one machine need distinct keys.
- **Joining.** A ticket is the host's endpoint address plus a random 128-bit room secret, encoded as text with a `mosh1` prefix. A guest sends the secret in `Hello`. The host compares it in constant time and closes the connection on mismatch. Anyone holding the ticket can join, so share it only with the group. A join the room refuses, for example `RoomFull` or `NameTaken`, gets `Rejected` with the reason before the host closes the connection.
- **Handshakes.** A new connection must send `Hello` within 4 s, which leaves room for two lost handshake flights. At most 64 connections can wait for their `Hello` at once. One more evicts the oldest instead of being refused, so idle connections cannot lock out a guest. Residual risk: a flood of more than 64 connections during one guest's handshake can still evict that guest. A slot is taken as soon as the host accepts a connection's first packet, so this costs an attacker one QUIC Initial with a valid TLS ClientHello per connection. One process on loopback made about 1,800 such connections per second, enough to evict every guest whose `Hello` took 100 ms. Anyone who has held a ticket knows the host's address, because it stays the same for each install.
- **Removal.** The host can kick. A kicked member, or one who leaves or breaks the protocol, is removed from the room at once, and the host closes its connection 1 s later whether or not `Kicked` arrived. A kick closes with its own close code, so the guest learns it was kicked even when the close arrives first or `Kicked` could not be queued. The close ends every host task that serves the connection.
- **Transport limits.** Every endpoint lets a peer open one bidirectional stream, the control stream, and no unidirectional streams. The stream and connection receive windows are 320 KiB, which fits one full control frame. The datagram receive buffer is 128 KiB. So one connection, with or without the secret, can make an endpoint hold about 450 KiB in QUIC receive buffers, plus the one control frame being decoded. On the send side an endpoint keeps at most two full control frames, 512 KiB, unacknowledged per connection, plus QUIC's default 1 MiB datagram send buffer, so a peer that withholds ACKs cannot make the host queue more than about 1.5 MiB for it. A guest refuses every incoming connection, and its control writes give way to `leave`, so a host that withholds stream credit cannot keep it running.
- **Untrusted input.** Everything a peer sends is parsed at the boundary with size limits: control frames 256 KiB, names 32 characters, labels 64 characters, titles 128 characters, queue 200 entries, members 16. Names, labels and titles must not contain control characters, line or paragraph separators, interlinear annotation characters, or bidi embeddings, overrides and isolates, because those can break or hide the text around them. Names also must not contain the direction marks LRM, RLM and ALM, which are invisible but reorder the emoji and punctuation around them; titles and labels keep them for Hebrew and Arabic text. Other invisible characters such as joiners stay allowed, because emoji and Persian text need them. Two names clash when they match case-insensitively after removing every default-ignorable character and collapsing whitespace; a clash is refused with `NameTaken`, and a name made only of invisible characters is `BadName`. Lookalikes that need no invisible character are not detected: letters from other scripts (Cyrillic а for Latin a), composed and decomposed accents, blank-looking symbols such as U+2800, and right-to-left letters that draw in another order. The `Hello` name is not checked when the message is decoded: `join` checks it, so a bad name gets a typed `BadName`. The host drops datagrams that are malformed, oversized, or for a source the sender has not published. The host caps forwarding per source at 100 packets per second, so one member cannot use fan-out to flood the room. A receiver plays only the streams it subscribed to, at most 128, and drops packets for any other stream, so a host cannot make it build a player per stream key. Guest commands wait in one bounded queue. The host's own commands use a separate queue, so a guest flood cannot crowd them out.
- **Files.** Peers never send file paths. A queue entry is a title and an owner. Only the owner's engine knows which local file it maps to.
- **App shell.** The UI lives in `app/src` and talks to `app/src-tauri` through commands (`commands.rs`) and events. The backend keeps one room in a `Mutex<Option<Active>>` and builds the UI's `RoomView` from `RoomState` in `view.rs`. The host's member index is always 0, because the host joins an empty room first and the room ends when it leaves, so a guest derives `host` without any wire field. Room state goes out as `room://state`, host refusals as `room://rejected` (in plain words, from `view::reject_text`), a kick or lost connection as `room://ended`, and a source that died as `share://stopped`. The identity key is `identity.key` in the app config directory, and `MOSH_IDENTITY=<path>` replaces it in every build, so two instances run on one machine. Debug builds only add three test hooks: `MOSH_E2E_SCRIPT=<file>` runs a JavaScript file in the webview after the page loads, the `e2e_report` command prints `E2E <line>` (and `EXIT <code>` exits the app), and `MOSH_E2E_OUTPUT=wav:<path>|none` replaces the output the UI picks. `current_room` returns the active room (ticket, view, listen mode and volumes), so a reloaded webview resumes it instead of showing the lobby. Leaving always closes the session through `Session::close_shared`, and the app's exit handler waits at most 3 s for it. The command list sits in `build.rs` as an app manifest, so every command needs a permission, and `capabilities/default.json` lists only the commands the UI calls plus event listening. `e2e_report` has a permission in release builds too, but only debug builds register the command. Strict CSP with no remote content. Commands validate their arguments. The UI draws every peer string isolated (`<bdi>`, or `unicode-bidi: isolate` with `dir="auto"`), so a name, a title or a host's close reason cannot reorder the text around it. A shared app is matched by its name, and by its binary only when the system names one. The `enqueue_files` command takes absolute paths from the local user, from the file dialog or a drop, and calls `Session::enqueue` on each one at a time. It stops when the app's room is no longer the session it started with (after Leave or a lost connection) or at the first `NotListed`, and reports each file left as not added, so a dead room never holds the batch for 5 s per file. It refuses a relative path, a folder and anything but a regular file (a FIFO would hang its reader), and returns one readable line per file that did not queue. The file dialog is `tauri-plugin-dialog`, and the capability grants only `dialog:allow-open`. Dropped files arrive as the webview's drag-drop event (`tauri://drag-drop`), which carries paths. The UI shows a drop target while files are dragged over a room and queues them on drop. The queue panel lists every entry and lets its owner remove it. Its Skip button is enabled only in Queue mode, the only mode where the host accepts `Skip`. The queue source (`SourceId::QUEUE`) is not a share, so "Your audio" hides it and the queue panel shows that playback. The UI masks a ticket to its `mosh1` prefix, because even its last characters carry bits of the room secret.

## Distribution

`.github/workflows/release.yml` builds three files and a `v*` tag attaches them to a draft release. A manual run uploads them as workflow artifacts and makes no release.

| OS | File | Runner |
|---|---|---|
| Linux | AppImage | `ubuntu-24.04`. `ubuntu-22.04` would give an older glibc, but its PipeWire 0.3.48 headers fail to build `libspa` 0.10 (missing `spa_video_info_raw` fields, `modifier` is `i64`). 24.04 ships PipeWire 1.0.5. The binary needs glibc 2.39 or newer. |
| macOS | `.dmg`, Apple Silicon | `macos-latest`. `Info.plist` carries `NSAudioCaptureUsageDescription` and `NSMicrophoneUsageDescription`. The minimum system version is 11.0, so input-device capture runs on any Apple Silicon Mac. Process taps need 14.2 and report `Unsupported` before it. |
| Windows | NSIS `.exe` | `windows-latest` |

The macOS bundle is signed ad hoc (`signingIdentity: "-"`, hardened runtime off, since nothing is notarized), so it carries a `_CodeSignature` and Apple Silicon does not call a downloaded copy damaged. Gatekeeper still blocks the first launch: open the app once, then System Settings, Privacy & Security, Open Anyway. Fallback: `xattr -dr com.apple.quarantine /Applications/AudioMosh.app`. Since macOS 15, right-click Open no longer bypasses Gatekeeper. macOS also asks once for audio capture permission (`NSAudioCaptureUsageDescription`). Windows SmartScreen may warn about the unsigned installer.

The AppImage takes PipeWire from the host, where the daemon of the same version lives. Tauri's bundler runs linuxdeploy, which bundles every library `ldd` reports for the binary except those on its built-in excludelist, and `libpipewire-0.3.so.0` and `libasound.so.2` are on it. SPA plugins are loaded with `dlopen` from the host, so linuxdeploy never sees them. The release workflow lists the extracted AppImage and fails if it holds `libpipewire`, `libspa-` or an `spa-0.2` directory.

## Later

Effects on the send path (pitch, EQ, reverb, speed for file sources), URL sources, host handoff, mesh audio for large rooms.
