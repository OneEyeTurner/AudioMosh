# "Hear it with the room": cited facts

Labels: **[D]** documented (vendor doc, spec or the source code itself), **[M]** measured by others, **[R]** run by me in this container, **[I]** inferred.
"(snippet)" = I read only the search-engine extract, not the page. `cpal/` = `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/cpal-0.18.2/src/`. `noq-proto/` = the same folder's `noq-proto-1.6.0/src/`.
WebFetch answers through a small model, so web quotes are as it returned them. Recheck one before quoting it verbatim in public.

## Facts that change the design
1. Windows: a session **mute** is reported to capture as silence; a **tiny volume** is reported to survive with 0.00 dB error down to -80 dB in float32. One CI test claims the opposite (loopback before volume). It must be tested on a real PC (6a).
2. Windows and Linux both save an app's volume. A crash at -54 dB leaves the player at -54 dB on its next start (6a, 7). A journal and repair are needed.
3. cpal includes a device latency term on all three OSes, but only Linux has evidence of a Bluetooth figure from the headset or codec. macOS reports a figure that can be tens of ms off. Windows: no evidence it reports one. Offer a manual trim.
4. macOS `mutedWhenTapped` is the safe mode: capture continues while muted, and the mute needs an active reader. One project reports a crash that leaves the app silent until it restarts its audio (5).
5. Discord has one second-hand measurement, about 300 ms. That is about 10 times the 25-30 ms ensemble threshold, so mutual sync is impossible; one-way following (singers follow the music) is the workable mode (3, 4).

## 1. cpal 0.18.2 output latency
Version: `/home/user/AudioMosh/Cargo.lock`. The repo reads `playback - callback` at `crates/mosh-audio/src/playback.rs:227`. `cpal = "0.18"` with no features (`crates/mosh-audio/Cargo.toml:12`), so Linux uses the ALSA host (`cpal/platform/mod.rs:833-849`) [D].

| Host | What `playback - callback` is | Device latency? | file:line |
|---|---|---|---|
| ALSA | `snd_pcm_avail_delay` delay, in frames / rate | Yes, whatever the PCM reports as delay | `cpal/host/alsa/mod.rs:1126`, `:1232-1233` `let playback = callback_instant + delay_duration;` |
| WASAPI | (frames written - `IAudioClock` position) + `GetStreamLatency` | Only what those two calls report | `cpal/host/wasapi/stream.rs:972-983` `callback + (buffered + stream.stream_latency)`; `GetStreamLatency` read once at `cpal/host/wasapi/device.rs:1017-1022` |
| CoreAudio | device buffer frames + `kAudioDevicePropertyLatency` + `kAudioDevicePropertySafetyOffset` | Yes, both. **Not** `kAudioStreamPropertyLatency` (no match in the crate) | `cpal/host/coreaudio/macos/device.rs:913-921`, `:1043-1051`, `:1066-1073` |

All [D] (source). Notes:
- CoreAudio: the value is a static sum, cached. It is refreshed when a *default-output* stream is rerouted (`cpal/host/coreaudio/macos/mod.rs:319-336`, `device.rs:939-945`) [D]. A latency the device changes mid-stream is not picked up [I].
- CoreAudio: Firefox's cubeb adds the stream latency too, `return dev + stream` (`audiounit_get_device_presentation_latency`, https://raw.githubusercontent.com/mozilla/cubeb/master/src/cubeb_audiounit.cpp, L3282-3305) [D]. So cpal can under-report by that term [I].
- CoreAudio: cubeb treats `mHostTime` as the *output* time (same file, L617-618), while cpal calls it `callback`. Use cpal's difference, not its absolute `playback` instant [I].
- WASAPI: `GetStreamLatency` "retrieves the maximum latency for the current stream. The value will not change for the lifetime of the IAudioClient object" https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclient-getstreamlatency [D]. Cubeb notes: "This happens on windows 10: no error, but always 0 for latency." https://raw.githubusercontent.com/mozilla/cubeb/master/src/cubeb_wasapi.cpp L3271 [M].
- WASAPI: `IAudioClock::GetPosition` is documented as "the sample that is currently playing through the speakers" https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudioclock-getposition [D]. If a driver honours that, adding `GetStreamLatency` counts some latency twice [I].
- All three hosts clamp `playback` so it never steps back (`cpal/host/mod.rs:286-298`; used at `alsa/mod.rs:296`, `wasapi/device.rs:151`, `coreaudio/macos/device.rs:835`) [D]. After a drop in latency the figure reads high for about the size of the drop [I].

