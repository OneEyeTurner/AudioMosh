# Stage hand-off: silence the shared app while someone else is on stage

Status: built on Linux, Windows and macOS 14.2+. Linux runs against fakes and a private D-Bus daemon. Windows and macOS have ignored live tests that a tester runs on a real machine (see the end).

## The problem

A member shares an app, for example Spotify, and their music holds the stage. Then someone else takes the stage. The first member now hears two things on their own speakers: Spotify, still playing locally, and the new stage, which AudioMosh plays to them. The two clash.

The owner asked for a hot swap:

- While a member is off the stage, AudioMosh silences only the app that member shares.
- When the member is back on, AudioMosh brings the app back.
- When the member's share is picked for the stage, AudioMosh plays its paused player, whoever paused it, so the room hears music at once. The owner asked for this on 2026-12-08: "When you have your music paused and then you're selected it doesn't restart the music. That's a bug and needs fixed."
- The member is told this happens and can turn it off.

Pausing beats muting: a muted song runs on in silence and loses its place. So, per share: pause the player where the OS and the app allow it, else mute only that app, else do nothing. Queued tracks are out of scope: AudioMosh decodes them itself and plays them only while they hold the stage.

No wire change. The feature is local to each client and reads only the room state it already gets.

## What the user sees

- The share sheet asks, for an app share and for "Everything": **When someone else takes the stage**: *Pause my player*, *Mute this app* or *Do nothing*. The default is *Pause* where this OS can pause, else *Mute*, else *Do nothing*. Choices the OS cannot do are disabled, with a reason. Input devices and the test tone have nothing to silence and show no choice.
- Each live share in "Your audio" keeps the setting, so it can change while sharing. *Do nothing* undoes what is held at once.
- While something is held, the share shows a note: "Spotify paused while Ada is on stage", or "muted".
- The first time the feature acts, "Your audio" explains it once: what was paused, when it comes back, and where to turn it off. It remembers that it explained.
- *Pause* falls back to a mute when no player of the app can be paused. The note says which happened.
- An off-stage pause or mute also silences the share for anyone who listens to it off the stage. Since Multi (#151) the app always plays the stage, so only a `mosh` command-line listener with `--listen solo:<member>:<source>` or `--listen mix` can hear that silence. The share sheet does not mention it.

## When: the stage, seen from one share

A client learns where the stage is from each `RoomState` snapshot, through `Room::state()`. A share is the stream `StreamKey { member: me, source }`. Its view of the stage is `mosh_core::handoff::Stage::of(state.stage, share)`:

| `state.stage` | Stage | Why |
|---|---|---|
| this share | `Mine` | The room hears it. |
| another member's stream | `Other` | AudioMosh plays it to me, so it clashes. |
| my own queued track (`SourceId::QUEUE`) | `Other` | AudioMosh plays my queue back to me (`StreamKey::audible_to`), so it clashes too. |
| another of my live shares | `Empty` | AudioMosh never plays my live sources to me. Nothing clashes. |
| none | `Empty` | Nothing plays. |

The app is silenced while the stage is `Other`, and comes back when it is `Mine` or `Empty`. Every way the stage moves arrives as a snapshot, so the rule covers every mode:

- **Open.** `TakeStage` from anyone. The reducer also moves an empty or stale stage to the lowest published stream, so a member who shares into an empty room is on stage at once, and one who shares while someone else is on is silenced.
- **Elected.** A vote can move the stage on every change. The debounce below absorbs a tie that flips.
- **Round robin.** The stage moves when a turn ends: after its songs with song slots, after its time with time slots (`docs/design/round-robin-turns.md`). Each member's player pauses for the others' turns and resumes, in place, for its own. When a live share's song ends and the turn passes on, the pause comes at the player's own change of song, before the stage has left (Between two songs, below). Without that signal the pause comes as soon as the stage leaves. The stage does not flip back when a turn ends, so there is no debounce to wait for.
- **Queue.** The stage follows the head's queue source. Between two tracks, or while the next owner publishes its queue source, the stage is empty for a moment. A live share on stage keeps it until the first queued track publishes, so it goes straight from `Mine` to `Other`. When the queue runs out, the share the queue took the stage from gets it back (`Mine`): a pause the hand-off holds resumes, and a player the user paused plays, since the return is a pick. With no such share, the lowest live share gets the stage. Other shares stay `Other`. A share never gets the stage back between two tracks, so the gap cannot resume its player for a moment (`crates/mosh-core/tests/queue_handoff.rs`).
- **Mode changes, leaves and kicks** recompute the stage in `repair`, and arrive as one more snapshot.
- **The host leaving** ends the room (there is no host hand-off yet). A room that ends restores every share, as below.

The listen mode does not matter: the stage decides, not what this member chose to hear. A member who solos a third friend, or turns the stage down to nothing, still has their app silenced while someone else is on stage. That keeps one rule for the whole room. A member who wants their own music under the stage picks *Do nothing*.

**Debounce.** Snapshots can flip the stage quickly (two friends grabbing it, a tied vote). The state machine acts only on a stage that holds still:

| Constant | Value | Rule |
|---|---|---|
| `SILENCE_AFTER_MS` | 1000 | Outside round robin, the stage must be `Other` this long before the app is silenced. In a room that takes turns the wait is 0. |
| `RESTORE_ON_STAGE_MS` | 250 | The stage must be `Mine` this long before the app comes back. The room hears the share from the moment it takes the stage, so this stays short. |
| `RESTORE_EMPTY_MS` | 3000 | An `Empty` stage brings the app back only after this long, so a gap between queued tracks does not resume a player for a second. |
| `CHECK_EVERY_MS` | 2000 | While something is held, check that it still is. |
| `RETRY_MS` | 2000 | A failed resume or unmute is tried again after this long. |
| `RESUME_TRIES` | 3 | A resume gets this many tries. An unmute gets as many as it takes. |
| `PICK_MS` | 1000 | A move onto the stage is a pick only after the share was off the stage this long, and it plays the share's paused player only once the share has held the stage this long. |
| `TAIL_MS` | 150 | A pause between two songs comes this long after the player names its next song, so the last of the old song has left the player. |
| `BOUNDARY_HOLD_MS` | 5000 | A pause between two songs, made while the share still holds the stage, is undone when the stage has not left the share this long after it. |

A stage that flips every half second never touches the player (`a_stage_that_flips_every_half_second_never_touches_the_player`), and a share back on stage after a blip plays nothing (`a_share_back_on_stage_after_a_blip_plays_nothing`).

## The decision logic: `mosh_core::handoff`

One `Handoff` per share. It follows the `mosh-core` rules: no I/O, no clocks, time is `now_ms`. Inputs: `stage(Stage, now)`, `turns(bool)`, `set_policy(Policy)`, `end()`, `song_changed(passes, now)`, and `outcome(Outcome, now)` for each action it asked for. `next(now)` returns `Act(Action)`, `Wait(until_ms)`, `Idle` or `Finished`. Actions are `Pause`, `Mute`, `Resume`, `Unmute`, `Check`, `Play` and `PauseAtStart`. One action runs at a time.

Rules, each with a unit test:

- **Silence once per off-stage period.** In a period the machine tries once: `Pause` if the policy is *Pause* and the OS can pause, else `Mute` if allowed. It does so once the stage has been `Other` for 1 s, or at once in a room that takes turns (`turns(bool)`, which the engine sets from `RoomState::turns` with every snapshot). A new period starts when the stage becomes `Other` after the share was heard for 250 ms or the stage stayed empty for 3 s, the moments a held pause would have come back. A stage that moves from one other member to another, or leaves for a shorter gap, such as the one between two queued tracks, stays in the same period.
- **Pause, then mute.** A pause that fails (no player of the app, or one that cannot pause) falls back to a mute when the policy is *Pause* and the OS can mute. A pause that finds the app's player not playing does nothing and holds nothing: the app is silent already.
- **Undo only what is held.** `Resume` follows only a pause that succeeded, `Unmute` only a mute. The platform also checks, before it resumes, that the player is still paused and is still the same process.
- **Picked, play.** When the share is picked under *Pause*, on a system that can pause, `Play` plays the share's paused players, whoever paused them, unless one of them plays already. A pick is a move onto the stage after the share was off it for 1 s, and `Play` runs once the share has held the stage for 1 s. A pick that loses the stage before it plays, within its time, keeps when the share left, so a flip that ends back on the share still plays. A restore, or a pause or mute still running, that holds the play up for more than one retry (2 s) past its time drops it. The stage a share starts on is not a pick: the first snapshot has no move in it. `Play` runs once per pick and holds nothing, so a pause the user presses while on stage stays until the share is picked again. A resume that played what the share paused, or gave up after three tries, takes the place of the play. One that found nothing left to resume, because the user took the player over, lets it run. A new setting or the end drops a play not yet run, and so does a Play/Pause the room presses (`ARCHITECTURE.md`, Room control): the room's word stands. A failed play is not tried again.
- **Between two songs.** `song_changed(passes, now)` says that the share's player moved to its next song, and whether the end of the song it played passes the stage on. When it does, under *Pause*, on a system that can pause, with nothing held and the share on stage, `PauseAtStart` runs 150 ms later, or as soon as the stage leaves if that comes first: it pauses the player and puts the new song at its start. The pause is held like any other. While the share still holds the stage it is not resumed after 250 ms, but after 5 s if the stage has not left by then. Once the stage leaves, it is that off-stage period's one pause. A pause that finds nothing to pause, or fails, holds nothing, and the usual pause follows as soon as the stage leaves. The section Between two songs has the reasons.
- **The user wins.** While something is held, `Check` runs every 2 s. A player the user resumed, stopped or quit is forgotten: nothing is resumed later, and it is not paused again in this period, short gaps in the stage included. A mute the user undid on one stream undoes the rest.
- **Restore.** Back on stage after 250 ms, an empty stage after 3 s, at once on *Do nothing* or `end()`. A failed resume is tried again 2 s later, three tries in all. Then the player stays paused, which is safe, rather than start much later and surprise the user. A failed unmute is tried every 2 s for as long as it takes, because a muted app is the unsafe state.
- **Changing the setting** applies at once while off stage and nothing is held, even after the user undid the last silence by hand: they just asked for it. A setting changed while a pause or mute runs applies if that action changes nothing. A pause already held stays when the user switches to *Mute*: it silences the app too and keeps the song's place.
- **End.** After `end()`, once nothing is held, `next` returns `Finished`.

A property test drives random stages, turns, settings, outcomes and ends against a model of when the stage last changed. It checks that the machine pauses or mutes only after the stage has been elsewhere for 1 s, or at once in a room that takes turns, with nothing held and a policy and platform that allow it. It resumes only a held pause and unmutes only a held mute, never before the restore delay unless the share ended, the setting is *Do nothing* or the user undid part of a mute. It plays at most once per pick, under *Pause*, with nothing held, 1 to 3 s after the move. It never runs two actions at once. And once the share is heard again, turned off or ended, it holds nothing after at most two more failures.

## The engine: `mosh_engine::handoff`

`Handoff` runs one task per tracked share beside the `Session`, not inside it, so the session code does not change. The app tracks a share after `publish` succeeds and untracks it on stop. Each task feeds room snapshots and the setting into the state machine and runs its actions through the `Control` trait on a blocking thread. A share the room no longer lists, such as one whose capture died, ends its task on its own.

- **Pause, mute and play run to the end**, however long they take. One that finished after the engine gave up on it would leave a player paused with no record, a stream muted outside the journal, or a player started after the stage moved on. Each D-Bus call has a 1 s timeout and connecting to the bus gives up after 2 s, before anything changes. Each PipeWire roundtrip gives up after 2 s: one that lists streams changes nothing, and a mute sent but not confirmed counts as failed and goes to repair. Connecting to PipeWire has no timeout. It comes before anything changes, but a server that accepts the connection and then stalls holds that share's task, which answers no stage change until the call returns.
- **A mute is recorded before it happens.** `Control::mute` hands the plan, the streams it will mute and those the user had muted, to a callback that writes the journal entry, and mutes nothing if the entry cannot be written.
- **Resume, unmute and check time out after 5 s** and count as failed. Each is safe to run again. A resume reports the players that are still paused but would not play or did not answer, and only those are tried again.
- **An unmute that finds no stream** of the app keeps its journal entry for repair, because WirePlumber may give the app's next stream the mute (below).

- **A song's start is watched per share.** Where the OS tells it (`Control::watch_songs`, Linux for now), the task keeps one watch for its life and gets each start over a channel. It feeds the machine the latest stage, then `song_changed`. `PauseAtStart` runs `Control::pause_at_start` to its end, as a pause does, and keeps the `Paused` it returns, so the resume and the check work on it as on any pause.

`untrack` and `close` end the tasks and wait up to 2 s for the restores. A task that still holds a mute 10 s after it ended leaves it to repair. Events (`HandoffEvent { source, held }`) feed the UI note. A task sends them only while it owns its source: once the share is untracked or tracked again, the UI has let go of it.

## Between two songs

In a round robin on song slots the stage moves when a song ends. The owner, hosting with Cider shared live, on 2026-12-10: "when the round robin switches tracks the previously playing track that is going to be my next track is already 2s into the song, so when it picks up again, it cuts off stuff. I would like it if when the song finishes the signal to pause lands between the songs and so we don't miss anything of either track."

**Measured on main.** The verify skill's journey `songgap`: mpv, an MPRIS player, plays two 10 s songs in a loop into a null sink. A `mosh` peer shares it with `--handoff pause` in a round robin of one song a turn, a second peer plays the other turns from its queue, and a third records the stage. Each song carries a tone that rises 300 Hz a second, so the recording tells how far into a song each moment is. Seven runs, 21 boundaries between two songs:

- The pause reaches the player 1.2 s after the stage moves: `SILENCE_AFTER_MS`, 1 s, then the call. The stage itself moves 0.25 to 0.5 s after the song's end, on the host's 250 ms tick.
- So the member's next turn starts 1.34 to 1.58 s into the song, and the room hears 0.11 to 0.35 s of that song before the other member's.
- One boundary in three went another way. The member's 2 s read of its player fell on the change of song, the host took the new title for the old song's end and moved the stage at once, and the room lost the last 0.35 to 0.39 s of the song that ended: that sound was still in the player's output (0.11 to 0.19 s in mpv) and on its way to the room (0.2 s). The next turn then started 0.81 to 0.89 s in.

**The rule.** The member's own engine acts at its player's change of song. A round trip to the host cannot do it: by the time the host has seen the song end and its snapshot has arrived, the next song plays. When the player says it moved to its next song, and the end of the song it played passes the stage to a stream this member hears, the hand-off pauses the player 150 ms later and puts the new song back at its start (`Action::PauseAtStart`). The 150 ms lets the last of the old song leave the player: mpv names its next song 0.09 to 0.19 s before the room hears it. Paused with no wait, mpv lost the old song's last 0.11 s. What plays of the new song in that time, 0.03 s in mpv, is undone by the seek.

It is the second way the hand-off acts on a player it did not pause, after the pick, and it is as narrow:

- Only under *Pause*, while the share holds the stage or the usual pause is still to come.
- Only when the turn passes (`handoff::passes_on`). It runs the host's own reducer, `room::song_over` with `Over::Ended`, on a copy of the room state, and says yes when another stream this member hears then holds the stage. A block with slots left, a room where nobody else is ready, a turn on time slots and every other mode say no, and the player plays on.
- Only when the room shows a song for the share (`Me::shows`). Without one the host counts a song every 4 minutes, so the player's change of song ends no turn.
- Only for an app share, as the pick. A share of everything shows the room no paused song, so the host would not see the new song of a paused player, and one player's next song would pause every player on the machine.
- Only the player that sent the event, only while it still plays the song the event named, and only within that song's first 3 s (`songwatch::START_MS`, `handoff::at_start`). The seek needs a player that can seek and that names its track. Any other player is paused where it stands.
- The pause is held like any other, so the rules above apply: the check every 2 s, the user's own resume wins, the restore points. The one difference is on stage. A share that still holds the stage keeps the pause for up to 5 s (`BOUNDARY_HOLD_MS`: one read of the player, 2 s, one gap of the host's board, 2 s, the host's grace and tick, 0.5 s). After that the host did not end the turn, for example because the room's rule changed in between, and the player is resumed.
- A pause that finds the player not playing, or fails, holds nothing. The usual pause follows as soon as the stage leaves.

**The host's count.** The paused player still shows its new song, so the host's song watch sees the change and counts the old song once, as ended: a song that moves on within 1.5 s of its end (`DRIFT_MS`) ended. The 30 s rule for a paused player cannot fire, since the turn ends, or the hold gives up, within 5 s. The host also waits 250 ms (`END_GRACE_MS`) past the end the song's progress names, so the room hears the last of it. It wakes at that moment and does not wait for its next tick. A song it sees moved on before that end, or one with no progress, waits 250 ms from the sighting. A change of song that is a skip still ends the song at once.

**Measured after.** The same journey, 7 runs and 21 boundaries: the next turn starts within 0.03 s of the song's first sample, the room hears at most 0.04 s of that song before the stage moves, and at most 0.06 s of the song that ended is missing, all near the 0.02 s a reading of the recording can tell. With the host sharing the player instead, 2 runs and 8 boundaries, the next turn starts within 0.02 s of the start (1.21 to 1.35 s in before). Each run passes the journey's checks, which allow 0.3 s.

| Before: the next turn starts 1.35 to 1.58 s in, and one boundary loses the last 0.39 s | After: each song plays whole and the next starts at 0.00 to 0.01 s |
|---|---|
| ![Spectrogram of what a listener heard on main](stage-handoff/before.webp) | ![Spectrogram of what a listener heard with the pause between two songs](stage-handoff/after.webp) |

**Where it does not apply.** A player that sends no event when its song changes, or sends it late, gets the usual pause as the stage leaves, and its next turn starts where the pause stopped it. So do Windows and macOS for now: SMTC has the event (`MediaPropertiesChanged`) and a seek (`TryChangePlaybackPositionAsync`), but nothing here could build or run them, and a wrong seek on a friend's player is worse than a next turn that starts a moment in. AppleScript has no event for a change of song. Measured with mpv only. Cider, Spotify and the browsers send the same signal, but how early each sends it is not measured.

Measured on such a system: mpv on Linux with the song watch off, 3 members in a round robin of one song a turn, 3 runs of 90 s a side in turn, 10 to 13 turn changes a run.

| | Waiting for the tick and 1 s | Now |
|---|---|---|
| The room hears the old member's next song for | 35 to 550 ms, a run's median 285 to 300 | 70 to 165 ms, a run's median 90 to 115, the last 20 ms of it fading |
| The old member's player runs on past its song for | 1.23 to 1.78 s | 0.10 to 0.39 s |
| and over the next member's stream for | 505 to 545 ms | none |

The position a player reports decides what is left. The host counts a song's end from it. What the room still hears with mpv is the 50 ms by which the grace exceeds a listener's 200 ms buffer, the 20 ms fade, and how late mpv's position is, which is not measured apart. A player whose position runs ahead of its sound by more than about 0.3 s is paused before its song ends, and its next turn starts with that tail (`docs/design/round-robin-turns.md`, When a song is over).

## Matching the shared source

The share sheet picks apps by name and binary (`AppMatch`). The same matches pick the app's audio streams for capture, and the hand-off reuses them.

**Linux, mute.** The app's PipeWire stream nodes are those `capture::selected` picks: the same nodes the capture links from, never AudioMosh's own.

**Linux, pause.** A player is an MPRIS service, `org.mpris.MediaPlayer2.*` on the session bus. `GetConnectionUnixProcessID` gives the pid of the process that owns its connection. The app's streams give the pid and binary of the processes that play. Rules, in `control::players`:

1. A stream's pid is trusted only when the process at that pid runs the stream's binary (`/proc/<pid>/exe`, or `comm` for a native client, which reports `argv[0]`). A Flatpak app reports a pid from inside its sandbox, which names another process outside it.
2. A player matches when its pid is a trusted stream pid, or an ancestor of one, up to 8 levels, that runs the same program. Chromium, Firefox and Electron apps such as Cider play from a child process while the browser process owns the player. Requiring the same program stops a terminal that owns a player from matching an `mpv` started in it.
3. If no player matches by pid, players match by name: the bus name without its prefix and `.instance…` suffix, `Identity`, or the whole `DesktopEntry`, equal to a stream's name or binary or to a name the share was made with. That covers Flatpak and Snap apps, whose bus connection runs through a proxy, and a paused browser that closed its stream.
4. AudioMosh's own pid is never a player or a stream.

**Windows.** SMTC sessions carry a `SourceAppUserModelId` and no pid. Spotify (exe install) reports `Spotify.exe`, the Store build `SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify`, Chrome `Chrome` (with suffixes for per-user installs and channels), Edge `MSEdge`, and Firefox a hash of its install folder such as `308046B0AF4A39CB` (listed under `HKLM\SOFTWARE\Mozilla\Firefox\TaskBarIDs`). Match an AUMID that names an executable against the app's binary, and a packaged app through `GetApplicationUserModelId` on the app's processes, else through the package family before the `!`, which `GetPackageFamilyName` gives for the app's processes and the processes they started, never for the app that started them. The app's processes are those with an audio session and those the share names in the process list. The audio sessions already carry pids (`IAudioSessionControl2::GetProcessId`), which the capture code reads.

**Windows, pause.** `control::smtc`, pure and tested on every OS, takes the sessions whose AUMID `playing::aumid::wanted` matches the share's apps, as the song display does. The sessions of one AUMID, such as two Edge tabs, are one player named by that AUMID: it plays when one of them plays, and a pause pauses each one that plays. SMTC gives no pid, so the owner is the AUMID too, and a player that quit and came back under it counts as the same one.

**Windows, mute.** The processes are those process loopback captures: the shared apps and every process they started (`loopback::in_trees`), never AudioMosh's own.

**macOS, pause.** `osa::candidates` picks Spotify and Music by bundle id or name, as the song display does. AppleScript has no pid, so the owner is the pid of the app that runs under the bundle id now (`NSRunningApplication`): a player that quit and started again is not resumed.

**macOS, mute.** An app share's tap holds exactly the shared apps' process objects, so the tap is the stream to mute. The capture lists each app share's tap while it runs (`capture::macos::taps`), under the matches it was opened with, and the hand-off finds it by the same matches.

## Feasibility

Yes: works with no setup. Partial: works for some installs or with a caveat. No: not possible, or needs setup a friend will not do.

| OS | App | Pause | Mute | Notes |
|---|---|---|---|---|
| Linux | Spotify | yes | yes | MPRIS `spotify`. The deb matches by pid, Flatpak and Snap by name. |
| Linux | Cider | yes | yes | MPRIS `cider` from its main process, matched as the ancestor of its audio process. |
| Linux | Apple Music, iTunes | n/a | n/a | No Linux client. Cider covers it. |
| Linux | Chromium, Chrome, Firefox | partial | yes | One player per browser, matched as the ancestor of its audio process. It pauses the browser's active media session only: with two tabs playing, one keeps playing over the stage. A tab without a media session (a web game) has no player, so *Pause* falls back to mute. A pick plays a paused browser only while its audio process still has a stream: by name, every Chromium and Electron app goes by `chromium`. |
| Linux | other apps | partial | yes | Paused if it has MPRIS, else muted. |
| Linux | Everything | partial | no | Pauses every playing player but AudioMosh's and Discord's. |
| Windows | Spotify | partial | partial | SMTC, matched by AUMID. Mute through `ISimpleAudioVolume`, which Windows remembers per app. |
| Windows | Cider | no | partial | Cider for Windows is a .NET app, and its SMTC support is not documented. Its REST API needs a token the user creates. |
| Windows | Apple Music, iTunes | partial | partial | SMTC. The Apple Music app's audio session belongs to its helper `AMPLibraryAgent.exe` (seen on a friend's PC, 2027-01-01), so its session `AppleInc.AppleMusicWin_…!App` is matched by package family, and the share is named "Apple Music" from the package. iTunes from the Store plays from its own process and matches by its exact id, iTunes from Apple's installer by `iTunes.exe`. Only the helper's name has been seen. The rest is inferred: that the helper carries the package's identity, that the package is named "Apple Music", and that the app gives Windows a media session. See the hand check below. |
| Windows | Chrome, Edge, Firefox | partial | partial | SMTC. Firefox's AUMID is a hash, so match it through the registry list. |
| Windows | Everything | partial | no | Pause every playing SMTC session. |
| macOS 14.2+ | Spotify | partial | partial | AppleScript, after an Automation prompt. Mute through the tap's mute behavior. |
| macOS 14.2+ | Music, iTunes | partial | partial | AppleScript, after an Automation prompt. |
| macOS 14.2+ | Cider | no | partial | No AppleScript dictionary. Its REST API needs a token. |
| macOS 14.2+ | browsers | no | partial | AppleScript in Safari or Chrome needs a developer setting. MediaRemote is closed. |
| macOS 14.2+ | Everything | partial | no | AppleScript to Spotify and Music only. |

