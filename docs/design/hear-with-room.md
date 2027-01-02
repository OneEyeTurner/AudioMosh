# Hear it with the room

Status: design, approved to build by the owner on 2027-01-01 ("make it as robust as possible. Include a networking + buffer settings menu"). No product code exists yet. The prototypes ran on Linux only (PipeWire 1.0.5, WirePlumber 0.4.17, null sinks, one machine, 2027-01-01). Windows and macOS are unproven and the doc says where. Two adversarial reviews ran against the first draft; their proven findings are folded in and listed at the end.

## The problem

Friends sing along over Discord voice while one of them shares live music through AudioMosh. The sharer hears their own player at once. Everyone else hears it about 250 ms plus the network later (ARCHITECTURE.md, Latency to the host). The others sing in time with what they hear. So the sharer hears the singing late by the whole AudioMosh delay plus Discord's own delay, and cannot sing with them.

The owner, 2027-01-01: "The host of the music singing can't like sing in union and hears us singing delayed back... Is there a way that we could make the delay on the host machine so that they hear the music more in time with peoples latency irl? how accurate is that latency?" Discord stays.

## The short answers

- **Can the sharer hear the music with the room?** Yes. Silence the player at the sharer's speakers, keep capturing it, and play AudioMosh's own copy back after the room's delay. A prototype did this for a host that shares, on one machine.
- **Does that give unison?** No, and nothing can while voices travel over Discord. It removes AudioMosh's share of the lateness, about 250 ms plus the network. Discord's share stays: an estimated 150 to 350 ms each way. Ensemble singing needs about 30 ms.
- **What it buys.** Today the sharer hears the singing roughly 400 to 700 ms behind their music. With the switch the sharer hears the music when the middle friend does, so each voice arrives late by Discord's delay, plus or minus how far that friend's path and device are from the middle. With the nudge slider the sharer can add Discord's delay too and hear the middle friend in time, at the price that friends hear the sharer's voice twice as late.
- **How accurate is the figure?** Inside AudioMosh, an inferred ±20 to 55 ms on wired audio. Bluetooth headphones whose latency the OS does not report add an error of their own, plausibly 50 to 200 ms. Discord's delay is invisible to AudioMosh, so the slider is the only handle on it.
- **Today's workaround works.** A track played through AudioMosh's queue already puts its owner on the room's delay. Measured below.

## 1. Silencing a captured app

The app must go silent at the sharer's speakers and stay at full level in the capture.

| OS | Way | Verdict | Proven here |
|---|---|---|---|
| Linux | Move the app's streams to a null sink that AudioMosh owns | Use this | Yes, with one 42 ms dropout at the move |
| Linux | Stream volume near zero, undone by the capture's gain | Works, rejected: a crash leaves the player near-silent for good | Yes |
| macOS 14.2+ | The share's process tap set to `CATapMutedWhenTapped` | Use this. The stage hand-off's mute already does it | No. Needs the owner's Mac |
| Windows | Session volume near zero (0.002, -54 dB), undone by the capture's gain | The only way. Blocked on one live test | No. Needs a friend's PC |
| Windows | Mute the session | No: a muted session captures as silence | No (others measured it) |
| Windows | Route the app to another endpoint | No: no supported API, no null endpoint without a driver | No |

Where silencing is impossible the switch is not hidden. It shows disabled with the reason.

### Linux: park the streams on a null sink

AudioMosh's capture links each app stream's output ports to its own capture stream (ARCHITECTURE.md, Capture). Those links do not pass through a sink. So the stream can move to any sink and the capture keeps hearing it.

Measured with `silence.sh` and `undo.sh` (a 440 Hz tone at 0.5 from `pw-play`, shared by `mosh host`, read by a `mosh join` guest and by `rawcap`, a 17-line dump of `capture::open`):