**Bluetooth included?**
- ALSA through PipeWire: **yes**. `snd_pcm_pipewire_delay` returns `pw->delay + pw->transfered` (less time elapsed) + avail, and `pw->delay` comes from `pw_time.delay` (`pipewire-alsa/alsa-plugins/pcm_pipewire.c` L198-229, L400-428). `pw_time.delay` "includes the delay caused by filters in the graph as well as delays caused by the hardware" (`src/pipewire/stream.h` L247-250). The A2DP sink puts the transport delay in the graph clock (`spa/plugins/bluez5/media-sink.c` L1116-1131). All at https://gitlab.freedesktop.org/pipewire/pipewire/-/tree/1.0.5 [D]. The chain end to end was not tested with a headset.
- CoreAudio: partly. See section 2.
- WASAPI: **not found** in Microsoft's docs. See section 2.

## 2. Bluetooth headphone latency
Each figure is the full chain of its test (touch input, OS, codec, radio, headset), not the codec alone. Do not compare across tests.

| Codec / device | Figure | Source |
|---|---|---|
| SBC, aptX, LDAC, AAC; mean of 4 Android phones, WALT rig, 100 tests each | 308, 316, 324, 369 ms | https://www.soundguys.com/android-bluetooth-latency-22732/ [M] |
| SBC 173, aptX 166, aptX LL 34, wired 7 ms (Plantronics BackBeat Pro 2) | | https://www.rtings.com/headphones/learn/sbc-aptx-which-bluetooth-codec-is-the-best [M] (snippet; page is behind a login) |
| AirPods 1 / 2 / Pro (AAC), iOS tap to sound | 274 / 178 / 144 ms | https://www.macrumors.com/2019/12/23/airpods-pro-bluetooth-latency/ [M] |
| AirPods Pro 1 / Pro 2, iPad Pro; iPad speaker baseline 83 | 167 / 126 ms | https://9to5mac.com/2022/11/15/airpods-pro-2-latency-test/ [M] |
| AirPods 2, iPhone 12 mini: starts 215-220, falls to 155-160 over 20-30 min; API says 160 | | https://developer.apple.com/forums/thread/679274 [M] |

Working range: 130-320 ms for ordinary Bluetooth, about 35-40 ms for low-latency codecs [I].

**Is it reported to apps?**
- **PipeWire: yes.** It uses the headset's own delay report plus transport latency. With no report it uses constants: SBC 200, AAC 200, aptX 150, LDAC 175, aptX LL / FastStream / LC3 40, other 150 ms. `spa_bt_transport_get_delay_nsec`, https://gitlab.freedesktop.org/pipewire/pipewire/-/blob/1.0.5/spa/plugins/bluez5/bluez5-dbus.c L3128-3169 [D]. Users can correct it with `latencyOffsetNsec` (`media-sink.c` L220, L378) [D].
- **macOS: a fixed-looking number.** On macOS 15.0 a developer finds `kAudioDevicePropertyLatency` "seems to always report 160ms for AirPods" https://developer.apple.com/forums/thread/764070 [M] (snippet; page gave HTTP 429). On iOS, measured latency moved by 60 ms while the API stayed at 160 (table above), and another developer finds the value "much smaller than the real" one https://developer.apple.com/forums/thread/126277 [M]. So expect errors of tens of ms [I].
- **Windows: no reliable statement found.** One user says Windows "does not seem to implement this sort of Bluetooth latency compensation" https://learn.microsoft.com/en-us/answers/a/6803799 [M, anecdotal]. Whether the A2DP driver feeds delay reports into `GetPosition` or `GetStreamLatency`: **not found**.

## 3. Discord mouth-to-ear
- Only measurement found: Skype, **Discord** and Hangouts "achieved delays on the order of 300 ms", one way. Beifuß & Wolfinger, ICUMT 2018 (GPS-clocked DAViDE rig), as reported by Tsioutas & Xylomenos 2022, section II, https://mm.aueb.gr/publications/7c4be7d2-6799-47d6-8a9e-3a9c923b1b30.pdf [M, second-hand; original not read, 2018 clients].
- Peers, same paper, Table II, two-way over WAN: Jitsi 259, Teams 363, Zoom 400 ms. Halved: 130, 182, 200 ms one way [M]. Echo cancellation was off or defeated.
- Dannenberg: Zoom about 170 ms one way, Jitsi 330 https://www.cs.cmu.edu/~rbd/blog/latency-blog22sep2020.html [M] (snippet).
- Blog figures of 50-100 ms for Discord (tech-insider.org, virola.io) give no mouth-to-ear method. Do not use them.