The Linux column is built and tested with fakes and a private D-Bus daemon, not against real players. The Windows and macOS columns are built and tested with fakes and pure rules on CI, and have live tests for a real machine. A real Spotify, Music or browser has not been run against them yet.

## Linux

**Pause: MPRIS through `zbus` 5 (blocking API).** Only the user's session bus, no permission. A player is paused only when its `PlaybackStatus` is `Playing` and `CanPause` is true. AudioMosh records the well-known name and its owner's unique name. It resumes only when the same owner still holds the name, the status is `Paused` and `CanPlay` is true. On a pick, `control::play` calls `Play` on each of the share's players whose status is `Paused` and `CanPlay` is true, and on none while one of them is `Playing`. A `Stopped` player is left alone. The players are those `control::players` matches, except that a browser-style player (`.instance` in its bus name) counts only by pid (`players::to_play`): every Chromium and Electron app goes by `chromium`, so a name match could start another app's media. Every call has a 1 s timeout.

**A song's start: `PropertiesChanged`.** `control::linux::songs` runs a thread with its own session-bus connection and a match rule for `org.freedesktop.DBus.Properties.PropertiesChanged` on `/org/mpris/MediaPlayer2`. A signal whose `Metadata` names another song than the sender's last one, by a real `mpris:trackid` or by title and artist, is a start, when the sender is one of the share's players as a pause matches them. A player with no song has none to move from, so its next song only records, and so does the first signal of a player that opens later. `control::pause_at_start` reads that player's `PlaybackStatus`, track, `Position` and `CanSeek`: a player past 3 s into the song, or on another song by now, is left alone. Else it pauses the share's players as `pause` does, and `SetPosition(trackid, 0)` puts the song at its start where the player can seek and names a real track.