| Step | Speakers (null sink monitor) | Capture |
|---|---|---|
| Baseline | -6.0 dB | -6.0 dB |
| Stream moved to the park sink (`target.object` metadata, or `pactl move-sink-input`) | digital silence | -6.0 dB, after one gap of 42 ms (two 1024-frame quanta) |
| Stream moved back | -6.0 dB | -6.0 dB, no gap |
| Park sink destroyed while parked | back at -6.0 dB within 1 s, by WirePlumber alone | -6.0 dB |
| The sink's owner killed with `kill -9` (reviewer's run) | back at full level on the default sink, no repair step | |
| Stream volume 0.002 | -60.0 dB (54 dB down) | -6.0 dB, tone to residue 126.2 dB, the same as at full volume, no discontinuity |
| Stream volume 0.0011 | -65.2 dB | -6.0 dB, 126.2 dB |

The design:

- **The sink.** AudioMosh creates the park sink on its own PipeWire connection, without `object.linger`, under a name that is new each run (`audiomosh-park-<pid>-<n>`), with the lowest `priority.session`, so WirePlumber never picks it as the default when the user's real sink goes away (a suspicion from review, to be tested).
- **The move.** It writes `target.object` with the sink's **name** on each captured stream's node in the `default` metadata, and leaves the stream's volume alone. The name matters. Written as a serial, WirePlumber saves the target under the stream's restore key, which is `media.role` first, and a reviewer's run parked another app of the same role, silent and unshared. Written as a name, nothing is saved.
- **New streams.** A player that opens a stream per song (browsers, mpv) starts each one on the default sink. With a name target nothing parks it for AudioMosh, so the capture's registry watch, which already sees each new app stream, parks it in the same event. Measured by the reviewer: dry for 110 to 120 ms with a mover 150 ms late, 0 ms with an immediate one.
- **The user's own routing.** Writing `target.object` makes WirePlumber overwrite or clear the target it had saved for that app (reviewer's run: a player routed to a second sink came back on the default after park and restore). So before parking AudioMosh reads the stream's current target, records it in a journal, and writes it back on restore.
- **Restore.** Turning the switch off, ending the share, quitting, or any fail-safe below writes the recorded target back (or clears the key when there was none) and destroys the sink. Restore is idempotent: it sets a state, and a second run changes nothing.
- **A crash.** The sink dies with AudioMosh's connection and WirePlumber relinks the stream to the default sink, so the music is audible within a second with no repair step. A user with a non-default route gets it back when AudioMosh next starts and replays the journal (`monitor.json`, a new file; the hand-off's journal cannot gain an entry kind).
- **The move costs the room one 42 ms gap** when the switch turns on. Moving back costs none.
- The low-volume way has no gap and needs no sink. It is rejected on Linux because WirePlumber saves stream volumes: after a crash the player would start at -54 dB on every later launch. It also leaves the dry music 54 dB down in the speakers, ahead of the delayed copy.
- `node.dont-reconnect` streams cannot be moved. The switch says so and stays off.

**The Discord rule.** A Discord screen share with audio creates `discord_capture` nodes that link to every stream, parked ones included. While one is live, Discord's viewers would hear the parked player and AudioMosh's delayed copy of it. The capture's own registry watch sees them on Linux, and `Capture::discord_share` gives the fact. While it reports a share the delayed copy stays off and the player sounds as usual, with the switch left on. Once no such node has existed for 5 s the copy comes back by itself. The wait covers the moments in which Discord rebuilds its nodes during a share. The prototypes ran in a private PipeWire with null sinks only and no Discord, as the live-test rule asks.

**No feedback.** An app share captures only the chosen app's nodes. The delayed copy plays from AudioMosh's own stream, which the capture never links (its own pid, ARCHITECTURE.md, Capture). In the prototype the sharer's ears showed one correlation peak at the delay and nothing above the noise elsewhere (next peak 0.06 to 0.12 of the main one, the same as for a plain guest). v1 offers the switch for app shares only. A share of everything would have to park every other app.

### macOS: `CATapMutedWhenTapped`

Apple documents that a tap keeps capturing in both muted modes, and that `mutedWhenTapped` silences the app only while a client reads the tap. The stage hand-off already mutes an app share this way (`capture::macos::taps`). What is new is holding that mute while the monitor sounds.

- **Two owners of one flag.** The hand-off's `unmute` clears every mute it does not know as the user's. If the hand-off and the monitor both held the tap's mute, the hand-off's unmute would bring the dry music back under the monitor. So the tap keeps two reasons for its mute and unmutes only when both are gone.
- The ignored live test `mutes_the_tap_of_a_shared_app_and_still_hears_it` (`control/macos.rs`) exists and asks for more than half the level. The macOS PR runs it first and tightens it to 1 dB.