Parts:
- Frame: Discord asks bots for 48 kHz stereo Opus and five silence frames at a break https://docs.discord.com/developers/topics/voice-connections.md [D]. Libraries use 20 ms frames (https://gist.github.com/darichey/2187330edc19bccbdc39a271921c4b95 [D, third-party, snippet]). Desktop client frame size: **not found**.
- Jitter buffer: Discord's client is built on WebRTC's native library and its own C++ SFU https://discord.com/blog/how-discord-handles-two-and-half-million-concurrent-voice-users-using-webrtc [D]. Stock WebRTC NetEq starts at 80 ms (`kStartDelayMs = 80`, delay_manager.cc:27) and then targets the 0.95 quantile of arrival delay (delay_manager.h:33) https://chromium.googlesource.com/external/webrtc/+/master/modules/audio_coding/neteq/ [D]. Discord's own settings or a stated buffer size: **not found**.
- Krisp: 15 ms algorithmic latency for its SDK models https://krisp.ai/blog/small-voice-isolation-model/ [D, vendor, snippet]. The figure inside Discord: **not found**.
- Discord's "ping" is not mouth-to-ear. Third-party guides call it the round trip to the voice server (snippet).

**Defensible range: 150-350 ms one way on wired audio; plan on 250 ± 100 [I].** It depends on both clients' distance to the voice region, jitter and loss (the buffer grows), noise suppression, OS audio buffers, and Bluetooth. A Bluetooth listener adds the section 2 figures, and a Bluetooth mic adds more. Nothing exposes this delay to another app that I found, so the feature needs a manual trim or a clap test.

## 4. Musical tolerance
- Chafe & Gurevich 2004, clapping duos, one-way delay: best at 11.5 ms; at 14 ms and above 85% slowed down https://ccrma.stanford.edu/~cc/vox/aesFinal.pdf [M].
- Ensemble Performance Threshold "generally estimated in the range of 25-30 ms" one way. Cairns et al. 2021, on **vocal duets**, which themselves held up at 22.8 and 29.7 ms and suffered at 33.3 ms and more https://eprints.whiterose.ac.uk/181865/1/JAES_D_21_00029_LR.pdf [M].
- Rottondi, Chafe, Allocchio, Sarti 2016 (review) https://iris.polito.it/bitstream/11583/2723336/1/nmp.pdf [M]: threshold 20-30 ms; quality falls from 20-25 to 50-60 ms; above 60 ms "heavily impaired". Asynchrony of 30-50 ms is "largely tolerated" in normal playing.
- **Same review, leader-follower mode:** one player sets the time and ignores the other, who follows "without significant inconvenience"; delay is then tolerated up to about 100-200 ms. This is the closest match to friends singing to a shared track.
- Carôt et al. 2009, drums and bass: limits from 0 to 65 ms by player, with no common value. Tsioutas & Xylomenos 2022: most players kept a stable tempo up to 40 ms one way, not at 60. Both in https://pmc.ncbi.nlm.nih.gov/articles/PMC9791973 [M].
- Jamulus FAQ: keep everyone's overall delay under "about 30-50 ms" https://jamulus.io/wiki/FAQ [D]. A JackTrip document with a threshold: **not found**.
- Tolerance for singing to a delayed backing track (karaoke): **not found**.

Consequence [I]: align *what each person hears* of music and voices to within about 30 ms (good) or 50 ms (loose). The absolute delay of the whole room does not matter to followers. With n singers the voice delays differ per pair, so one music delay can only fit their average.

## 5. macOS `CATapMuteBehavior`
Documented, https://developer.apple.com/documentation/coreaudio/catapmutebehavior.md [D]:
- `unmuted` (default): "Audio is captured by the tap and also sent to the audio hardware".
- `muted`: "Audio is captured by the tap but no audio is sent from the process to the audio hardware".
- `mutedWhenTapped`: sent to the hardware "until the tap is read by another audio client. For the duration of the read activity on the tap no audio is sent to the audio hardware."