**Mute: the stream node's `Props` `mute`.** `pw_node_set_param(Props, { mute: true })` on each of the app's stream nodes, the same call as `wpctl set-mute`. Streams the user had muted already are noted and left muted on unmute, within a run: node ids do not survive a restart. A stream the app opens while muted is muted at the next check.

- **Effect on capture.** audioconvert applies a stream's mute in its channel mixer, before the node's output ports. AudioMosh's capture links from those ports, so it captures silence too. Off stage that is fine. Friends who listen in Mix or Solo hear silence, as they would from a paused player.
- **WirePlumber remembers the mute.** Its stream-state script (`restore-stream.lua` in 0.4, `state-stream.lua` in 0.5) stores a stream's `mute` whenever its `Props` change, from any client, keyed by `media.role`, `application.id` or `application.name`, and gives the app's next stream the stored value. Only a WirePlumber rule can turn that off. So a mute left behind by a crash, or by a restore that found no stream (a browser closes idle streams), comes back with the app's next stream. And if the app sets `media.role`, the stored mute is shared by every stream with that role. That is why mute is the fallback, and why it has a journal (below).

## Windows

**Pause: `GlobalSystemMediaTransportControlsSessionManager`** (windows-rs `Media_Control`). Windows 10 1809 or later, so every machine that can capture apps (build 20348). It works from an unpackaged app and needs no permission. Each pause, play or skip is polled with a 1 s timeout and cancelled after it, and finding the sessions gives up after 2 s. Reading a session's state and controls is a plain call with no limit, so an SMTC broker that hangs there holds the share's task. The shared rules (`control::media`) run on it as on MPRIS: `TryPauseAsync` on each `Playing` session whose `IsPauseEnabled` holds, and if one refuses or does not answer, the others play again and the pause falls back to a mute, unless every session reads paused by then. A resume or a pick plays only while the app's sessions are all paused. SMTC names no session, so AudioMosh keeps the sessions it paused, and `TryPlayAsync` goes to those still paused, else to the first paused one only. `Next`, `Previous` and `PlayPause` go to the first session that plays; while none plays, to the kept sessions still paused, a skip to the first of them, else to the first paused one, else the first. COM runs in the caller's apartment, or the multithreaded one when the thread has none, and AudioMosh keeps the multithreaded one alive so a kept session outlives the call that found it.