Unproven, for the owner's Mac. A dev build tests both in Settings, About, with no toolchain (`hear-with-room/hand-check-macos.md`, `silencing::tap`):

- **Test silencing on this Mac.** Does the player go silent while the tap holds its level? No property tells what the speakers play, so the owner answers that part. It tries a tap created muted first. When the music played on, it offers the switch of a running tap behind a stronger warning. It logs whether macOS reported each tap as muted.
- **Test a crash while silenced.** `kill -9` during a muted share, which the app does to itself. One project reports the tapped app stays silent until it restarts its audio. Apple says nothing.

Without the capture permission a tap mutes the app and delivers zeros. The switch must see non-zero samples before it mutes, as the test does.

### Windows: a session volume near zero

Process loopback hears an app after its session volume (ARCHITECTURE.md, App volume on Windows), and the capture already undoes that volume down to -60 dB (`gain::FLOOR`). So setting the session to 0.002 silences the app to -54 dB while friends hear it at full level. The engine mixes in float, so the round trip costs rounding only: one published probe on Windows 11 found 0.00 dB error after the inverse gain down to -80 dB. Linux's float path measured the same way above.

This rests on "after the session volume", which the repo itself calls unproven on hardware. One CI run on Server 2025 claims the opposite. The ignored live test `undoes_the_session_volume_and_a_mute_stays_silent` settles it, and so does **Test silencing on this PC** in a dev build's Settings, which needs no toolchain (`hear-with-room/hand-check-windows.md`). Until a friend runs one of them, the switch on Windows is disabled and says "Not on Windows yet".

Costs that stay even if it passes:

- The dry music is still there, 54 dB under the delayed copy. In a quiet passage the sharer may hear it faintly, early.
- Windows saves session volumes. A crash leaves the player at 0.2 %. So every change is written to `monitor.json` first and repaired at the next start, as the hand-off's mute is.
- A user who moves the app's slider while the switch is on wins: the switch turns off and restores nothing.
- A stereo loopback on a 7.1 output has been measured 11.5 dB low. Unrelated to this feature, but the same test session should check it.

## 2. The delay

### Where the copy comes from

The sharer's session feeds its own encoded packets into its own mixer as a stream only it hears. So the sharer hears the Opus the room hears, drift between the capture clock and the output clock is handled by the existing `DriftController`, and nothing goes on the wire. No host version matters and old peers see no change.

This is new code for both roles. `Room::send_audio` loops a host's packets back through `router.forward`, which `StreamKey::audible_to` blocks for a live share, and `subscription_set` drops the key too. `audible_to` stays as it is, because the router and the stage controls read it. The session gets a monitor entry of its own beside the subscription set. The prototype instead flipped `audible_to`, which proves the audio path and nothing about that wiring.

While the monitor sounds, the sharer's stage bars read the monitor stream, not the send tap, so they move with what the sharer hears.

### The invariant: parked only while the monitor sounds

The player is silenced if and only if the monitor is delivering sound to the output. Everything robust about the feature follows from this one rule.

- **Off stage.** When the share holds no seat the monitor stops and the player is restored. The stage hand-off then does what it always did: mute or pause under its policy, give the app back 3 s after the stage empties, nothing under *Do nothing*.
- **Fail safe.** If the monitor cannot start, or its stream misses its buffer target and 500 ms more of what the capture delivers, or the output device fails, the player is restored at once and the switch shows why. The sharer never sits in silence.
- **Order.** On: start the monitor, wait until its buffer has filled and it sounds, then park. Off: restore, then stop the monitor. A short overlap of dry and delayed music is the safe side of both.
- **Stop sharing, quit, host change, room closed.** Each restores. A host change keeps the share, so the monitor keeps sounding and holds its delay (below).
- **Crash.** Linux heals by itself and replays the journal for a custom route. Windows replays the journal. macOS is the owner's `kill -9` test.

### How much

Each member's ears are a known time behind the sharer's send:

- For a host that shares: guest M hears at `heard_M`, the figure on M's row (the way out plus M's own delay).
- For a guest S that shares: guest M hears at `rtt_S / 2 + rtt_M / 2 + own_M`, and the host at `rtt_S / 2 + FLOOR_MS`. The host has no row, so its own delay is taken as the floor. That is wrong for a host on Bluetooth or on a larger buffer setting, by that much.

The target is the **median** of those over every other member who hears the stage: guests that report an own delay, and the host as above. The sharer's own row never counts.

`extra = clamp(median - natural, 0, 500) + nudge`, and the monitor's buffer target is `200 ms + extra`, never under 200 ms.

- **`natural`** is the sharer's own chosen buffer target (200 ms by default) plus its output delay (`PlaybackHandle::output_ms`). It holds no stream's fill error and no extra. Both reviewers showed why: `own_delay_ms` today adds the largest stream's `error_ms`, measured against that stream's target, so a monitor that ramps up reads as a shorter own delay and the rule asks for more. Modelled with the repo's controller constants, the extra ran to the 500 ms clamp and was still moving after 90 s. With `natural` as defined it settles.
- **What friends see.** The figure a sharing guest reports (`OwnDelay`) leaves the monitor stream out, so its row still says when it hears other people's streams. A listener's own nudge is part of its real delay and is reported.
- **Median, not slowest.** One friend on a relay must not drag the sharer away from the other four. With two others it is their midpoint. With one it is that friend.
- **The cap** of 500 ms keeps a broken figure from parking the sharer far behind.
- **No rows.** Alone in the room, or just after a host change cleared the table, the rule holds the last extra. Before any table it is 0.
- **The floor.** The monitor never plays under the sharer's own buffer target, so a negative nudge only takes back extra. The slider's help says so when it has no effect.
- The rule is a pure function in `mosh_core::latency`, tested with tables and in a closed loop with the controller.

### What the prototype did and did not show

`hear.sh`: white noise from `pw-play`, one recorder with a channel each for the player, the sharer's ears and the guest's ears, cross-correlated over seven 4 s windows.

| Run | Sharer's ears after the player | Guest's ears after the player | Guest minus sharer |
|---|---|---|---|
| Monitor on, no extra delay, guest held 120 ms | 283.8 ms | 393.8 ms | +110.1 ms |
| Monitor on, 119 ms of hold typed in (table 381 - own 262), guest held 120 ms | 403.8 ms | 393.1 ms | -10.7 ms |
| For comparison: one queued track heard by both, no hold (`queue.sh`) | | | -11.3 ms |

It showed that a host can hear its own share through the receive path, that a delay added there moves its ears by that amount, and that the figures the rule would read (381 and 262) ask for the right delay to about 11 ms raw.

It did not show more than that:

- Only a host shared. No guest sharer ran.
- The relays were off and both peers were on one machine, so every round trip was 0. A hold stood in for a network.
- The rule did not run. The 119 ms was computed by hand from the printed figures and passed in as a hold.
- The player was silenced by volume 0.002, the way this doc rejects for Linux. Park and monitor never ran together.
- The 11 ms that remains also shows between two members on the queue, so it is probably the rig: the two null sinks and their recorder links. The sinks were never swapped to isolate it.

### Following changes without jumps

The table changes every 2 s and each figure wobbles by 10 to 20 ms. The monitor recomputes on each table, ignores a change under 20 ms (`HOLD_MS`), and moves the stream's buffer target. The `DriftController` steers the fill there within its ±0.5 %: 5 ms per second, 8.6 cents of pitch, what drift control already does to every stream.

A reviewer patched a copy of `receive.rs` to test this, and found what the buffer-target PR must get right:

- **Raising works**: 200 to 300 ms arrived within 5 ms at 19.6 s with no discontinuity. It then overshoots by about 10 ms and settles near 33 s (the integral term). The PR either resets the integral on a retarget or states the settling time.
- **The caps must follow, in the right order.** The jitter buffer skips past 10 pending packets and the stall rule trims a queue 60 ms over the target (`playout.rs`, `pop`). Left where they are, a steady 300 ms target under 40 ms of jitter dropped 27 packets in 119 s. Moved with the target, lowering 300 to 200 dropped 3 packets (60 ms) because the trim fired on the audio still queued. So the caps rise with the target at once, and fall only after the fill has arrived.
- The prototype's `Session::set_hold` queues packets and jumps. It stays a test lever.

