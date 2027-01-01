# Hear it with the room

Status: design and prototype verdict. No product code exists. The prototypes ran on Linux only (PipeWire 1.0.5, WirePlumber 0.4.17, null sinks, one machine, 2027-01-01). Windows and macOS are unproven and the doc says where.

## The problem

Friends sing along over Discord voice while one of them shares live music through AudioMosh. The sharer hears their own player at once. Everyone else hears it about 250 ms plus the network later (ARCHITECTURE.md, Latency to the host). The others sing in time with what they hear. So the sharer hears the singing late by the whole AudioMosh delay plus Discord's own delay, and cannot sing with them.

The owner, 2027-01-01: "The host of the music singing can't like sing in union and hears us singing delayed back... Is there a way that we could make the delay on the host machine so that they hear the music more in time with peoples latency irl? how accurate is that latency?" Discord stays.

## The short answers

- **Can the sharer hear the music with the room?** Yes. Silence the player at the sharer's speakers, keep capturing it, and play AudioMosh's own copy back after the room's delay. The prototype put a sharer's ears within 1 ms of a guest's, net of the rig's own 11 ms skew.
- **Does that give unison?** No, and nothing can while voices travel over Discord. It removes AudioMosh's share of the lateness, about 250 ms plus the network. Discord's share stays: an estimated 150 to 350 ms each way. Ensemble singing needs about 30 ms.
- **What it buys.** Today the sharer hears the singing roughly 400 to 700 ms behind their music. With the switch, everyone hears the music together and every voice arrives late by Discord's delay alone, the same for the sharer as for everyone else. With the nudge slider the sharer can add Discord's delay too and hear the friends in time, at the price that the friends hear the sharer's voice twice as late.
- **How accurate is the figure?** Inside AudioMosh, about ±20 to 40 ms on wired audio. Bluetooth headphones that report no latency make it wrong by 130 to 320 ms. Discord's delay is invisible to AudioMosh, so the slider is the only handle on it.
- **Today's workaround works.** A track played through AudioMosh's queue already puts its owner on the room's delay. Measured below.

## 1. Silencing a captured app

The app must go silent at the sharer's speakers and stay at full level in the capture. Every OS does this differently.

| OS | Way | Verdict | Proven here |
|---|---|---|---|
| Linux | Move the app's stream to a null sink that AudioMosh owns | Use this | Yes, with one 43 ms dropout at the move |
| Linux | Stream volume near zero, undone by the capture's gain | Works, rejected: a crash leaves the player near-silent for good | Yes |
| macOS 14.2+ | The share's process tap set to `CATapMutedWhenTapped` | Use this. The stage hand-off's mute already does it | No. Needs the owner's Mac |
| Windows | Session volume near zero (0.002, -54 dB), undone by the capture's gain | The only way. Blocked on one live test | No. Needs a friend's PC |
| Windows | Mute the session | No: a muted session captures as silence | No (others measured it) |
| Windows | Route the app to another endpoint | No: no supported API, no null endpoint without a driver | No |

### Linux: park the stream on a null sink

AudioMosh's capture links each app stream's output ports to its own capture stream (ARCHITECTURE.md, Capture). Those links do not pass through a sink. So the stream can move to any sink and the capture keeps hearing it.

Measured with `silence.sh` and `undo.sh` (a 440 Hz tone at 0.5 from `pw-play`, shared by `mosh host`, read by a `mosh join` guest and by `rawcap`, a 17-line dump of `capture::open`):

| Step | Speakers (null sink monitor) | Capture |
|---|---|---|
| Baseline | -6.0 dB | -6.0 dB |
| Stream moved to the park sink (`target.object` metadata, or `pactl move-sink-input`) | digital silence | -6.0 dB, after one gap of 42 ms (two 1024-frame quanta) |
| Stream moved back | -6.0 dB | -6.0 dB, no gap |
| Park sink destroyed while parked | back at -6.0 dB within 1 s, by WirePlumber alone | -6.0 dB |
| Stream volume 0.002 | -60.0 dB (54 dB down) | -6.0 dB, tone to residue 126.2 dB, the same as at full volume, no discontinuity |
| Stream volume 0.0011 | -65.2 dB | -6.0 dB, 126.2 dB |