**Mute: `ISimpleAudioVolume::SetMute`** on each audio session of the share's processes, on every active output device, with AudioMosh's own event-context GUID. The stream the shared rules see is one session, by a hash of its instance identifier, which is never reused in a run. A session the user had muted is theirs and stays muted, a session the app opens on another device while muted is muted at the next check, and an unmute also finds the sessions the mute holds whose process the share no longer reaches, such as a game whose launcher quit. An id includes the process, so after a crash repair still finds the sessions the journal names while their processes run, and otherwise the shared apps' sessions and those of the processes they run. Windows saves per-app volume and mute and gives them to the app's next session, so a crash leaves the app muted at its next start: the same journal and repair as Linux handle it. Not yet known: whether Windows keeps a mute per output device. If it does, a session muted on headphones that disconnect while off stage is no longer listed when the share comes back, so the unmute misses it and the app is muted on those headphones the next time they connect. Friends in Mix or Solo hear the mute too, as with the PipeWire mute, when the app plays to the default output: the capture reads the session volumes there and sends nothing for a tree whose sessions are all muted (`ARCHITECTURE.md`, App volume on Windows). The live test checks that silence. For an app that plays to another device, the capture finds no session and leaves the gain at 1. Friends then hear silence only if process loopback hears a muted session as silence, which others measured and no test here checks, since the capture's own silence hides it.