### Should every guest align too?

Guests could each add delay up to the slowest member, within a cap, so the whole room hears the music at one instant.

- Benefit: every pair of friends would hear each other late by Discord's delay alone. Without it each pair is also off by the difference of their paths and devices.
- Cost: everyone's music gets later, so a skip or a pause feels slower. Each guest's reported figure would include the added delay, so the wire needs the natural figure beside it and the host's own row, or the alignment feeds on itself as the sharer's rule would have. That is a wire change, and it would take the next free ALPN number on the pinned issue when it starts (`audiomosh/38` today: main is at 35 and another PR claims 37). And it aligns only what AudioMosh can see: a friend on unreported Bluetooth stays late whatever the room does.
- Verdict: not in this series. The listener's own nudge (below) gives any one friend the same result for their own ears with no wire change. Revisit once friends have used the switch and the readout shows their spread.

## 3. Accuracy

### What AudioMosh measures, and how wrong each part is

The network and Bluetooth rows come from `sources.md`. The wired-output and buffer rows are this doc's estimates, not measurements.

| Part | Source | Error |
|---|---|---|
| The way out | Half the smoothed QUIC round trip, ack delay taken off | 5 to 15 ms on paths that split 40/60; about 8 ms on LTE medians; more over a relay or while an upload queue is full |
| Output latency, wired | cpal's `playback - callback`: ALSA's delay, WASAPI's queued frames plus `GetStreamLatency`, Core Audio's buffer plus device latency plus safety offset | Estimated 10 to 20 ms. WASAPI's term has been seen as 0 on Windows 10. Core Audio's leaves the stream latency out |
| Output latency, Bluetooth | The same call | Linux: the headset's report, else a codec constant (SBC 200 ms). macOS: one report that AirPods always read 160 ms; on an iPhone the same API stayed at 160 while measured latency ran 155 to 220 ms. Windows: no evidence it reports any |
| Buffer | The buffer target plus the smoothed fill error | Estimated 10 to 30 ms. Drift control steers the fill, not the delay, so packets that arrive late on average play that much later |
| The capture | The same for the monitor and the room | Cancels |

The output and buffer errors apply at both ends, the sharer's and the friend's. Added in quadrature they give about ±20 to 55 ms on wired audio, and 45 to 115 ms if every error leans the same way. Published Bluetooth figures are whole chains of 130 to 320 ms from tap to sound, of which the part an OS fails to report is unknown; one comparison put AirPods 45 to 85 ms behind the same tablet's speaker.

### What AudioMosh cannot see

Discord's voice path: microphone capture, noise suppression, Opus, the trip through Discord's server, the listener's jitter buffer and output. The only measurement found for Discord is about 300 ms one way (2018, second hand). Other call apps measured 130 to 330 ms one way by varying methods. This doc plans on 150 to 350 ms on wired audio, more on Bluetooth, and it moves during a call as the jitter buffer adapts. No API tells another app.

### What a singer still hears

One friend whose row reads 280 ms, and a Discord delay of 250 ms each way:

| | Sharer hears the friend's voice | Friend hears the sharer's voice |
|---|---|---|
| Today | 530 ms late | 30 ms early |
| Switch on, nudge 0 | 250 ms late | 250 ms late |
| Switch on, nudge +250 ms | in time | 500 ms late |

With several friends the sharer matches the middle one only. Rows of 280, 320 and 600 ms put the sharer at 320: it hears the three voices 210, 250 and 530 ms late, and the friend at 600 hears the other two 30 to 70 ms early. The nudge moves all three by the same amount. So "in time" holds for the middle of the room, within the errors above and Discord's wander, and the spread between friends stays.

Ensemble studies put the limit for playing together near 25 to 30 ms one way, and find 100 to 200 ms workable when one side leads and the other follows. No study of singing along to a delayed track was found.