The design:

- AudioMosh creates the park sink on its own PipeWire connection, without `object.linger`, under a name that is new each run (`audiomosh-park-<pid>-<n>`). It moves each captured stream of the share there by writing `target.object` on the stream's node in the `default` metadata. It leaves the stream's volume alone.
- Turning the switch off, ending the share or closing the app clears the key and destroys the sink.
- **A crash repairs itself.** The sink dies with AudioMosh's connection and WirePlumber relinks the stream to the default sink. WirePlumber also saves a stream's target by the sink's name, so a player that restarts would go back to a sink of the same name. A new name each run means the saved target never matches. The research run confirmed both halves on these versions. Not yet tested: `kill -9` of the owning process, as opposed to destroying the node. That test belongs to the Linux PR.
- **The move costs the room one 42 ms gap** when the switch turns on. Moving back costs none. Acceptable for a switch pressed once.
- The low-volume way has no gap and needs no sink. It is rejected on Linux because WirePlumber saves stream volumes: after a crash the player would start at -54 dB on every later launch until someone finds the slider. It also leaves the dry music 54 dB down in the speakers, ahead of the delayed copy.
- `node.dont-reconnect` streams cannot be moved. The switch says so and stays off.

**The Discord rule.** A Discord screen share with audio creates `discord_capture` nodes that link to every stream, parked ones included. While one is live, Discord's viewers would hear the parked player and AudioMosh's delayed copy of it. `capture::discord_share_active()` already detects this on Linux. The switch refuses to turn on while it reports a share and turns off when one starts. The prototypes ran in a private PipeWire with null sinks only and no Discord, as the live-test rule asks.

**No feedback.** An app share captures only the chosen app's nodes. The delayed copy plays from AudioMosh's own stream, which the capture never links (its own pid, ARCHITECTURE.md, Capture). In the prototype the sharer's ears showed one correlation peak at the delay and nothing above the noise elsewhere (next peak 0.06 to 0.12 of the main one, the same as for a plain guest). v1 offers the switch for app shares only. A share of everything would have to park every other app, which is more than the sharer asked for.

### macOS: `CATapMutedWhenTapped`

Apple documents that a tap keeps capturing in both muted modes, and that `mutedWhenTapped` silences the app only while a client reads the tap. The stage hand-off already mutes an app share this way (`capture::macos::taps`), so the capture code exists. What is new is holding that mute for the whole share instead of for an off-stage period.

Unproven, for the owner's Mac:

- That the tone still arrives at its own level while muted. The hand-off relies on it but the live test `captures_the_tone_of_afplay` runs unmuted.
- `kill -9` during a muted share. One project reports the tapped app stays silent until it restarts its audio. A comment at `crates/mosh-audio/src/capture/macos/hal.rs:332` says a crash cannot leave the app muted. One of them is wrong.
- Without the capture permission a tap mutes the app and delivers zeros. The switch must see non-zero samples before it mutes.

### Windows: a session volume near zero

Process loopback hears an app after its session volume (ARCHITECTURE.md, App volume on Windows), and the capture already undoes that volume down to -60 dB (`gain::FLOOR`). So setting the session to 0.002 silences the app to -54 dB while friends hear it at full level. The engine mixes in float, so the round trip costs rounding only: one published probe on Windows 11 found 0.00 dB error after the inverse gain down to -80 dB. Linux's float path measured the same way above.

This rests on "after the session volume", which the repo itself calls unproven on hardware. One CI run on Server 2025 claims the opposite. The ignored live test `undoes_the_session_volume_and_a_mute_stays_silent` settles it. Until a friend runs it, Windows gets no switch.