## macOS 14.2+

**Mute: the tap's mute behavior.** `CATapDescription.muteBehavior` decides whether the tapped processes' audio still reaches the hardware while the tap captures it: `CATapUnmuted`, `CATapMuted`, or `CATapMutedWhenTapped`, muted only while a client reads the tap. AudioMosh reads its tap for as long as the share runs, so a mute sets `CATapMutedWhenTapped` on the live tap through `kAudioTapPropertyDescription`, with a description built again from the tap's plan and UUID, since the HAL does not say who releases the one it hands out. The mute lifts by itself when AudioMosh stops reading, crash included, so `unmute` never reports a mute left behind and repair has nothing to do. Unlike the PipeWire mute, the tap still captures the app, so friends in Mix or Solo keep hearing it, and the share sheet says so. Only an *Apps* share can mute, because its tap holds exactly the shared processes. A global tap marked muted would silence every other app, Discord included. The capture keeps its app-share taps in a list, and no call into Core Audio runs under that list's lock. Each tap has a lock of its own, held through a switch and taken before the tap is destroyed, so the hand-off never touches a tap that is gone. A capture that restarts builds an unmuted tap, which the next check mutes. Two claims need a Mac: that setting the description on a live tap changes its mute behavior without rebuilding the tap (the live test asks the tester to listen, and CI plays a tone to one that it switches), and that the mute ends when AudioMosh is killed (`kill -9`).