**The physical limit.** Sound that leaves one person reaches another a Discord delay later. For two people to hear each other in time each would have to hear the music a Discord delay before the other, which is only possible when that delay is zero. So at most one listener can hear every voice in time with the music, and that listener's own voice is then the latest of all. "In time" can mean one of two things:

1. The room hears the music about together, and every voice is late by about Discord's delay. Nobody is the odd one out. This is the switch at nudge 0, and the default.
2. One person, the audience seat, hears the choir in time. This is the nudge. It suits whoever wants to listen to friends sing, not whoever wants to lead.

### The slider and a clap test

- **The nudge slider: build it**, for every listener and not only the sharer. It is the only handle on Discord's delay and on silent Bluetooth, and it is the same buffer target the switch already moves. Friends sing or count on the beat, and the listener moves the slider until they land. A spoken syllable is the better test signal: Discord's noise suppression may remove claps (unverified).
- **An automatic calibration: not in this series.** Measuring the real loop means correlating a friend's microphone, as Discord plays it, against the music, and noise suppression is built to remove music from a microphone. A tap-along measures the tapper, not Discord. Neither has evidence behind it yet, and the slider gets an answer by ear.

## 4. Today's workaround: the queue

A track in AudioMosh's queue is sent by its owner and heard by its owner through the room (`StreamKey::audible_to`). `queue.sh` played white noise from the queue and recorded both members' outputs on one clock:

| Owner of the track | Guest held | Guest's ears minus host's ears |
|---|---|---|
| Host | 0 ms | -11.3 ms |
| Host | 100 ms | +91.2 ms |
| Guest | 0 ms | -9.9 ms |
| Guest | 100 ms | +89.5 ms |

Confirmed: the owner of a queued track hears it with the room. A 100 ms hold moved the guest by 102.5 and 99.4 ms, and with no hold the two members were about 11 ms apart on this rig whoever owned the track. So friends who want to sing tonight can queue the songs, from files or links, instead of sharing a player. The queue does not cancel a slow member's network, and neither will the switch: each member still hears at their own figure.

## 5. Settings: Network and buffer

A new category in Settings. Every control says what it does to what the user hears. Nothing here changes the wire, and every setting is a new field of `settings.json` that an older build ignores.

**Hear it with the room** (switch, off by default). "While you share an app, you hear it late, when your friends do, so singing along lines up. Your player goes quiet and AudioMosh plays it back to you." Under it, while on: "You hear your music 320 ms late." When it cannot work, the switch is disabled and says why: "A Discord screen share with audio is on", "This player cannot be moved", "Needs macOS 14.2", "Not on Windows yet", "Only for an app you share".

**Nudge** (slider, -100 to +400 ms, 0 by default, 10 ms steps). "Move what you hear later or earlier. Ask friends to count along: later if they sound late, earlier if they sound early." It applies to the stage as this member hears it, sharer or listener. At the floor it says "You already hear it as early as your buffer allows."

**Buffer** (three choices, the ms shown).

| Choice | Target | Sentence |
|---|---|---|
| Low delay | 120 ms | "Music reaches you sooner. A weak connection will crackle or drop out." |
| Balanced | 200 ms | "The default. Rides out ordinary Wi-Fi." |
| Smooth | 350 ms | "Music reaches you later. Survives a poor connection." |

The choice is this member's own and sets the base target of every stream it hears. It does not adapt by itself: friends align to the figure this member reports, and a buffer that moved on its own would move everyone's sharer. The stall rules and caps scale from the target, as the monitor's do. A member on Smooth reports 150 ms more and its row may read fair, since the level is judged past a 250 ms floor; the row's tooltip already names the buffer's part. Whether the level should forgive a chosen buffer is left to that PR.

**Right now** (read only, while in a room). Each line is a number the engine already has:

- Round trip to the host, and the path: direct, or through a relay and which one.
- Packets lost and packets late, over the last 10 s, for the stream on stage.
- Buffer level against its target.
- Output delay as the device reports it. When the device looks wireless (a PipeWire `api.bluez5` node, a Core Audio Bluetooth transport, a Windows endpoint on the Bluetooth bus), a warning: "Bluetooth adds delay this number may not include. Use Nudge."
- The host sees its own row here, which Everyone here does not show.

