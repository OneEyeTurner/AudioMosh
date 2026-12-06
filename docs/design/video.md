# Video: watch together, screen share and video files

Status: spike. This is research plus small measurements from 2026-12-06. No code ships with it. The benches are on the throwaway branch `claude/video-spike-bench` ([`spike/video`][bench]).

## The question

The owner asked three things. Could everyone in a room see a YouTube video play at the same time? What would the rest of video look like: a desktop or one app streamed to the room, and a video file? Would "ND5" work?

We read "ND5" as NDI 5. NDI is the Network Device Interface, the LAN video protocol of NewTek, now Vizrt, that OBS and broadcast tools speak. No other video technology goes by that name. Version 5 came out in 2021 and is the one that added links over the internet ([NDI 5][ndi5]). If the owner meant something else, section 5 does not apply.

Today only audio moves. A room is a host star. A member's source becomes 20 ms Opus frames at 128 kbps, sent as QUIC datagrams to the host. The host forwards each one to the members who subscribe, without decoding it. Listeners play 200 ms behind. Nothing in the room carries a clock.

## Short answers

| Want | Best path | What the room carries | Fits the room | Effort (estimated) |
|---|---|---|---|---|
| A YouTube video together | Each member runs YouTube's official player. The host's clock keeps play, pause and position in step | A few control messages | Yes: a clock, playback state and a queue entry kind. One ALPN bump | 2 to 3 weeks |
| A video file, or a direct video link | The owner sends the file once. Everyone plays it locally, in step | The file, once per member, through the host | Yes, as a queue entry kind | 2 to 3 weeks after the first |
| A desktop or one app | Capture, encode once, send to the host, which forwards to each viewer | 1 to 2.5 Mbps from the sharer at 720p30, and one copy per viewer from the host | Needs new transport rules and three capture modules | 5 to 8 weeks for 720p30 |
| NDI 5 | Not for rooms. Maybe later as a local bridge to OBS | 16 to 132 Mbps per 1080p60 stream | No | 1 to 2 weeks, plus a license decision |

## How to read the numbers

- **Measured** means this spike measured it. The machine was a cloud VM with 4 vCPUs (Intel Xeon at 2.1 GHz), Ubuntu 24.04, no GPU and no sound device. The method and raw results are under Measurements.
- **Cited** means the linked source says it.
- **Estimated** means the reasoning sits next to the number.

## 1. Watch together for YouTube and links

### Two ways

- **(a) Synchronized local playback.** Every member's app loads the same video in its own player. The room carries what plays, whether it is paused, and the position at a given moment on the host's clock. Each player seeks or nudges its rate to match.
- **(b) Streaming from one member.** One member plays the video, captures it and encodes it. The room receives it the way it would receive a screen share (section 2).

| | (a) Local playback | (b) Streamed from one member |
|---|---|---|
| Room bandwidth | A state snapshot per play, pause or seek: a few KB per member each time (estimated from today's snapshot size) | 2.5 Mbps per viewer at 720p30, 4.3 Mbps at 1080p30, all through the host's upload (measured encodes) |
| Each member downloads | The video from YouTube, at the quality its own link allows | The room's stream |
| Quality | Full, for each member | Encoded a second time, and capped by the host's upload |
| Sync | See below | Everyone is about 200 ms behind the sharer, like audio |
| Ads | Each member sees their own | The sharer's ads, rebroadcast |
| YouTube's terms | The official player is how YouTube lets apps show videos | A rebroadcast, which the terms forbid (below) |

### How tight the sync can be

**Today's audio.** The host forwards each Opus packet the moment it arrives. Each listener starts 200 ms after its queue fills. So members hear the stage at different times, apart by the difference in their path delays from the sender through the host. That is a few ms on a LAN, tens of ms between cities, and more through a relay (estimated). Nothing aligns them today.

**Local playback with a room clock.** Each member estimates its offset from the host's clock with a ping on the control stream. The offset is the host's time minus the midpoint of the round trip, and the member keeps the sample with the shortest round trip, as NTP does. The error is at most half the round trip, and in practice it is the path's asymmetry: a few ms on a direct path (estimated). On top of that:

- **`<video>`, for direct links and files.** Research on web media sync reports errors of about 7 ms across desktops. Small errors are corrected by nudging `playbackRate`, large ones by a seek ([Arntzen et al.][arntzen], cited). The HTML spec keeps the pitch during a nudge ([HTML][html-pitch], cited).
- **YouTube's player.**
  - `setPlaybackRate` rounds an unsupported rate "down to the nearest supported value in the direction of 1" ([IFrame API][yt-api], cited). The player listed 0.25 to 2 in steps of 0.25 (measured, WebKitGTK 2.52.6). A secondhand source says YouTube accepts steps of 0.05 ([Video.js][videojs], cited, unverified).
  - `seekTo` lands on the keyframe before the target unless that part is already downloaded (cited).
  - So corrections are mostly seeks, with a threshold. Jellyfin SyncPlay seeks at 400 ms of drift. Syncplay slows down at 1.5 s and rewinds at 4 s ([Jellyfin][jellyfin], [Syncplay][syncplay], cited).
  - Expect members within a few hundred ms of each other (estimated). That is looser than `<video>`, and about as loose as today's audio through a relay.

So local playback can be tighter than today's audio with `<video>`, and is in the same range with YouTube. The sound comes from each member's own player, so each member's lip sync is the player's own. Friends also hear each other through Discord with its own delay.

### Ads, regions and age limits

- **Ads** play for each viewer separately, at different times and lengths. The API reports no ad events ([Discord's FAQ][discord-wt], cited). Apple's SharePlay does not make the group wait by default ([SharePlay][shareplay], cited). We would not wait either: a member stuck in an ad seeks to the room's position when the ad ends.
- **Embedding** can be turned off by a video's owner, which gives error 101 or 150 (cited).
- **Age-restricted videos** "can't be watched on most 3rd party websites" ([YouTube help][yt-help], cited).
- **Region blocks** are per member. One friend may see "unavailable" while the others play, and the policies forbid working around region blocks (III.I.13, cited). The room shows who cannot play.
- **Sign-in.** Discord's embed does not sign in to YouTube, and ours would not either ([Discord's FAQ][discord-wt], cited). So Premium members see ads too (estimated).
- **Live streams** have no stable position. Phase 1 refuses them, as the queue already refuses live links.

### YouTube's terms

**Allowed.**
- The YouTube ToS: "You may also show YouTube videos through the embeddable YouTube player" ([ToS][yt-tos], cited).
- The help page: "For use in applications, use a WebView instance of the embedded player" ([YouTube help][yt-help], cited).
- The IFrame Player API needs no API key.

**Required** ([Developer Policies][yt-policies], [Required Minimum Functionality][yt-rmf], cited):
- A viewport of at least 200 by 200 px, with no overlays in front of the player.
- No changes beyond what the API documents (III.I.6).
- No blocking or modifying ads (III.I.5).
- No background player that is not displayed (III.I.9). So each member's player stays visible, and does not play while the window is minimized.
- Audio and video stay together (III.I.7). So AudioMosh never captures the player's sound into the room.
- No autoplay until more than half of the player is visible, and only one autoplaying player at a time.
- Since July 2025, the app identifies itself with an `https` Referer that names it.
- The player must not sit in a nested iframe lineage that hides where it is used (III.I.21).

**Silent on sync.** The ToS, the Policies, the minimum-functionality rules and the compliance guide say nothing about syncing or watch parties (cited: searched). Discord's Watch Together syncs the same embedded player ([Discord's FAQ][discord-wt], cited).