**When the mute may run.** `AudioDeviceStart` may return while macOS still asks whether AudioMosh may record audio, or after *Don't Allow*: a tap then delivers zeros. A switch of a running tap on a CI runner where nobody could answer that question blocked for a minute, and Core Audio answered no other process until the run ended (`hear-with-room/sources.md`, section 5). So a tap counts as a stream only once its IO proc has seen a sample that is not zero. A share that is silent when the stage leaves holds a mute with no stream, as an app with no stream does on Linux, and the check every 2 s mutes it once it plays, so up to 2 s of it can be heard at the sharer's speakers. Without the permission it is never muted, and its note still says "muted".

**What can still go wrong.** All of this rests on a tap without the permission delivering zeros. That is likely, and not proven on every macOS version. If it is false somewhere, or the person takes the permission away while they share, a switch can still go out. AudioMosh then gives up after 10 s, and macOS's audio may still stop, for every app, for minutes.

**When Core Audio does not answer.** Each switch runs on a thread of its own (`silencing/deadline.rs`) and has 10 s, the deadline of every other tap call: building and destroying a tap takes under 0.4 s on CI, and a miss refuses every room until macOS answers again, so a Mac that is only slow should not reach it. The engine's 5 s limit on an unmute or check only makes it try again. A tap counts as muted from the moment a mute is asked for (`Tap::asked`), so an unmute that comes while the mute is under way goes out too and waits behind it. No user can mute a tap, so a mute that finds one muted holds it as its own (`Mixer::ONLY_OURS`). After a miss no mute or unmute reaches Core Audio until it answers again:

- A mute that missed is given up. The player stays audible and the share goes on. Should the call come back after all, its thread takes the mute back, and the share goes on through that too. That tap is not muted again, because the next switch could hang as long, and a check lets go of it, so the app does not say "muted" for a player that is audible.
- A mute that macOS refuses in time is taken back at once, since macOS may have applied it all the same. If a mute cannot be taken back, the next mute or unmute of that tap tries again.
- After two missed mutes in one run of the app, the hand-off mutes no tap any more until AudioMosh is opened again (`Server::mutes_off`): the limit per tap alone would let each new share stop the Mac's audio once more. Players then stay audible off stage, and a mute that holds already is kept and can end. The log says it once, and each share that leaves the stage says it once.
- An unmute that missed leaves the player silent, so its share ends (`Tap::goes_on`), as does any other share that is still muted. That destroys the tap, which ends the mute, on a thread nobody waits for: it happens when Core Audio answers again. A share that ended so stays ended. If Core Audio never answers, only quitting AudioMosh is left, and the reason the share stopped says so and how to restart the audio system.
- The end of a share waits 10 s at most, and not at all after a miss. The app leaves with `_exit` while a call is open or missed its deadline.
- The list of apps that finds the share's players has 4 s, and the players are then found by name. While another call is under way it is not asked for. A miss of it stops nothing else.