**Does the tap still deliver audio while muted?** Yes by all three texts [D]. Shipping per-app volume tools rely on it: https://github.com/oguzzkk/ShutUpTheMac, https://github.com/electrovir/mac-sound-mixer [M].

Timing: `mutedWhenTapped` stays audible through tap, aggregate and IOProc creation and goes silent at `AudioDeviceStart`; `muted` mutes as long as the tap exists, read or not https://github.com/sbetko/catap/blob/main/docs/mute-behavior.md [M]. ShutUpTheMac disagrees: "`CATapMuted` does not mute on its own" [M].

**If the tapping process crashes:** Apple says nothing (**not found**).
- Usual claim: a private tap dies with its process and sound returns (pier-dock PR 59, boss-audio #1). Their authors had not tested it.
- Contrary report: Core Audio removes the dead process's taps, but if it died while a tap's audio was running, "the tapped app stays silent until it restarts its own audio". That project adds a signal handler that stops the audio first https://github.com/electrovir/mac-sound-mixer [M, one project].
- This matters for the stage hand-off's mute too. `docs/design/stage-handoff.md:198` already lists `kill -9` as untested.
- **Can the tap or its device outlive the process?** The aggregate device: no. `AudioHardware.h` (14.5 SDK) on `kAudioAggregateDeviceIsPrivateKey`: "private to the process that created it. Note that a private AudioAggregateDevice is not persistent across launches of the process that created it" https://github.com/alexey-lysiuk/macos-sdk [D]. The tap: a private one is "only visible inside the process that created the tap" https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps [D]. How long it lives is **not found**. If one did outlive its process, the next process might not see it to destroy it [I].
- **Can a program see that the speakers went quiet?** Not found. `kAudioHardwarePropertyProcessIsAudible` and `kAudioDevicePropertyProcessMute` did not follow a tap's mute in one project's tests (the `catap` page above) [M].
- Availability, from the same Apple pages: `AudioHardwareCreateProcessTap`, `AudioHardwareDestroyProcessTap` and `NSAudioCaptureUsageDescription` are macOS 14.2, `CATapMuteBehavior` 13.0, `CATapDescription` 12.0 [D]. So 14.2 decides https://developer.apple.com/documentation/coreaudio/audiohardwarecreateprocesstap(_:_:) https://developer.apple.com/documentation/coreaudio/catapmutebehavior.

**The documented way to mute, and what the CI runner did (2027-01-02)**
- **Apple's sample mutes at creation.** It sets `description.muteBehavior` and then calls `AudioHardwareCreateProcessTap` https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps [D]. So do AudioCap (`ProcessTap.swift`), SoundPusher (`AudioTap.mm`), mac-sound-mixer (`TapEngine.swift`) and Chromium (`catap_audio_input_stream.mm`): https://github.com/insidegui/AudioCap https://github.com/q-p/SoundPusher https://github.com/electrovir/mac-sound-mixer https://chromium.googlesource.com/chromium/src/+/main/media/audio/mac/catap_audio_input_stream.mm [D, source].
- **Changing a live tap is documented too.** `AudioHardware.h` (14.5 SDK) on `kAudioTapPropertyDescription`: "This property can be used to modify and set the description of an existing tap." https://github.com/alexey-lysiuk/macos-sdk/blob/main/MacOSX14.5.sdk/System/Library/Frameworks/CoreAudio.framework/Versions/A/Headers/AudioHardware.h [D]. mac-sound-mixer, StableBar and Chromium change the process list of a live tap so [D, source]. Of the projects read, only catap changes the *mute* so: `set_mute_behavior`, with a test on an idle tap that excludes nothing, as ours did https://github.com/sbetko/catap/blob/main/tests/test_integration.py [D, source].
- **That change needs the audio capture permission.** catap's changelog: settable, "requires System Audio Recording permission" https://github.com/sbetko/catap/blob/main/CHANGELOG.md [M]. Apple's pages do not say it.
- **268451843 is 0x10004003, `MACH_RCV_TIMED_OUT`** (not 0x10003003): `osfmk/mach/message.h` https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/message.h [D]. The reply of Core Audio's server never came. `'who?'` is `kAudioHardwareUnknownPropertyError`, from `AudioHardwareBase.h` in the SDK above [D].
- **An open permission question blocks Core Audio.** Chromium: if nobody answers the dialog, `AudioDeviceCreateIOProcID` "will time out in 60 seconds. When this happens all interactions with CoreAudio will fail until the audio process is restarted" (the file above) [M]. Smalt's CI runs its unanswered tap last, because it "holds CoreAudio on the device for minutes" https://github.com/Auties00/Smalt/blob/master/.github/workflows/capture.yml [M].
- **Our runner** (macos-26-arm64, image 20261215.0569.1, run 53303902560): creating and reading the tap worked. The switch to muted returned 268451843 after more than 60 s. Two other processes, one that only listed apps and one that only built a tap, got no answer from 13:35:46 until nextest killed them 120 s later. Nobody looked at whether Core Audio recovered after that [R]. The image allows its processes the microphone and not audio capture https://github.com/actions/runner-images/blob/main/images/macos/scripts/build/configure-tccdb-macos.sh [D].
- So the likely cause is the permission, which nobody could answer, and not the mute itself [I]. Not proven: nobody has run the switch on a runner with the permission.
- **Other reports of a stuck `coreaudiod`.** screenpipe left a tap behind: "unresponsive to every client", and `sudo killall coreaudiod` brought the sound back (macOS 26.5.1) https://github.com/screenpipe/screenpipe/issues/3942 [M]. YunAudio: a reboot in the first report, a restart of coreaudiod "every time" later, and in one case no recovery after eight minutes with the app closed https://github.com/YuhuanStudio/YunAudio/issues/9 [M].
- **Recovery.** Microsoft's Teams page gives `sudo killall coreaudiod` to administrators and a restart of the Mac to everyone else https://learn.microsoft.com/en-us/troubleshoot/microsoftteams/teams-on-mac/teams-audio-issue-mac [D, vendor]. No Apple page with the command: **not found**. mac-sound-mixer's source: after such a restart "every tap and aggregate is already gone" [M].
- **Taps on GitHub's Macs: mixed.** audio-router: no tap's IO proc ever started, with or without a written permission, while a plain IO proc ran on the "Null Audio Device" https://github.com/ostendorf-cloud/audio-router/pull/93 [M]. Smalt and quell run tap tests there, with BlackHole as the output and the permission written into the runner's database https://github.com/amantu-qbit/quell/blob/main/.github/workflows/sound.yml [D, source; results not seen].

Known bugs and traps:
- The tap can switch to all-zero samples in long sessions while the IOProc keeps firing. Only destroying tap *and* aggregate fixes it. macOS 26.5 beta, no Apple reply https://developer.apple.com/forums/thread/825780 [M].
- Without the audio-capture permission a tap "returns silence while still muting the app" (mac-sound-mixer README) [M]. Confirm non-zero samples before muting [I].
- Rebuilding a tap lets the app through at full volume for a moment; changing a live tap's processes in place showed no gap over 25 ms https://github.com/stablebox/StableBar/issues/897 [M].
- Tapped audio came 300-400 ms late with AirPods as the system device. Apple staff: expected if the Bluetooth device is in the same aggregate as the tap https://developer.apple.com/forums/thread/770218 [M + D]. Keep the output device out of the tap's aggregate [I].

## 6. Windows
**(a) Process loopback against session volume and mute.** Microsoft documents neither; the struct page and sample are silent: https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ns-audioclientactivationparams-audioclient_process_loopback_params , https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/ .

*After* session volume (most evidence):
- Direct probe, Windows 11 build 26300, float32, its own session at 1.0 / 0.1 / 0.01 / 0.001 / 0.0001: captured at -60 / -80 / -100 / -120 / -140 dBFS, "0.00 dB" error after the inverse gain. `SetMute(TRUE)`: silence. Not tested on other apps' sessions https://github.com/anomalyco/hex/issues/4669 [M].
- OBS plugin win-capture-audio: app volume changes the capture; its author calls it "expected thanks to the nature of the API" https://github.com/bozbez/win-capture-audio/issues/23 and /117 [M].

*Before* session volume (one claim):
- Session volume set to 0, loopback still has the tone (RMS > 0.05). GitHub runner, Windows Server 2025 build 26100, VB-Cable, no real device https://github.com/a1lezakty/peresmeshnik/pull/12 [M].

The repo takes the "after" side and says it is unproven on hardware (`ARCHITECTURE.md:377`; ignored live test `undoes_the_session_volume_and_a_mute_stays_silent`). That test settles this design too.

Endpoint (master) mute does not touch process loopback: -0.09 dB https://github.com/Osasuwu/music-intel-mcp/issues/275 [M]. It would silence Discord and our own playback as well, so it is no use here [I].

7.1 trap: a stereo process-loopback request on an 8-channel endpoint came out about 11.5 dB low https://github.com/Osasuwu/music-intel-mcp/issues/298 [M].

Persistence: "By default, the volume and mute settings for a rendering session are persistent across system restarts" https://learn.microsoft.com/en-us/windows/win32/coreaudio/audio-sessions [D].

**(b) Route one app to another endpoint.** No supported API found. The Settings Volume mixer does it for the user.
- Undocumented: `IAudioPolicyConfigFactory::SetPersistedDefaultAudioEndpoint(pid, flow, role, deviceId)`. EarTrumpet keeps two IIDs: `ab3d4648-e242-459f-b02f-541c70306324` from 21H2, `2a59116d-6c4f-45e0-a74f-707e3fef9258` before https://github.com/File-New-Project/EarTrumpet/tree/master/EarTrumpet/Interop/MMDeviceAPI [D, source].
- Stability: it broke once, at dev build 21382: "IAudioPolicyConfigFactory was changed" https://github.com/File-New-Project/EarTrumpet/issues/835 [M]; SoundDeck broke on Windows 11 in the same way https://github.com/GeekyEggo/SoundDeck/issues/52 [M]. EarTrumpet's master still has a single post-21H2 variant [D], so no second change up to now [I]. A report of a break in 24H2 or 25H2: **not found**.
- It accepts only PIDs that own an audio session (else `E_INVALIDARG`), and the setting persists (music-intel-mcp #275) [M].
- Does it move a *playing* stream? Mixed. One guide says sound "switches to the new device immediately" https://geekrewind.com/how-to-adjust-individual-app-volume-in-windows-11-volume-mixer/ ; another says to close and reopen the app https://techdows.com/adjust-volume-for-individual-programs-in-windows-1110.html [M, weak]. During the 21382 breakage the old stream stayed put and an idle clone appeared (#835). SoundDeck users report Chrome not switching (#52). Apps that open a fixed device do not take part in automatic stream routing https://learn.microsoft.com/en-us/windows/win32/coreaudio/automatic-stream-routing [I from D]. Treat as app-dependent.

**(c) Built-in null endpoint.** **Not found.** Microsoft's virtual device is a sample WDM driver that will not install without a signature or kernel debugger https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/sysvad-virtual-audio-device-driver-sample [D]. So routing to silence needs a third-party driver, or an unused real output such as an idle HDMI monitor [I].

**(d) Precision at -54 dB, then x500.**
- The engine uses "floating-point samples ... for its internal processing", and converts to integer before the *device* https://learn.microsoft.com/en-us/windows/win32/coreaudio/device-formats [D].
- Float32 keeps 24 significant bits at any scale, so a x0.002 then x500 round trip costs rounding error only, near -144 dB relative [I]. The probe in (a) agrees, 26 dB deeper than needed [M].
- Ask for float32 in `Initialize`. An int16 capture at -54 dB keeps about 7 of 16 bits [I]. The repo already asks for `WAVE_FORMAT_IEEE_FLOAT` (`crates/mosh-audio/src/capture/windows.rs:663-671`).
- Dither or int16 on the loopback path: **no evidence found**. One uploaded document says the mixer dithers (scribd.com/document/468878152, snippet), with no proof and not about process loopback.
- x0.002 is above the repo's floor: `FLOOR = 0.001`, -60 dB (`crates/mosh-audio/src/capture/gain.rs:14`) [D].
- At -54 dB loud music may still be faintly heard in a quiet room [I].

## 7. PipeWire 1.0.5 / WirePlumber 0.4.17
Source: `/usr/share/wireplumber/` on this machine, the Ubuntu packages. I also ran it: private PipeWire, WirePlumber and pipewire-pulse, null sinks `real` (default) and `parked`, `paplay` as the player. Script `/tmp/claude-0/s/575812583169/scratchpad/pwtest.sh`, output `t1.log` beside it. The Bluetooth monitors were switched off (no logind here).

**How a move is done**
- Set `target.object` (the sink's `object.serial`, or a name) or the older `target.node` (the sink's node id) on the stream's node id in the `default` metadata. `target.object` wins (`scripts/policy-node.lua:321-335`) [D]. The policy needs `["move"] = true`, the default (`policy.lua.d/10-default-policy.lua:7`) [D].
- `pactl move-sink-input` wrote **both** keys: `target.node=46`, `target.object=52` [R].
- A stream with `node.dont-reconnect` is not moved (`policy-node.lua:691`, `:748-751`) [D].

**What is saved**
- Target and props are restored by default (`main.lua.d/40-stream-defaults.lua:6,9`) [D], and in 0.5 too (`stream.restore-props`, `stream.restore-target`) https://pipewire.pages.freedesktop.org/wireplumber/daemon/configuration/settings.html [D].
- The key is the first of `media.role`, `application.id`, `application.name`, `media.name`, `node.name` (`scripts/restore-stream.lua:107-126`); saved about 1 s after the change (`:94-105`) [D].
- After a move plus volume 0.002 the state file held `...FakePlayer:target=parked` and `...channelVolumes=0.00199998...` [R].
- **Player restarted: it came back on the parked sink at -53.98 dB** [R].
- So both tricks survive a crash. The tiny volume is the worse one: the player stays near-silent on the real output until someone raises it.

**Target sink disappears while playing**
- The link is removed and a rescan runs (`policy-node.lua:828-855`). With no valid target and no `dont-reconnect`, it falls back to the default sink (`:717-720`) [D]. Run: the stream moved from `parked` to `real` by itself and kept playing, still at -53.98 dB [R].
- The saved `target=parked` is **not** cleared. Player restarted with the sink gone: default sink (`restoreTarget` finds no node, `restore-stream.lua:204-214`) [D, R].
- A new sink with the same name does not pull in a stream already playing, but a player started after it goes **to the parked sink** [R].
- 0.5 documents the same fallback unless `node.dont-fallback` is set https://pipewire.pages.freedesktop.org/wireplumber/policies/linking.html [D].

Consequence [I]: on Linux, parking on a null sink that AudioMosh owns repairs itself after a crash, if (1) the sink does not linger, (2) the player's volume is left alone, and (3) the sink name is new each run, so a stale saved target never matches. I tested sink removal by unloading the module, not by killing its owner. A user's `state.restore-target = false` rule also stops the save (`restore-stream.lua:143-145`), but needs a config file.

## 8. iroh 1.6.0 / noq-proto 1.6.0 (the repo uses noq, not quinn) and path asymmetry
- **Smoothed: yes.** `RttEstimator::get()` returns `self.smoothed.unwrap_or(self.latest)`; update is `(7 * smoothed + adjusted_rtt) / 8` (`noq-proto/connection/paths.rs:774-863`, update at `:839`). iroh's path `rtt()` returns `self.stats().rtt` (`iroh-1.6.0/src/socket/remote_map/remote_state/path_watcher.rs:494-496`) [D]. The repo reads that (`crates/mosh-engine/src/host.rs:681`).
- **Ack delay subtracted: yes, guarded.** Only if the result is not below `min_rtt`, capped at the peer's `max_ack_delay`, and never for the first sample (`noq-proto/connection/mod.rs:3061-3078`, `paths.rs:839-858`) [D]. It follows RFC 9002 section 5.3 https://www.rfc-editor.org/rfc/rfc9002.html [D].
- So the RTT is network plus stack time, averaged over about 8 samples. It carries no direction [D].
- **Asymmetry, commercial paths:** forward share of RTT runs from under 0.4 to over 0.6; the paper's example is 60 ms out and 90 ms back at 150 ms RTT. University paths are near 0.5. Pathak et al., PAM 2008, 25 commercial and 180 academic PlanetLab nodes https://web.eecs.umich.edu/~zmao/Papers/pam08_owd.pdf [M].
- **Asymmetry, LTE:** median 24 ms up, 8 ms down; by traffic type about 30 up and 10-15 down. Laner et al. 2012 https://hal.science/hal-00766565/document [M].
- RTT/2 error: at a 0.4/0.6 split it is 10% of RTT, so 5 ms at 50 ms RTT and 15 ms at 150 ms. For the LTE medians it is 8 ms [I]. Small beside the Bluetooth and Discord unknowns.
- A figure for home cable, DSL or fibre up against down: **not found**. Upload queues (bufferbloat) can add far more for a while [I].

## Open tests, in order of value
1. Windows PC: the repo's ignored live test, then another app at 0.002 with x500 (6a, 6d).
2. Mac: `kill -9` during a muted share; does the player come back by itself (5)?
3. Bluetooth headset on each OS: `playback - callback` against a microphone recording (1, 2).
4. Discord mouth-to-ear today: one click, two machines, one recorder (3).