**Forbidden.** Way (b) is out for YouTube:
- The ToS bars users from "access, reproduce, download, distribute, transmit, broadcast" content except as the service authorizes.
- The Policies bar API clients from enabling others to "download, import, backup, cache, or store copies" (III.E.1).

**The paste box today.** The queue hands a YouTube page to the user's own yt-dlp, which downloads the audio. Once AudioMosh embeds the player it is an API client, and III.E.1 forbids enabling downloads. So shipping the player while yt-dlp still handles YouTube links would conflict (our reading, not legal advice). The recommendation below sends YouTube links to watch together and keeps yt-dlp for other sites.

### Does the official player run in each webview?

**Not as Tauri loads pages today, on two of the three OSes.**
- Tauri serves the UI from `tauri://localhost` on macOS and Linux, and from `http://tauri.localhost` on Windows.
- YouTube refuses an embed request that carries no Referer, with error 153 ([IFrame API revision history][yt-revisions], cited).
- Tauri issues [#14422][tauri-14422] (macOS) and [#15283][tauri-15283] (Linux) report error 153. Tauri closed the Linux issue as not planned (cited).

**Measured in WebKitGTK 2.52.6**, the version the AudioMosh Dev AppImage bundles:
- At `tauri://localhost` the player loads, then fails with error 153, "Video player configuration error", before it fetches any video.
- Three other bases pass that check and start buffering: `https://dev.audiomosh.desktop` (the app's identifier as an https base), an `https://oneeyeturner.github.io/...` base, and `http://tauri.localhost`.
- After that, YouTube refused this cloud machine's address (curl got Google's "unusual traffic" page). So playback itself still needs a run on a home connection.

**The fix.** A second webview holds the player. It has no Tauri capability, and it is loaded from HTML with an `https://<identifier>` base, which is YouTube's documented fix for desktop webviews ([RMF][yt-rmf], cited):
- Linux: `webkit_web_view_load_html`.
- macOS: `loadHTMLString:baseURL:`.
- Windows: a Referer header or a virtual host mapping in WebView2.

Tauri exposes none of these, so the app reaches the native webview through `with_webview`: a few hundred lines per OS (estimated).

**Alternatives.**
- A page on our own https site, in its own window, works per the Tauri issues. Framing it inside the app risks the nesting rule.
- The Pages site already serves the invite page, and a YouTube script on that origin would share it.
- The localhost plugin works, but Tauri warns that it "brings considerable security risks" ([Tauri][tauri-localhost], cited).

**Autoplay.** wry turns on playback without a user gesture on all three OSes, and Tauri keeps that default (cited from wry's source). The player iframe needs `allow="autoplay"`. `onAutoplayBlocked` falls back to a click-to-sync button.

**Security.**
- The IFrame API script runs in the page that hosts the player, so that page must not be the app's page, which can call every command.
- Tauri's advisory recommends "a dedicated window for untrusted origins instead of iFrames" ([GHSA-57fm-592m-34r7][tauri-ghsa], cited). On Linux, Tauri cannot tell an iframe's requests from its window's ([Tauri capabilities][tauri-caps], cited).
- So the player webview gets no capability. It talks to the app only through a narrow channel: play, pause, seek, time and state. The app's CSP stays as it is.

### Fitting the room

This is a sketch, not the final design.

- **Clock.** `GuestMsg::Ping(t0)` and `HostMsg::Pong(t0, host_ms)` run on the control stream every few seconds. `mosh_core::clock` keeps the best of the last 8 samples and maps host milliseconds to local ones. It is pure and takes every timestamp as an argument. The stage bar's elapsed time could use it too.
- **Queue entry kind.** `QueueEntry` gains `media`: `Audio` (today) or `YouTube(VideoId)`. A `VideoId` is 11 characters of `[A-Za-z0-9_-]`, checked at decode. A video at the head plays in Queue mode like a track. Every member's player plays it, the owner's app sends `TrackEnded` at the end, and Skip and the turn rules stay as they are.
- **Playback state.** `RoomState` gains `playback: Option<Playback { entry, paused, position_ms, at_ms }>`, set by the host. New intents `Play`, `Pause` and `Seek` carry a position and name the entry they were meant for, as Skip does. Anyone in the room may use them, like a shared remote. The host can kick a nuisance.
- **Host migration.** `at_ms` is on the host's clock, so `promote` re-anchors it, as it restarts a round-robin turn. Members run the clock again against the new host.
- **IDs, never URLs.** Peers send video IDs only. Each app builds the embed itself, so a peer can make others contact YouTube and nothing else. Direct links never go to peers: the owner fetches them and shares them as files (section 4). That keeps the rule that nothing a peer sends makes a machine fetch a URL.
- **Opt-in.** Loading the player contacts Google from each member's address. A member who has not opted in sees the entry with a Watch button instead of a player, and Settings keeps the choice.
- **Stage.** While a video is the head, each member's player is the stage, and no Opus flows.
- **Wire.** All of this is a wire change and takes the next free ALPN.

## 2. Streaming a desktop or one window

### Capture

| OS | API | Minimum | Who picks | Keeping AudioMosh's window out |
|---|---|---|---|---|
| Linux | xdg-desktop-portal ScreenCast, frames from a PipeWire node ([portal][portal], cited) | Wayland in practice. KDE's portal fails on X11, and GNOME 50 dropped X11 (cited) | The system dialog, every time | The portal cannot exclude a window ([portal][portal], cited). Share windows only |
| Windows | Windows.Graphics.Capture, `CreateForWindow` or `CreateForMonitor` ([WGC][wgc], cited) | Windows 10 1903 | AudioMosh's own list, or the system picker | `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on its window, Windows 10 2004 and later ([Microsoft][wda], cited) |
| macOS | ScreenCaptureKit, `SCStream` with an `SCContentFilter` ([Apple][sck], cited) | macOS 12.3. The app supports 11, so older Macs cannot share | AudioMosh's own list, or `SCContentSharingPicker` on macOS 14 and later | `excludingApplications:` with AudioMosh. `NSWindow.sharingType = .none` no longer hides a window ([Apple][sharingtype], cited) |

More notes:
- **Indicators.** Windows draws a yellow border around a captured item. Turning it off needs a capability that an unpackaged installer may not get (unverified).
- **macOS permission.** macOS asks for Screen Recording permission. Sequoia's monthly re-prompt became rarer in 15.1 ([macOS 15.1 notes][macos151], cited).
- **Crates.** `ashpd` and `pipewire` (already a dependency), `windows-capture` and `screencapturekit`, all MIT or MIT/Apache.
- **The share's sound.** It comes from the existing app capture, which already leaves AudioMosh out. A window share publishes its app's audio as an ordinary audio source next to the video.

### Encoding

Measured on this VM, one thread, 300 frames at a 30 fps target. Two sources: a scrolling document (screen) and 10 s of the Sintel trailer (movie). "Core" is the share of one core that 30 fps takes. The encoders below are those a Rust app could ship. x264 appears for reference only.

| Encoder | License | 720p screen | 720p movie | 1080p movie | Core at 1080p30 |
|---|---|---|---|---|---|
| OpenH264, target 2.5 / 4.5 Mbps | BSD-2. Cisco's patent cover applies only to its downloaded binary ([OpenH264 FAQ][openh264-faq], cited) | 161 fps, 0.74 Mbps, 38.8 dB | 166 fps, 1.98 Mbps, 41.7 dB | 70 fps, 3.55 Mbps, 41.8 dB | 43% |
| libvpx VP8 realtime, target 2.5 / 4.5 Mbps | BSD-3 and a royalty-free patent grant ([libvpx][libvpx], cited) | 116 fps, 1.28 Mbps, 50.6 dB | 76 fps, 2.65 Mbps, 45.2 dB | 54 fps, 4.83 Mbps, 44.4 dB | 56% |
| SVT-AV1 preset 12, CRF 35 | BSD-3-Clause-Clear and the AOM patent license ([SVT-AV1][svtav1], cited) | 87 fps, 0.75 Mbps, 45.2 dB | 79 fps, 0.65 Mbps, 43.2 dB | 41 fps, 1.30 Mbps, 43.9 dB | 73% |
| x264 veryfast, CRF 23 | GPL-2.0+ or a commercial license ([x264][x264], cited) | 182 fps, 0.38 Mbps, 44.7 dB | 80 fps, 1.69 Mbps, 44.7 dB | 38 fps, 3.61 Mbps, 45.9 dB | 78% |

What the table says (measured unless marked):
- **CPU is not the obstacle.** Software encoding at 720p30 costs a fifth to two fifths of one core.
- **Screen text is cheap.** A scrolling page needs 0.4 to 1.3 Mbps at 720p.
- **Video costs 1.7 to 4.8 Mbps** in H.264 or VP8 at 720p and 1080p.
- **Compression.** At similar PSNR, VP8 needs about 1.2 to 1.6 times x264's bits on the trailer, and about twice on scrolling text. OpenH264 gives 3 to 4 dB less than x264 at the same rate on the trailer, and does worse on text. SVT-AV1 at its fastest preset used about 40% of x264's bits on the trailer, for 1.5 to 2 dB less, but more than x264 on text.
- **Caveat.** The trailer is already compressed and compresses easily. A game or a noisy video would need more bits.

**Hardware encoders** are H.264, HEVC and AV1:
- NVENC allows 8 sessions per system on consumer GPUs ([NVIDIA][nvenc], cited).
- AMD AMF and Intel VPL are MIT-licensed SDKs.
- VideoToolbox has a low-latency mode on macOS 11.3 and later, High profile only ([Apple][vt-lowlat], cited).
- On Windows, the Media Foundation H.264 encoder uses a hardware encoder when one is present ([Microsoft][mf-h264], cited).
- VAAPI's H.264 encode is missing from Fedora's Mesa ([Fedora][fedora-va], cited).
- VP8 hardware encoders are rare.

**Frameworks.** GStreamer is LGPL and heavy to bundle on Windows and macOS. FFmpeg is LGPL only when built without its GPL parts and linked dynamically ([FFmpeg][ffmpeg-legal], cited). Direct APIs avoid both.

**Proposal: VP8 in software first, then hardware H.264.**
- **It decodes everywhere without extra plugins.** WebKitGTK decoded VP8 with only GStreamer's good plugins. H.264 failed without `gst-libav`, even though `isConfigSupported` said yes (measured, below).
- **It is royalty-free with a patent grant.** H.264 patents run in the US until about 2031 ([community tracker][h264-patents], cited, unverified), and OpenH264 built from source carries no patent cover.
- **It costs** 26 to 39% of one core at 720p30 (measured).
- **Hardware H.264 comes later.** VideoToolbox and Media Foundation ship with the OS. Use them when every viewer reports a working H.264 decoder: each app test-decodes a short stream at startup, because `isConfigSupported` is not proof (measured).
- **AV1 is a later option for 1080p at low rates.** WKWebView decodes AV1 only with a hardware decoder (cited from WebKit's source).

### Transport over iroh

Today's transport:
- One control stream per guest.
- Audio datagrams of at most 1100 bytes, capped at 100 per second per source.
- Peers may open no unidirectional streams.
- A 128 KiB datagram buffer.

**Datagrams do not suit video.**
- The largest datagram is 1162 bytes (measured on loopback). It can grow to about 1414 with path MTU discovery (cited from noq's source).
- A 1080p keyframe reached 171 KB here (measured). That is about 150 datagrams, and losing any one ruins the frame unless we add FEC.
- noq drops old datagrams only when its 1 MiB send buffer is full ([noq][noq], cited). At these rates that is seconds of video waiting.

**Streams do.** Send one QUIC unidirectional stream per group of pictures: a keyframe and the frames that depend on it. MoQ does this. iroh-live: "Each group travels on its own QUIC stream" ([iroh-live][iroh-live], cited). MoQ Transport maps each subgroup to a stream ([MoQ Transport][moqt], cited).
- QUIC retransmits within the group.
- A group that falls too far behind is reset, and the viewer waits for the next keyframe.
- A viewer who joins starts at the next group, or asks for one.

**Measured on loopback:**
- A frame-sized message on its own stream makes a round trip in 0.19 ms at 10 KB and 0.56 ms at 150 KB, with p99 under 0.75 ms.
- A host process forwarded 1080p at 4.3 Mbps to 15 viewers, 64 Mbps out. It used 4.5% of one core, with p99 sender-to-viewer latency of 2.4 ms.
- So the host's CPU is not the limit; its upload is (section 3). Loopback has no loss and no bandwidth limit, so this measures software overhead only.

**Keyframe requests.**
- A viewer that lost a group sends `KeyframeRequest(stream)` to the host on the control stream.
- The host passes at most one per second per source on to the sender. That is a picture loss indication in RTP ([RFC 4585][rfc4585], cited), and NEW_GROUP_REQUEST in MoQ ([MoQ Transport][moqt], cited).
- A group lasts at most 2 s, so a lost group heals within 2 s even without a request.

**Bitrate control.**
- noq uses Cubic by default. BBRv3 is marked experimental ([noq congestion][noq-cc], cited).
- The sender reads its path's `rtt`, `cwnd`, lost packets and congestion events from `PathStats` (cited). It steps its encoder down on loss or rising RTT, and back up slowly.
- Video takes at most about 70% of what the path carries, so audio keeps room (estimated). noq packs datagrams ahead of stream data in each packet (cited from noq's source), but audio and video share one congestion window.

**At the host.**
- The host forwards each group to every viewer who subscribed.
- When a viewer's backlog passes one group, the host resets that viewer's oldest group: the viewer skips to the newest, as in MoQ.
- At most 2 groups and 2 MiB wait per viewer per stream (estimated limits).

**Relays.** n0's public relays are "rate-limited for relayed traffic" with unpublished limits, "for development and hobby use only" ([iroh relays][iroh-relays], cited). A viewer on a relayed path (`is_relay()`) gets the lowest rate or no video, with a note saying why. A dedicated n0 relay costs $199 a month per region ([n0][n0-managed], cited). A self-hosted relay has no limits.

**Wire and limits (estimated).**
- A group stream starts with a header: source, group sequence, codec, width, height. Then come length-prefixed frames.
- Checked at decode: 1 MiB per frame, 8 Mbps per source averaged over a second, at most 1920 by 1080 and 30 fps.
- The transport lets each guest open 4 unidirectional streams, with a 2 MiB stream window. The host's unacknowledged data per guest grows from about 1.5 MiB to about 5 MiB.

**Audio and video together.** Each video frame carries the sequence number that the sender's audio source had at capture. A receiver draws the frame when that audio packet plays, so the video arrives with the same 200 ms delay as the audio (estimated design).

### Decoding and drawing

**WebCodecs in the webview.** Decode with `VideoDecoder` and draw each `VideoFrame` on a canvas:
- WebView2 has it since Chromium 94 ([caniuse][caniuse-webcodecs], cited).
- WKWebView has it since Safari 16.4 ([WebKit][webkit-164], cited). WebKit's source routes VP8 to libwebrtc's decoder (cited, unverified on a Mac).
- WebKitGTK has it since 2.44 ([WebKitGTK 2.44][wkgtk-244], cited).

**WebKitGTK 2.52.6, at a `tauri://` origin registered secure as wry does it (measured):**
- `VideoDecoder`, `VideoEncoder` and `AudioDecoder` exist, and `RTCPeerConnection` does not.
- `isConfigSupported` said yes to H.264, VP8, VP9, AV1 and HEVC.
- 30 of 30 H.264 frames and 30 of 30 VP8 frames decoded.
- With GStreamer's libav plugin hidden, H.264 decode failed with `EncodingError`, while `isConfigSupported` still said yes. VP8 still decoded.

**What friends on Linux get.** AudioMosh Dev 0.2.1-dev.23's AppImage bundles WebKitGTK 2.52.6 and GStreamer's core libraries, but no GStreamer plugins (measured). So decoders come from each friend's system.
- Tauri's `bundleMediaFramework` would bundle plugins ([Tauri AppImage][tauri-appimage], cited). It adds 13 to 32 MB (2022 data, [tauri#4092][tauri-4092], cited) and works only on Ubuntu build machines.
- Bundling an H.264 decoder would bring the patent question back.

**Rust hands encoded frames to the webview** over a Tauri channel. That is 2.5 to 4.5 Mbps, which is cheap (estimated). Decoded pixels would be 1280 × 720 × 4 bytes × 30 fps, about 110 MB/s, too much for IPC (estimated).

**Native decoding as a fallback.** Decoding in Rust and drawing under a transparent webview is possible: wry has a wgpu example ([wry][wry-wgpu], cited). But the transparency breaks after bundling on macOS ([tauri#13415][tauri-13415], cited), and the decoder would run in the main process instead of the webview's sandbox.

**MSE as another fallback.** Media Source Extensions (fragmented MP4 into `<video>`) answer yes for H.264 and VP9 in WebKitGTK (measured). MSE also buffers about 0.5 s or more (cited, anecdotal), and is not needed while WebCodecs works.

## 3. Fan-out to 16 viewers

The sharer's upload cannot carry 15 copies, and today a guest connects only to the host, so there is no mesh to send through anyway.

Per-viewer rates used (estimated from measured encodes):
- 0.7 Mbps at 360p. Google Meet's 720p screen tile uses 0.75 to 1.5 Mbps ([Meet][meet], cited).
- 2.5 Mbps at 720p30.
- 4.5 Mbps at 1080p30.

YouTube's minimums are higher, 3 and 5 Mbps ([YouTube Live][yt-live], cited).

| Option | Sharer uploads | Host uploads, 7 viewers | Host uploads, 15 viewers |
|---|---|---|---|
| Sharer sends to everyone, 720p | 17.5 / 37.5 Mbps | — | — |
| Sharer sends to everyone, 1080p | 31.5 / 67.5 Mbps | — | — |
| Host forwards, 720p | 2.5 Mbps | 17.5 Mbps | 37.5 Mbps |
| Host forwards, 1080p | 4.5 Mbps | 31.5 Mbps | 67.5 Mbps |
| Host forwards a 720p and a 360p copy, half the viewers on 360p | 3.2 Mbps | 12.1 Mbps | 23.1 Mbps |
| Host forwards 360p to all | 0.7 Mbps | 4.9 Mbps | 10.5 Mbps |
| Watch together (section 1) | about 0 | about 0 | about 0 |

Each listener also costs the host 128 kbps of audio. A host that is also the sharer pays the first rows.

**Home upload.** Median fixed upload is 57 Mbps worldwide and 68 Mbps in the US (Ookla data via [ISPreview][ookla-global] and [ComSoc][ookla-us], cited, secondary). Cable plans with 10 to 35 Mbps up are common, and the FCC's benchmark is 20 Mbps up ([FCC][fcc], cited). So:
- 720p to 7 viewers fits a median connection.
- 1080p to 15 exceeds it.
- The host should be the friend with the best upload. Host migration's **Make next host** already moves the room to that friend.

**Proposal.**
- The host forwards: it already does for audio, and its CPU cost measured small.
- One 720p30 encoding at 1 to 2.5 Mbps, for up to 7 viewers by default.
- Above that, or from a slow host, send a 360p copy beside the 720p one (simulcast, phase 4) and move some viewers to it.
- Temporal layers (L1T3) would let the host halve the frame rate for one viewer without encoding again ([webrtc-svc][webrtc-svc], cited). Whether libvpx's VP8 layers fit our encoder setup is unverified.

## 4. Video files

Two ways:
- **(a) Stream from the owner.** Encode the file again like a screen share, or pass its own frames through when every viewer can decode them.
- **(b) Transfer, then play.** The owner sends the file once to each member through the host. Each member plays it locally with `<video>`, in step by the room clock, as in section 1.

| | (a) Stream from the owner | (b) Transfer, then play |
|---|---|---|
| Start | At once | When enough has arrived. An MP4 with its index first can start after a few seconds (estimated) |
| Host upload | The bitrate times the viewers, for the whole film, at playback speed | The file size times the viewers, once, faster or slower than playback |
| Quality | Encoded again and capped, unless passed through | The file's own |
| Owner's CPU | 18 to 56% of a core for an encoder (measured, 720p to 1080p) | None |
| Pause and seek | Done by the owner's engine | Free, done locally |
| Formats | Anything the owner can decode | What every webview plays: MP4 (H.264 and AAC) and WebM (VP8, VP9, Opus). On Linux this depends on GStreamer plugins (measured) |
| Disk | None | One copy per member, deleted afterwards |
| Late joiner | Sees it at once | Downloads first |
| Owner leaves | Stops | Members who hold the whole file can finish |

The bytes are about the same either way. A 2-hour film at 2 Mbps is 1.8 GB, so 7 viewers cost the host 12.6 GB in both cases (estimated). Transfer wins on quality, on pausing and seeking, and on having no encoder.

**In the queue.**
- A new entry kind, `File { hash, size, duration_ms }`.
- While one entry plays, members fetch the next.
- The head starts once every member who opted in has a few seconds buffered, or after a timeout. A straggler joins late at the room's position.
- The owner still sends `TrackEnded`.
- Direct video links work the same way: the owner fetches the link, as the paste box does today, and shares the file. Peers never see the URL.

**Transfer.**
- Chunks are verified with BLAKE3, so a member can check content that came through a host it does not trust with it.
- iroh-blobs does this, but its line for iroh 1.x, 0.105, is "not yet considered production quality" ([iroh-blobs][iroh-blobs], cited).
- A small chunk protocol of our own, on unidirectional streams through the host, is the fallback (estimated: the host forwards chunks as it forwards video groups).

**Safety.** A member's disk now receives a peer's bytes:
- A random name in the cache folder.
- A size cap, say 4 GiB (estimated).
- The hash checked before use.
- Only the webview decodes it.
- It is deleted when the entry leaves the queue.
- No peer ever sends a path.

**Proposal: transfer, then play.** It reuses phase 1's sync, needs no encoder, and keeps full quality.

## 5. NDI 5

**What it is.** NDI is Vizrt's IP video protocol for production LANs (formerly NewTek's). NDI 5 (June 2021) added Bridge, Remote and Audio Direct, and made reliable UDP the default ([Vizrt][ndi5], cited). The current version is NDI 6.4, from November 2026 ([NDI release notes][ndi-notes], cited).

**Bandwidth** ([NDI white paper][ndi-bw], cited):

| Mode | 1080p60 | 2160p60 |
|---|---|---|
| Full NDI, SpeedHQ | up to 132 Mbps | 250 Mbps |
| NDI\|HX2, H.264 | 16 Mbps | 30 Mbps |
| NDI\|HX3, H.264 | 62 Mbps | 110 Mbps |

**Discovery.** It runs on mDNS, whose "capacity is limited to a single physical or logical LAN". A Discovery Server allows unicast across subnets ([NDI white paper][ndi-disc], cited).

**License** ([NDI SDK licensing][ndi-license], cited):
- The SDK is free for free or commercial products, and its libraries may ship inside the app.
- Each place NDI is used needs the "NDI®" mark, the sentence "NDI® is a registered trademark of Vizrt NDI AB", and a link to ndi.video.
- The EULA makes the app's own license prohibit modifying or reverse engineering the SDK (§3d), and requires keeping up with the latest SDK (§2b).
- Open-source projects may use the headers under MIT, with the library loaded at run time.
- Sending HX needs the Advanced SDK and a vendor ID.

**NDI Bridge** runs on Windows, and as a headless service on Linux since 6.4. The host side needs a public IP and a forwarded port (5990 by default), with no NAT traversal, and it transcodes to H.264 or HEVC ([NDI Bridge][ndi-bridge], cited).

**Internet rooms: no.** Discovery stays on the LAN, a 1080p60 stream takes 16 to 132 Mbps, and Bridge needs a forwarded port with no hole punching. That is the opposite of what iroh gives the room.

**A bridge to OBS on the same LAN: possible, later.**
- NDI in: a member's OBS output becomes an AudioMosh share source.
- NDI out: the room's video becomes an NDI source in OBS through DistroAV, a GPL-2.0 plugin that needs the NDI Runtime ([DistroAV][distroav], cited).
- Cost: proprietary SDK terms on an app that has no license yet. Load libndi only if the user installed the NDI Runtime.
- Simpler first: OBS's Window Capture of AudioMosh's video window, or a local browser source.
- Not now. Reconsider if a friend who streams with OBS asks.

## 6. Security and privacy

**What a screen share reveals.**
- A monitor share shows everything that appears on that screen: notifications with message previews and sign-in codes, other windows and tabs, password-manager popups, file names, DMs.
- A window share shows that one window, its menus and its popups.
- Either can show a secret the sharer forgot was on screen.

**App-only capture is the default.**
- The share sheet offers windows. "Whole screen" is a separate choice with a warning.
- On Linux it is windows only, because the portal cannot keep AudioMosh out of a monitor share.

**"You are sharing" is always visible.**
- The OS indicators: macOS's menu bar indicator, the Windows yellow border, GNOME's top-bar icon.
- AudioMosh's own bar: "You are sharing Firefox with 5 friends" with Stop, a red dot in the room header, and a count of who watches.
- The share sheet suggests the OS's Do Not Disturb. KDE can turn it on while sharing ([KDE][kde-dnd], cited). macOS has a setting for "when mirroring or sharing the display", and whether ScreenCaptureKit triggers it is unverified ([Apple][mac-dnd], cited).

**Never AudioMosh's own window.** House rule: AudioMosh never captures its own output, and its window shows the room's video.
- macOS: excluded by `SCContentFilter`.
- Windows: excluded by `WDA_EXCLUDEFROMCAPTURE`, set only while a share runs, because it also hides the window from Discord's and OBS's captures.
- Linux: windows only, and the picker warns not to pick AudioMosh.
- The sharer never sees its own stream back from the host, as with audio today, so even a mistaken pick makes no hall of mirrors.
- The share's sound comes from the existing app capture, which already excludes AudioMosh.

**Consent.**
- Only the local user starts a share, through the picker.
- No peer can start, request or restart another member's share.
- The Linux portal's restore token is not kept (`persist_mode` 0), so every share passes the picker.
- A share stops when its window closes, when the user leaves the room, and when the app quits.
- Viewers opt in per stream, as with solo and mix. The host forwards video only to subscribers, which also saves upload.

**What the host can see.** QUIC is encrypted hop by hop. The host decrypts every stream to forward it and could record it, as it could record audio today. End-to-end media encryption (SFrame, RFC 9605) would hide content from the host, and is later work.

**Untrusted input.**
- Frame, rate and size limits are checked at decode (section 2).
- Decoding runs in the webview's sandboxed processes, not in AudioMosh's main process. That is one more reason to prefer WebCodecs to native decoding.

**Watch together.**
- YouTube's scripts run in a separate webview with no capability.
- Peers send 11-character video IDs, never URLs.
- Each member opts in, because watching sends their address and viewing to Google.
- This follows the invite design's stance: no trackers or third-party scripts unless the member chooses them.

**Files.** Covered in section 4: a random name, a size cap, a hash check, the webview decodes, deleted after, never a path from a peer.

## 7. Plan

Effort counts focused work at this repo's pace of one change per PR (estimated).

| Phase | What | PRs | Effort | Needs |
|---|---|---|---|---|
| 0 | Prove the player: a throwaway build with a second webview at `https://dev.audiomosh.desktop`, played at home on Linux, macOS and Windows | 0 | 1 to 2 days | The owner and one Windows friend |
| 1 | Watch together for YouTube: core clock; playback state, intents and the video entry kind (ALPN bump); player webview per OS; sync controller and UI; YouTube links in the paste box queue as videos | 4 | 2 to 3 weeks | Phase 0 passes, and the yt-dlp decision |
| 2 | Video files and direct links: verified chunk transfer through the host, cache, prefetch, `<video>` sync with rate nudges | 3 to 4 | 2 to 3 weeks | Phase 1 |
| 3 | Window share at 720p30 in VP8: capture on Linux, then macOS, then Windows; group streams and limits on the wire; keyframe requests; bitrate from `PathStats`; WebCodecs drawing; audio alignment; indicators | 8 to 10 | 5 to 8 weeks | Phase 1's clock. A Mac and a Windows tester |
| 4 | Hardware H.264 (VideoToolbox, Media Foundation, VAAPI), 1080p, simulcast or temporal layers | 4 to 6 | 3 to 5 weeks | Phase 3 |
| 5 | Optional NDI bridge to OBS on the LAN | 1 to 2 | 1 to 2 weeks | A license decision for AudioMosh |

Phase 3 is the large one, because each OS needs its own capture module, and macOS and Windows are tested by people other than the developer.

## Measurements

Everything was measured on 2026-12-06 on the VM described above. The benches are on `claude/video-spike-bench` ([`spike/video`][bench]), not on `main`.

**Encoders.** ffmpeg 6.1.1 (x264, libvpx, SVT-AV1) and the `openh264` crate 0.9.10 built from source. 300 raw frames were treated as 30 fps. The movie is the Sintel trailer from 0:10 (CC BY 3.0), and the screen is `ARCHITECTURE.md` scrolling at 120 px/s beside a dark sidebar. PSNR is luma, frame by frame against the source. Speeds are wall-clock with one thread. More rows (x264 ultrafast, VP8 and SVT-AV1 at 1080p screen, `testsrc2`) are in the branch's results file. For example, x264 ultrafast at 1080p screen ran at 171 fps and 1.23 Mbps, and SVT-AV1 at 38 fps and 1.09 Mbps.

**iroh 1.6.0 on loopback.** Relays were off, as in the engine's tests.

| Message | p50 | p99 |
|---|---|---|
| 1,100 B datagram, round trip | 0.10 ms | 0.19 ms |
| 10 KB on its own stream, round trip | 0.19 ms | 0.29 ms |
| 40 KB | 0.26 ms | 0.36 ms |
| 150 KB | 0.56 ms | 0.72 ms |
| 500 KB | 1.53 ms | 2.10 ms |

**Fan-out.** The host ran as its own process and forwarded each frame on a new stream to each viewer, after reading it whole. The frame sizes came from x264 encodes of the trailer at a 2 s keyframe interval plus scene cuts.

| Stream | Viewers | Host out | Host CPU (one core) | Sender to viewer p50 / p99 | Delivered |
|---|---|---|---|---|---|
| 720p, 2.38 Mbps | 7 | 16.6 Mbps | 2.8% | 0.73 / 2.11 ms | 4200 / 4200 |
| 720p, 2.38 Mbps | 15 | 35.7 Mbps | 4.1% | 0.88 / 2.03 ms | 9000 / 9000 |
| 1080p, 4.28 Mbps | 7 | 30.0 Mbps | 3.3% | 0.83 / 2.37 ms | 4200 / 4200 |
| 1080p, 4.28 Mbps | 15 | 64.2 Mbps | 4.5% | 0.98 / 2.37 ms | 9000 / 9000 |

**WebKitGTK 2.52.6** (Ubuntu 24.04 updates) ran under Xvfb in a Python GTK harness:
- It registered `tauri` as a secure scheme, as wry does, and also loaded pages with `https` and `http://tauri.localhost` bases.
- The YouTube player was muted, and the machine has no sound device.
- The AppImage contents and its WebKitGTK version were read from AudioMosh Dev 0.2.1-dev.23 by listing its squashfs and calling `webkit_get_minor_version` on the bundled library.

**Not measured:**
- Real networks with loss.
- YouTube playback on a home connection.
- WKWebView and WebView2.
- Hardware encoders.
- Capture on any OS. The spike never captured a desktop.

## What the owner tests by hand

- **Phase 0, on each OS at home.** A YouTube video plays in a second webview loaded with an `https://dev.audiomosh.desktop` base, and fails with error 153 in the main window.
- **On a Mac.** `VideoDecoder.isConfigSupported({codec: 'vp8'})` in the app's web inspector, and the decode of a short VP8 clip.
- **On a Linux desktop as friends have it.** Whether H.264 and VP8 decode with only the default GStreamer plugins.
- **After phase 1.** Two machines play the same video. Pause on one, and the other pauses within a second. Seek, and both land within half a second. An ad on one machine catches up after it ends.

## Recommendation

**Yes or no: build watch together for YouTube first.**
- Each member runs YouTube's official player in its own webview, kept in step by the host's clock.
- A video is a kind of queue entry.
- It costs no video bandwidth and follows YouTube's terms, and the room and host migration carry it with one wire change.
- Saying yes also means YouTube links stop going through yt-dlp, which keeps serving other sites.
- Start with phase 0's one-day check that the player plays in each OS's webview.
- Video files follow on the same sync.
- Screen share waits until after both, starting at 720p30 for up to 7 viewers.
- NDI stays out of rooms.

[arntzen]: https://www.w3.org/community/webtiming/files/2018/05/arntzen_mediasync_web_author_edition.pdf
[bench]: https://github.com/OneEyeTurner/AudioMosh/tree/945c739dff1207ad77d43955b738305f11f641da/spike/video
[caniuse-webcodecs]: https://caniuse.com/webcodecs
[discord-wt]: https://support-apps.discord.com/hc/en-us/articles/26502500234519
[distroav]: https://github.com/DistroAV/DistroAV
[fcc]: https://docs.fcc.gov/public/attachments/FCC-26-55A1.pdf
[fedora-va]: https://fedoraproject.org/wiki/Hardware_Video_Acceleration
[ffmpeg-legal]: https://ffmpeg.org/legal.html
[h264-patents]: https://meta.wikimedia.org/wiki/Have_the_patents_for_H.264_MPEG-4_AVC_expired_yet%3F
[html-pitch]: https://html.spec.whatwg.org/multipage/media.html#dom-media-preservespitch
[iroh-blobs]: https://github.com/n0-computer/iroh-blobs
[iroh-live]: https://github.com/n0-computer/iroh-live
[iroh-relays]: https://docs.iroh.computer/relays/rate-limiting
[jellyfin]: https://github.com/jellyfin/jellyfin-web
[kde-dnd]: https://docs.kde.org/stable_kf6/en/plasma-workspace/kcontrol/notifications/
[libvpx]: https://chromium.googlesource.com/webm/libvpx/+/refs/heads/main/PATENTS
[mac-dnd]: https://support.apple.com/guide/mac-help/mchl205da693/mac
[macos151]: https://developer.apple.com/documentation/macos-release-notes/macos-15_1-release-notes
[meet]: https://knowledge.workspace.google.com/admin/meet/prepare-your-network-for-meet-meetings-and-live-streams
[mf-h264]: https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder
[moqt]: https://www.ietf.org/archive/id/draft-ietf-moq-transport-23.txt
[n0-managed]: https://docs.iroh.computer/iroh-services/relays/managed
[ndi-bridge]: https://docs.ndi.video/all/using-ndi/ndi-tools/ndi-tools-for-windows/bridge
[ndi-bw]: https://docs.ndi.video/all/getting-started/white-paper/bandwidth
[ndi-disc]: https://docs.ndi.video/all/getting-started/white-paper
[ndi-license]: https://docs.ndi.video/all/developing-with-ndi/sdk/licensing
[ndi-notes]: https://docs.ndi.video/all/getting-started/release-notes
[ndi5]: https://www.vizrt.com/vizrt/press-center/ndi-5/
[noq]: https://docs.rs/noq/latest/noq/struct.Connection.html#method.send_datagram
[noq-cc]: https://docs.rs/noq-proto/latest/noq_proto/congestion/index.html
[nvenc]: https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-application-note/index.html
[ookla-global]: https://www.ispreview.co.uk/index.php/2025/12/2025-vs-2024-uk-broadband-and-mobile-speeds-vs-the-world.html
[ookla-us]: https://techblog.comsoc.org/2026/08/05/ookla-u-s-dominates-global-wifi-7-while-adoption-grew-300-by-q1-2026/
[openh264-faq]: https://www.openh264.org/faq.html
[portal]: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html
[rfc4585]: https://www.rfc-editor.org/rfc/rfc4585
[sck]: https://developer.apple.com/documentation/screencapturekit
[shareplay]: https://developer.apple.com/videos/play/wwdc2022/110380/
[sharingtype]: https://developer.apple.com/documentation/appkit/nswindow/sharingtype-swift.enum/none
[svtav1]: https://gitlab.com/AOMediaCodec/SVT-AV1/-/blob/master/PATENTS.md
[syncplay]: https://github.com/Syncplay/syncplay
[tauri-13415]: https://github.com/tauri-apps/tauri/issues/13415
[tauri-14422]: https://github.com/tauri-apps/tauri/issues/14422
[tauri-15283]: https://github.com/tauri-apps/tauri/issues/15283
[tauri-4092]: https://github.com/tauri-apps/tauri/issues/4092
[tauri-appimage]: https://v2.tauri.app/distribute/appimage/
[tauri-caps]: https://v2.tauri.app/security/capabilities/
[tauri-ghsa]: https://osv.dev/vulnerability/GHSA-57fm-592m-34r7
[tauri-localhost]: https://v2.tauri.app/plugin/localhost/
[videojs]: https://videojs.org/docs/framework/html/reference/feature-playback-rate
[vt-lowlat]: https://developer.apple.com/documentation/videotoolbox/kvtvideoencoderspecification_enablelowlatencyratecontrol
[wda]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity
[webkit-164]: https://webkit.org/blog/13966/webkit-features-in-safari-16-4/
[webrtc-svc]: https://www.w3.org/TR/webrtc-svc/
[wgc]: https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture
[wkgtk-244]: https://webkitgtk.org/2024/03/27/webkigit-2.44.html
[wry-wgpu]: https://github.com/tauri-apps/wry/blob/dev/examples/wgpu.rs
[x264]: https://www.videolan.org/developers/x264.html
[yt-api]: https://developers.google.com/youtube/iframe_api_reference
[yt-help]: https://support.google.com/youtube/answer/171780
[yt-live]: https://support.google.com/youtube/answer/2853702
[yt-policies]: https://developers.google.com/youtube/terms/developer-policies
[yt-revisions]: https://developers.google.com/youtube/iframe_api_revision_history
[yt-rmf]: https://developers.google.com/youtube/terms/required-minimum-functionality
[yt-tos]: https://www.youtube.com/t/terms