The first mute or unmute of a share that gets no answer shows a message that stays until it is dismissed: the app may be silent at the speakers, and if it stays silent, stop sharing it or quit AudioMosh. Sharing, hosting, joining and the app list say that macOS's audio system stopped answering.

**When Core Audio answers again.** `silencing::tap::Server` counts the threads that may be inside Core Audio. Once the last late one has come back, a thread of its own asks for the list of audio processes, which needs no permission and changes nothing. An answer within 10 s ends the refusals, and the log says so. An error or a slower answer is asked again 10 s later, and a question that hangs leaves everything refused. One case is not waited out: a silencing test whose first start fails because the question about recording audio ran out. Every call has come back then, and Chromium found that none gets through until the process is restarted.

**Pause: AppleScript** for Spotify (`com.spotify.client`) and Music (`com.apple.Music`), run by `/usr/bin/osascript` with a 2 s timeout: `if application id "…" is running then tell application id "…"`, so a script never launches the app. It reads `player state` as `playing`, `paused` or `stopped`, sends `pause`, `play`, `playpause`, `next track` or `previous track`, and the shared rules run on it as on MPRIS. AppleScript cannot ask what a player can do, and both can do all of these, so `Can*` is true while the app runs. Sending Apple Events needs `NSAppleEventsUsageDescription` in `Info.plist`, which says why, and macOS asks once per target app (Automation). Until the user answers, the script times out and the pause falls back to a mute. Ad-hoc signing may make macOS ask again after each update. Any other app has no player here, so *Pause* mutes it instead. MediaRemote, the private framework behind the system's Now Playing, refuses apps outside Apple since macOS 15.4, so it is not viable. Cider has no AppleScript dictionary. Its REST API on port 10767 needs an app token the user creates in Cider, so it would be an opt-in for later.

## Share everything

AudioMosh cannot mute the whole system without muting itself and Discord, and muting every other app one by one would multiply the persistence problem above. So *Everything* offers *Pause my players* or *Do nothing*, no mute. Pause applies to every playing player except AudioMosh's and those of the excluded apps (Discord, Vesktop). Only the players it paused are resumed. A pick plays nothing for *Everything*: it would start every paused player on the machine at once. Nor is there a pause between two songs for *Everything*: the pause comes after the stage has left.

## Never leave an app muted or paused by surprise

**Restore points.** Back on stage. *Do nothing* chosen. The share stops: by the user, or because its capture died, which takes it off the room's list. Leave, a kick, a lost connection and a host who ends the room, which all close the session through the app's `close_active`, closing the hand-off first. App exit: the exit handler's `close_room`, within its 3 s. A room whose state channel closes ends every task too. A kill, or a signal that ends the process without the exit handler, restores nothing: a paused player stays paused, which is safe, and a mute is repaired at the next launch.

**Only what AudioMosh paused, and only if still paused, except on a pick.** `Resume` brings back only what AudioMosh paused: `pause` skips a player that is not playing and records nothing for it, a player the user resumed while off stage is forgotten at the next check, and a player that quit and restarted has a new unique name and is not resumed. Until 2026-12-08 that meant a player the user paused stayed paused when their share was picked, by design. The owner wants picking someone to start their music, so a pick under *Pause* now plays the share's paused players, whoever paused them (`Play`, above). It fires on the move onto the stage and never again while the share stays there, so a pause the user presses on stage wins. It touches only the share's own players, never on *Everything*, never after the share ended, and never at launch or for the stage a share starts on, so nothing left paused by a crash plays until the user's share is picked.

**Pause is the safer default.** A crash leaves the player paused, which the user fixes with one click and which loses nothing. Pauses are not recorded, and the next launch does not resume them: resuming music hours later would surprise more than a paused player.

**Mutes are journaled.** `handoff.json` in the app config folder, or beside the `MOSH_IDENTITY` key, lists each mute: the app's matches, the streams AudioMosh muted and those the user had muted. The entry is written before the mute happens, and a mute whose entry cannot be written does not happen. It is removed after an unmute that found the app's streams. An entry is live while its task holds the mute. Every entry read at launch, and every entry a task lets go of without undoing it, is left over. The repair task, started with the app, unmutes a left-over app the next time it has a stream, then forgets the entry. It tries every 5 s for a minute after a mute is left over, then every 30 s. A leftover whose app a live share mutes waits until that share lets go, so repair never undoes a live mute. After a restart the user's own muted streams are no longer known, so repair unmutes every muted stream of the app. Unmuting is idempotent, so a repair that races a restore does no harm. The journal keeps at most 32 entries and drops the oldest left-over ones first, so an app never run again cannot grow it. One instance owns the file: two instances that share a config folder, without their own `MOSH_IDENTITY`, would each take the other's live mutes for leftovers.

**Never AudioMosh's own output.** AudioMosh's streams and pid are left out of every match, and nothing here changes the output device or AudioMosh's playback. AudioMosh's UI plays no media, so it owns no player.

## UI

`app/src/lib`: the choice is a radio group in the share sheet and a labelled select per live share, with the app's tokens (`--accent-strong`, `--surface-2`, `--muted`). The held note is `role="status"`, so a screen reader announces it. The one-time explanation is a dismissible note in "Your audio", not a modal. `localStorage` remembers that it was shown. Peer names in the note are drawn isolated, as every peer string is.

## What ships and what follows