**Not here:** room-wide alignment (section 2), an adaptive buffer, and any codec or bitrate choice. None has a reason yet.

## 6. The plan

One PR open at a time from this branch, each one kind of work, each ending in a proof. The silencing lands before the monitor, so no build can play the music twice or leave a flag that does.

| PR | What | Proof | Needs an ear |
|---|---|---|---|
| 1 | `docs(design)`: this doc | Prototype numbers, two adversarial reviews | no |
| 2 | `test(storybook)`: the Network and buffer category, mocked, every state of the switch | Storybook build and smoke in CI; the shots for the owner to look at | owner looks |
| 3 | `feat(audio)`: a per-stream buffer target with caps that follow it | Core tests on simulated clocks: raise and lower by 100 ms with no skipped packet, a raised target under 40 ms of jitter drops nothing, settling time stated. A tone through both changes has no discontinuity | no |
| 4 | `feat(capture)`: park and restore on Linux, with the journal | Ignored live tests on a null sink: speakers silent and capture level held; a second stream of the app parks with no dry audio; another app of the same role stays put; a custom route comes back after restore and after `kill -9` plus restart; refusal while `discord_capture` nodes exist; the park sink never becomes the default | Linux dev machine, real speakers |
| 5 | `feat(engine)`: the monitor stream, the delay rule, the invariant and its fail-safes, behind `mosh --hear-with-room[=<nudge>]` | Rule tests on tables and in a closed loop with the controller. A verify journey on null sinks: the sharer's and a held guest's ears within 20 ms, one correlation peak, the player audible again within 1 s of a killed monitor, a guest sharer as well as a host | no |
| 6 | `feat(app)`: the settings wired, the buffer choice, the readout, ARCHITECTURE.md | Storybook, a verify journey, before and after shots | owner, with friends on Discord |
| 7 | `feat(capture)`: macOS, the tap muted for the monitor, two mute reasons | The existing ignored mute test first, tightened to 1 dB; `kill -9` recovery | owner's Mac, AirPods once |
| 8 | `feat(capture)`: Windows, volume near zero with the journal | The existing ignored live test first, before any code. Then a live test at 0.002 | a friend's PC |

PRs 2 to 6 give Linux sharers the feature and everyone the settings. 7 and 8 wait on real machines and can land in either order; a sibling session could take each once PR 5 has fixed the monitor's interface. No PR changes the wire, so no ALPN number is claimed.

## The prototypes

Throwaway. The scripts in `docs/design/hear-with-room/` are what ran, kept so the numbers can be rerun. They expect a private PipeWire with null sinks `speakers` and `guest-ears` and an `env.sh` that points at it. `prototype.patch` is the hack to `audible_to`, the CLI's hold and a print of the own delay. `rawcap.rs` is the capture dump. None of it is product code.

`sources.md` holds the cited facts others documented or measured, each with its link and a label.

`hear-with-room/hand-check-linux.md` is the owner's check on a real machine: CachyOS, a real Spotify, real speakers, a friend on a Discord call.

## What the adversarial reviews changed

Two reviewers attacked the first draft, one on capture and the pipeline with the PipeWire rig, one on the timing and the claims. Neither found a reason to drop the approach. A finding counted only with a run, a derivation or a line of code behind it.

- The delay rule fed back through `own_delay_ms` (both reviewers, each with a model). Fixed by the definition of `natural`.
- Lowering a target skipped audio, and a raised target under jitter dropped packets unless the caps follow. Now a requirement of PR 3.
- Parking erased the user's saved route, and a serial target parked a second app. Now: name target, registry mover, recorded route, journal.
- Off stage with an empty stage the sharer would have heard nothing. Now the invariant.
- macOS hand-off and monitor would have fought over one mute flag. Now two reasons.
- "Everyone hears the music together" was false with more than one friend. Rewritten around the middle friend, with a three-friend example.
- The prototype was overstated in four ways, and the rig's 11 ms was called skew without isolating it. Now listed.
- Five numbers had no support in the sources, and the ±20 to 40 ms total did not follow from its own rows. Relabelled or removed.
- The CLI flag would have shipped before the silencing. The plan's order changed.
- `kill -9` of the park sink's owner was untested. The reviewer ran it and it repairs.