Costs that stay even if it passes:

- The dry music is still there, 54 dB under the delayed copy. In a quiet passage the sharer may hear it faintly, early.
- Windows saves session volumes. A crash leaves the player at 0.2 %. So every change is written to a journal first and repaired at the next start, as the hand-off's mute is (`handoff.json`). This needs a file of its own, because the journal's entry type cannot gain a variant (AGENTS.md, persisted formats).
- A user who moves the app's slider while the switch is on wins: the switch turns off and restores nothing.
- A stereo loopback on a 7.1 output has been measured 11.5 dB low. Unrelated to this feature, but the same test session should check it.

## 2. The delay

### Where the copy comes from

The sharer's session feeds its own encoded packets into its own receive pipeline, as a stream only it hears. The host already forwards its own packets locally (`router.forward`); a guest does the same on its side, without the trip through the host. So the sharer hears the Opus the room hears, drift between the capture clock and the output clock is handled by the existing `DriftController`, and nothing goes on the wire. No host version matters.

The prototype flipped `StreamKey::audible_to` so the host subscribed to its own live share. That proves the path. The product keeps `audible_to` as it is, since the router and the stage controls read it, and adds the monitor as a session-local stream.

The monitor sounds only while the share holds a seat. Off stage the player stays parked and the sharer hears the stage, as everyone does.

### How much

Each member's ears are a known time behind the sharer's send:

- For a host that shares: guest M hears at `heard_M`, the figure on M's row (the way out plus M's own delay).
- For a guest S that shares: guest M hears at `rtt_S / 2 + rtt_M / 2 + own_M`. The host has no row, so its ears are taken as `rtt_S / 2 + FLOOR_MS`.

The target is the **median** of those, over members who report an own delay. The sharer's buffer target for the monitor stream becomes `200 ms + extra`, where `extra = clamp(median - own natural delay, 0, 500) + nudge`, and never below 0.

- Median, not slowest: one friend on a relay or a stalled buffer must not drag the sharer away from the other four. With two friends it is their midpoint. With one it is that friend.
- The cap of 500 ms keeps a broken figure from parking the sharer seconds behind.
- Members that play nothing report no delay and do not count.
- The rule is a pure function in `mosh_core::latency`, tested with tables.

Measured with `hear.sh` (white noise, one recorder with a channel each for the player, the sharer's ears and the guest's ears, cross-correlated over seven 4 s windows):

| Run | Sharer's ears after the player | Guest's ears after the player | Guest minus sharer |
|---|---|---|---|
| Monitor on, no extra delay, guest held 120 ms | 283.8 ms | 393.8 ms | +110.1 ms |
| Monitor on, extra 119 ms from the rule (table 381 - own 262), guest held 120 ms | 403.8 ms | 393.1 ms | -10.7 ms |
| Rig skew: the same track from the queue, no hold | | | -11.3 ms |

So the rule landed 0.6 ms from the guest once the rig's constant skew between its two null sinks is taken off. Each window stayed within 1.5 ms of the median. This proves the arithmetic. It says nothing about real devices, which section 3 covers.

### Following changes without jumps

The table changes every 2 s and each figure wobbles by 10 to 20 ms. The monitor:

- recomputes on each table and ignores a change under 20 ms (`HOLD_MS`);
- moves the stream's buffer target, and lets the `DriftController` steer the fill there within its ±0.5 %, which is 5 ms per second and 8.6 cents of pitch, what drift control already does to every stream. A 100 ms change takes 20 s;
- starts at the target when the switch turns on, since nothing has been heard yet.

The prototype used `Session::set_hold`, which queues packets and would jump on a change. The product needs a per-stream target in the receive path instead. That is the one real piece of new audio code.

### What the sharer sees