1. `docs(design): stage hand-off`: this document and `mosh_core::handoff` with its tests.
2. `feat(share)`: `mosh_audio::control` (Linux MPRIS and PipeWire mute; macOS and Windows unsupported at first), `mosh_engine::handoff` (driver, journal, repair), and the app's setting, note and explanation.
3. `feat(share)`: Windows SMTC pause and session mute ([#37](https://github.com/OneEyeTurner/AudioMosh/issues/37)), macOS tap mute ([#38](https://github.com/OneEyeTurner/AudioMosh/issues/38)) and macOS AppleScript pause for Spotify and Music ([#39](https://github.com/OneEyeTurner/AudioMosh/issues/39)), on rules shared with Linux (`control::media`, `control::mixer`).

## What the owner tests by hand

None of this can run on CI against a real player. On Linux with WirePlumber:

1. Spotify (deb or Flatpak), shared as an app, *Pause*. A friend takes the stage: Spotify pauses within about a second. Take it back: Spotify resumes where it was.
2. While paused off stage, press play in Spotify. Take the stage back: nothing changes. Hand it over again: Spotify is not paused a second time in that period.
3. Pause Spotify by hand, then hand the stage over and back: Spotify plays about a second after the share is back on stage. Pause it again while on stage: it stays paused. Share again with Spotify paused into an empty room: it stays paused, since nobody picked the share.
4. *Mute this app* with a player without MPRIS (`mpv --no-config` or a game): the app goes silent in `pavucontrol` while off stage, and unmutes on return, on Stop and on Leave. Confirm that a friend in Mix hears silence from it while it is muted.
5. Kill AudioMosh (`kill -9`) while an app is muted. Start AudioMosh again: the app is unmuted within 5 s of having a stream.
6. Cider and Firefox: pause and resume as in 1. Firefox paused by hand and picked at once plays; once Firefox has closed its idle stream, a pick leaves it paused (the browser limit above).
7. Round robin with two sharers, 10 s turns: each player resumes in place on its turn.
8. Firefox with two tabs playing, *Pause*: one tab pauses and the other plays on, the known limit above. *Mute this app* silences both.
9. Round robin on song slots with a friend, Cider or Spotify shared with *Pause*, playing an album: when your song ends the friend's starts, and on your next turn your next song plays from its first note. With two songs a turn, the player plays on from the first song into the second.

On Windows and macOS: Spotify, as in 1 to 3, plus a crash test for the mute. On macOS the mute should lift at once when AudioMosh is killed, and Music should pause and play as Spotify does. The live tests come first. Each plays out loud, so the tester first stops any screen share with audio:

- Windows, in PowerShell: `$env:MOSH_TEST_TONE=1; cargo test -p mosh-audio --lib control::windows::tests::live -- --ignored --test-threads=1 --nocapture`. It mutes a tone's sessions and prints the captured level muted and unmuted, then pauses, resumes and plays a media session that PowerShell opens.
- macOS, in a terminal, with Spotify or Music playing: `MOSH_TEST_TONE=1 cargo test -p mosh-audio --lib control::macos::tests::live -- --ignored --test-threads=1 --nocapture`. It mutes a tone's tap (listen: it goes quiet for 4 s), checks the share still hears it, then pauses, resumes and plays the player. The first run asks to let the terminal control the player: allow it and run again.

### Apple Music on Windows

A friend with Windows 11 and the Apple Music app from the Microsoft Store runs this, on a dev build that has **Show log** (Settings, About). Nobody on the team has such a PC, so the rules for it were written from Microsoft's documents and one screenshot.

What to do:

1. Start Apple Music and play a song that is five minutes long or more. Join a room with one other person, who shares something of their own or queues a few songs.
2. Press **Share**, then **Apps**. The list should say "Apple Music", with "AMPLibraryAgent" in small grey text beside it. Tick it. **Pause my player** should be picked and **Show what's playing** should be on. Share.
3. Look at the stage. Within a few seconds it should show the song's title, artist and cover, and how far it has played.
4. Skip to the next song in Apple Music. The stage should follow within a few seconds.
5. Have the other person take the stage. Apple Music should pause within about a second, not go on playing muted. Take the stage back: it should play on from where it stopped.
6. The host picks **Round robin** from the mode chip. Under **Ready to play**, **Sequence** should have **Slots** set to **Songs**, as it is at first. On your turn, let one song play to its end. The turn should end when the song does. If AudioMosh cannot see the song, the turn ends after four minutes instead, in the middle of it.
7. Go back to Open mode and stop sharing Apple Music, but leave its song playing. Close every browser window, and end the browser in Task Manager if it is still listed. In Apple Music, click something that opens a web page. In that browser, play something with sound, such as a video. Press **Share**, then **Apps**, and **Refresh** if the browser is missing. Untick Apple Music, which is ticked from last time, and tick only the browser. Tick **Show what's playing**, share, and put it on stage. The stage must not show Apple Music's song.

What to send back, whatever happened:

- For each step, what you saw, and a screenshot of the share sheet and of the stage.
- The log: **Settings**, **About**, **Show log**. A folder opens with the file selected. Send `audiomosh.log`, and `audiomosh.1.log` if it is there. Windows may show them as `audiomosh` and `audiomosh.1`. The log holds the apps and devices you shared, the other apps with sound, the media players Windows lists and whether each matched, and capture and hand-off steps and errors. It holds no room link, sign-in token or song title.
- Your Windows version (**Settings**, **System**, **About**, "OS build").

What the log settles. The `playing` lines name each media session Windows lists and its verdict.

- `matched: Aumid` or `matched: Family` beside `AppleInc.AppleMusicWin_…!App` means the match works.
- `unmatched` with `families none` means the helper shows no package identity, and the match needs another rule.
- No `AppleInc.AppleMusicWin_…` session at all means Apple Music gives Windows no media session, and no matching rule can help.
- A `handoff` line `Pause failed: Unable` followed by `Mute` means no player matched, or the player would not pause. The `playing` line tells which: `unmatched` or `matched`.
- In step 7, a browser process listed with Apple Music's family means Windows handed it the identity of the app that started it. A share must then trust a family only for a process inside the package's folder.