- A switch on the share: **Hear it with the room**. Off by default. Under it: "You hear your music 320 ms late, in time with your friends."
- A slider, **Nudge**, -100 to +400 ms, default 0. "Later if your friends' singing still arrives late. Earlier if it arrives early."
- When it cannot work, the reason in place of the switch: a Discord screen share with audio is live; the player cannot be moved; macOS before 14.2; Windows until proven.
- The setting is per device, a new field in the settings file.

### Should every guest align too?

Guests could each add delay up to the slowest member, within a cap, so the whole room hears the music at one instant.

- Benefit: pairs of friends would hear each other's voices late by Discord's delay alone. Today they are off by Discord's delay plus the difference of their paths to the host, which between two direct guests is typically under 50 ms.
- Cost: everyone's music gets later, so a skip or a pause feels slower. The figure each guest reports would include the added delay, so the wire needs the natural figure beside it, and the host's own row, or the alignment feeds on itself. That is a wire change: `audiomosh/36`, the next free number on main and on the pinned issue today.
- Verdict: not now. Discord's 150 to 350 ms dwarfs a 50 ms path difference. The tables friends already see say whether their spread is ever large. Decide after the sharer's switch has been used.

The nudge, though, is worth offering to any listener, not only the sharer. It is the same per-stream target and costs nothing more.

## 3. Accuracy

### What AudioMosh measures, and how wrong each part is

| Part | Source | Typical error |
|---|---|---|
| The way out | Half the smoothed QUIC round trip, ack delay taken off | 5 to 15 ms on consumer paths that split 40/60; about 8 ms on LTE; more over a relay, and much more while an upload queue is full |
| Output latency, wired | cpal's `playback - callback`: ALSA's delay, WASAPI's queued frames plus `GetStreamLatency`, Core Audio's buffer plus device latency plus safety offset | 10 to 20 ms. WASAPI's term has been seen as 0 on Windows 10. Core Audio's leaves the stream latency out |
| Output latency, Bluetooth | The same call | Linux: the headset's report, else a codec constant (SBC 200 ms), so tens of ms. macOS: AirPods read a fixed 160 ms while measured latency ran 155 to 220 ms. Windows: no evidence it reports any, so 130 to 320 ms unseen |
| Buffer | The 200 ms target plus the smoothed fill error | 10 to 30 ms. Drift control steers the fill, not the delay, so packets that arrive late on average play that much later |
| The capture | The same for the monitor and the room | Cancels |

On wired audio the sharer's delay lands within about ±20 to 40 ms of the friends' ears. One Bluetooth headset on Windows or macOS can push that past 100 ms, in either direction, depending on whose head it is on.

### What AudioMosh cannot see

Discord's voice path: microphone capture, noise suppression, Opus, the trip through Discord's server, the listener's jitter buffer and output. The only measurement found is about 300 ms one way (2018, second hand). Comparable apps measured 130 to 200 ms. A defensible range is 150 to 350 ms on wired audio, more on Bluetooth, and it moves during a call as the jitter buffer adapts. No API tells another app.

### What a singer still hears

Take a guest whose row reads 280 ms and a Discord delay of 250 ms each way.

| | Sharer hears the friends' voices | Friends hear the sharer's voice |
|---|---|---|
| Today | 530 ms late | 30 ms early |
| Switch on, nudge 0 | 250 ms late | 250 ms late |
| Switch on, nudge +250 ms | in time, ±30 to 60 ms | 500 ms late |

The ±30 to 60 ms in the last row is the spread between friends' paths, the figure's own error and Discord's wander. It is at the edge of the 25 to 30 ms that ensemble studies find for playing together, and inside the 100 to 200 ms they find tolerable when one side leads and the other follows.

**The physical limit.** Sound that leaves one person reaches another a Discord delay later. So at most one listener can hear every voice in time with the music, and that listener's own voice is then the latest of all. "In time" can mean one of two things:

1. Everyone hears the music together, and every voice is late by Discord's delay. Nobody is the odd one out. This is the switch at nudge 0, and the default.
2. One person, the audience seat, hears the whole choir in time. This is the nudge. It suits the sharer who wants to listen to friends sing, not the sharer who wants to lead.

No setting makes two people hear each other in time.

### The slider and a clap test

- **The nudge slider: build it.** It is the only handle on Discord's delay and on silent Bluetooth, and it is the same buffer target the switch already moves. Friends clap on the beat, the sharer moves it until the claps land.
- **A tap or clap calibration: do not build it yet.** Tapping along measures the tapper, with a human error of 30 to 50 ms, and does not see Discord. Measuring the real loop means correlating a friend's microphone, as Discord plays it, against the music, which noise suppression is built to remove. The slider with the clap-by-ear instruction gets the same answer in ten seconds.

## 4. Today's workaround: the queue

A track in AudioMosh's queue is sent by its owner and heard by its owner through the room (`StreamKey::audible_to`). `queue.sh` played white noise from the queue and recorded both members' outputs on one clock:

| Owner of the track | Guest held | Guest's ears minus host's ears | Net of rig skew |
|---|---|---|---|
| Host | 0 ms | -11.3 ms | 0 |
| Host | 100 ms | +91.2 ms | +102.5 ms |
| Guest | 0 ms | -9.9 ms | about 0 |
| Guest | 100 ms | +89.5 ms | about +100 ms |

Confirmed: the owner of a queued track hears it with the room. Two members differ by the difference of their paths and devices and by nothing else. So friends who want to sing tonight can queue the songs, from files or links, instead of sharing a player. The queue does not cancel a slow member's network, and neither would the switch: each member still hears at their own figure.

## 5. The plan

Each PR is one kind of work and ends in a proof. Nothing after PR 1 starts until the coordinator replies.

| PR | What | Proof | Wire | Needs an ear |
|---|---|---|---|---|
| 1 | `docs(design)`: this doc | Prototype numbers above, adversarial review | none | no |
| 2 | `feat(audio)`: a per-stream buffer target the drift controller steers to | Core tests on simulated clocks: a 100 ms change arrives in 20 s with the ratio inside ±0.5 %. A tone through a target change has no discontinuity (the detector in this folder) | none | no |
| 3 | `feat(engine)`: the monitor stream and the delay rule, behind `mosh --hear-with-room[=<nudge>]` | Rule tests on tables. A verify journey on null sinks: sharer's and a held guest's ears within 20 ms, one correlation peak | none | no |
| 4 | `feat(capture)`: park and restore on Linux | `silence.sh` as an ignored live test on a null sink: speakers silent, capture level held, `kill -9` brings the player back, refusal while `discord_capture` nodes exist | none | Linux dev machine, real speakers |
| 5 | `feat(app)`: the switch, the figure, the nudge | Storybook stories, a verify journey, before and after shots | none | owner, with friends on Discord |
| 6 | `feat(capture)`: macOS, the tap muted for the share | Ignored live test with `MOSH_TEST_TONE=1`: tone at its level while muted, `kill -9` recovery | none | owner's Mac, AirPods once |
| 7 | `feat(capture)`: Windows, volume near zero with a journal | The existing ignored live test first. Then a live test at 0.002 | none | a friend's PC, before any code |
| 8 | Room-wide alignment, if the tables show a need | Decided later | `audiomosh/36` | yes |

PRs 2 to 5 give Linux sharers the feature. 6 and 7 wait on their owners' machines and can land in any order.

## The prototypes

Throwaway. The scripts in `docs/design/hear-with-room/` are what ran, kept so the numbers can be rerun. They expect a private PipeWire with null sinks `speakers` and `guest-ears` and an `env.sh` that points at it. `prototype.patch` is the three-line hack to `audible_to`, the CLI's hold and a print of the own delay. `rawcap.rs` is the capture dump. None of it is product code.

Sources for the facts others measured are in the PR's research comment.
