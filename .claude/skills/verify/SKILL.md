---
name: verify
description: Prove AudioMosh host, join, share and hear on the Linux dev machine. Builds the Tauri app and the `mosh` CLI, drives the real app window through the debug e2e hook against a `mosh` peer in five journeys, shares a tone app through `mosh` in a sixth, has one `mosh` peer press another's player in a seventh, measures the tones and the stage bars, and screenshots the window. Use after any change to the app, engine, audio or CLI, and before a PR.
---

# Verify AudioMosh

One command runs everything. It needs Linux with PipeWire, an X display (`:1`, or set `VERIFY_DISPLAY`), `python3` with numpy, and ImageMagick (`import`, `identify`). With matplotlib, G also draws its chart.

```bash
.claude/skills/verify/scripts/verify.sh          # build, run both directions, print the report (about 1 min when built, see below)
.claude/skills/verify/scripts/verify.sh doctor   # read-only checks, writes only target/verify/doctor.txt
```

Run it from the worktree you changed. The script takes the repo from the current directory, prints it as `root` in the report header, and refuses when it is not the script's own repo. A fresh worktree compiles Tauri and iroh first, which takes many minutes: give the command a 10-minute timeout or run it in the background. Outputs land in `target/verify/` and survive the run. Exit 0 means every check passed. `report.txt` there holds the same lines the script prints.

## What it proves

- **A, the app hosts and shares.** The app runs with `MOSH_E2E_MOVED=1`, so it first acts as AudioMosh Dev's last build: the lobby shows the move notice, Settings, Updates says where dev builds went and has no check button (`a-moved-settings`), and Got it closes the notice for good. Then the app window hosts, shares `tone:523` from the Share dialog, and `mosh join --listen solo:0:0 --publish tone:330 --queue <a 392 Hz WAV> --output wav:` records it. Then, for the gallery, the app shows the room listening solo to the guest's tone (at the window's 1100 px, then zoomed to about 860 and 640 px, the 2-column and 1-column layouts, each also scrolled to "Your audio", and the 1-column one to "In the room"), in Mix, in Elected with its vote moving the stage to the guest and back, and in Queue with the guest's track on stage. The guest listens solo to the app's tone throughout, so none of it reaches the recording. Before hosting, the lobby's alien opens the alien maker in Settings, where a run starts on a random alien: a head step, an eye-style step and the orchid swatch save at once (`a-maker`), then eight Randomize presses are laid side by side (`a-aliens`) and closing Settings gives focus back to the lobby's alien. Checks: share is `live`, the guest appears, the head moved on from where it started and the saved settings hold the new head and skin, eight aliens and focus back on the lobby's alien, the member list draws the app's alien as the maker drew it and the CLI guest's default alien, `mosh join` prints the app's alien by its option names, the app sent packets, the zoom reaches both narrower widths and the narrow shots reach both side panels, where "Your audio" marks the app's share On stage and "In the room" names the mode, the stage card says Solo plays only the guest's tone, Mix puts the guest's volume on its source in "In the room", the vote moves the stage both ways and "In the room" names the mode, "Your audio" marks the app's own share On stage ("Not played back to you") and the stage bar leaves its label and song out, the guest's track takes the stage in Queue mode, the recording holds 523 Hz within 0.6%. A failure in the maker's steps reports `MAKER_FAIL` and fails those checks only.
- **B, the app joins.** `mosh host --publish tone:440 --output none` hosts, the app joins from the lobby with `MOSH_E2E_OUTPUT=wav:`. Checks: the ticket field masks the ticket before the paste, the guest sees the mode buttons disabled with the reason, the host refuses the guest's `SetMode` with a toast and the mode stays Open, packets received, zero underruns, one stream, stage `playing`, the stage bars stand at the tone's band (the fourth at least 0.8, the two lowest and three highest on the floor) with no CSS animation, a clean leave, the recording holds 440 Hz within 0.6%. `b-bars` is a close-up of the stage card while the tone plays.
- **C, the app queues a file.** The app hosts, queues a generated 660 Hz WAV three times through `enqueue_files` (the real dialog cannot be scripted), then switches to Queue mode. A folder and a missing file must come back as errors. `mosh join --queue <the WAV> --listen stage --output wav:` queues one track and records the stage. Checks: Skip is disabled until Queue mode, the queue panel marks the head on stage, the guest's track lands behind the host's next one (owners take turns), the host removes the guest's entry, Loop on the stage bar loops the head and Play again sets the next entry to ×3 (screenshots `c-repeat` and `c-again`), two Skip presses before the state comes back skip the looping track once, then (the guest gone, so its recording hears no effect) Nightcore from the stage bar shows on the stage card, its pitch set apart from its speed (unticked "Pitch moves with speed", +2 semitones) shows as "125% · pitch +2", and Slowed + reverb on the next entry shows in its row (screenshots `c-effects`, `c-effects-pitch` and `c-effects-queue`), the stage plays, the queue source is hidden from "Your audio", the owner removes the two entries left and the keyboard focus lands on the queue heading, the recording holds 660 Hz within 0.6%. Then, with the queue empty and the room still in Queue mode, the app shares a tone: it holds the stage and the card says "Queue mode: playing your audio until someone queues a song." (screenshot `c-fallback`), a queued song takes the stage back (`c-queue-back`), removing the song gives it back to the share, and with the share stopped the empty stage says what starts it. Then YouTube links, with no network: `tools_fixture` builds a folder that stands in for the yt-dlp and Deno releases on GitHub (yt-dlp's checksums signed with the engine's test key, a fake yt-dlp they list, a Deno zip and its checksum), and the debug-only `MOSH_E2E_TOOLS` points the app at it. Checks: the queue panel offers "Enable YouTube links" with the terms notice and the install commands closed, one click installs both through the real checksum and signature checks and moves focus to the paste box, Settings shows the versions, Update now finds both current, Remove deletes them from the app's folder and the button comes back. Last, the library, with a link to the same WAV on a local server (`start_web`) that logs each request. Checks: Save every download starts off and Settings turns it on, the pasted link queues, `library_add_files` lists the local WAV and refuses a folder and a missing file, the Library panel shows both songs with their sizes and the total, Queue in the panel and the same link pasted again both queue while the server saw one GET, and removing both entries deletes the saved download's file but leaves the local WAV.
- **D, the app shows what's playing.** mpv, with the mpv-mpris plugin, plays two tagged FLAC tones, each beside a `cover.jpg`. The app hosts, picks mpv in the Share dialog and turns on **Show what's playing**, then puts the share on stage. `mosh join --listen stage --output none --love` joins, prints each song it hears and loves each one. When the app shows the first song, the script sends mpv `playlist-next` over its IPC socket. When it shows the second, the script pauses mpv, and once the app shows it paused, plays it again. Then the app turns the switch off in "Your audio". Checks: the switch starts off for mpv, which is not a known music player, and turns on; the Apps tab shows the hint to keep the player at full (`d-share`); the stage card shows the title, the artist and 128 × 128 art from a `data:` URL; "Your audio" marks the share On stage with the song, and the stage bar leaves the label and song out; the stage follows the track change; paused, the stage card says Paused with the art dimmed, and the share's row in the room and "Your audio" keep the song marked Paused (`d-paused.png`); playing again shows the same song live; turning the switch off clears the song; and `mosh join` prints both songs with their art, the second once with `(paused)` and again without, then `playing: nothing`. The app also hearts the first song before its screenshot: the heart fills, `favorites.json` beside the app's identity keeps the title, artist and date, the second song's heart is empty, and Settings lists the favorite (`d-favorites`). The app, the songs' owner, shows the toast "guest loved Night Drive" (`d-loved`), `mosh join` prints `loved the song on stage`, and no love comes back to it. D needs mpv, mpv-mpris, ffmpeg, `pactl` and a session bus. A local run without them says `D: skipped`. CI requires them.
- **E, an app's own volume does not reach friends.** `pw-play` plays a tone app, `mosh-level-tone`, into the null sink, and `mosh host --publish app:mosh-level-tone` shares it. `mosh join --listen solo:0:0 --output wav:` records what a friend hears while `pw-cli set-param` sets the app's `Props` as a mixer slider does: `channelVolumes` 1.0, 0.5, 0.1, then `mute`, 3 s each, then 1.0 again for 5 s. Each step is set at its time counted from the player's start, and plays its own frequency (440 to 880 Hz), so `scripts/levels.py` finds it in a recording whatever the delay. `pw-record` records the null sink's monitor, the app's own output, which is what AudioMosh sent before it undid the app's volume. Checks: `pw-cli` set all five steps, the friend hears every unmuted step within 0.5 dB of the first and the first within 1 dB of the app at full volume, the muted one as silence, and the app's own output follows its volume, so the volume did change. `levels.py` draws `e-levels.png`, and `sox` draws `e-heard.png` when it is installed. E needs `pw-play`, `pw-record`, `pw-cli` and `pactl`. A local run without them says `E: skipped`. CI requires them.
- **F, the room presses Next.** mpv plays D's two tracks. `mosh host --publish app:mpv --show-playing --let-room-press` shares it and lets every member press its keys. `mosh join - --keys-from-stdin` reads the ticket, then keys, from a FIFO. Once it prints the first song, `scripts/presses.py` watches mpv's `playlist-pos`, `pause` and `media-title` over its IPC socket and writes `next`, `previous`, `play-pause` and `play-pause`, each again until the room answers `Done`, since the sharer announces mpv's keys a moment after it shares. It times each press from the key written to the player's change and draws `f-timeline.png`, mpv's track and play state with each press and its delay. Checks: the join hears the first song; each key is answered `Done` and moves mpv (`playlist-pos` 1, then 0, `pause` true, then false); it hears the second song; the timeline is a PNG; and the host prints no answer, since only the presser hears it. F needs what D needs plus Python's PIL, and says `F: skipped` without them.
- **G, the stage bars follow a beat.** `beat.py make` writes 60 s of beat: a kick, a 640 Hz hit and a 6 to 12 kHz hi-hat on a 125 ms grid in a fixed random pattern, with every fifth 2 s bar silent. `mosh host --mode queue --queue <the beat> --output none` plays it from its queue, and the app joins with `MOSH_E2E_OUTPUT=wav:`. `beat.js` waits for the stage to play, then reads the seven bars' on-screen heights every 15 ms for 10 s. `beat.py check` measures the recording's band levels the way the analyzer does, with no attack or fall, finds the offset where bars and input line up best, and prints the Pearson r of each bar against its band. Checks: the stage plays with the bars on, no CSS animation, and r of at least 0.8 for the bass and the treble bar. A fixed bounce like the old CSS one scores about 0.15. `g-chart.png` plots the bass, mid and treble bars over the input's levels.
- Screenshots of the lobby and the room, one pair per direction, plus A's move notice (`a-moved-settings`) and room modes (`a-solo`, `a-solo-2col`, `a-solo-2col-audio`, `a-solo-1col`, `a-solo-1col-audio`, `a-solo-1col-room`, `a-mix`, `a-elected-other`, `a-elected-me`, `a-queue-other`), B's stage card close-up (`b-bars`), C's repeat steps (`c-repeat`, `c-again`), effects steps (`c-effects`, `c-effects-pitch`, `c-effects-queue`), queue fallback steps (`c-fallback`, `c-queue-back`), YouTube links steps (`c-youtube`, `c-youtube-on`, `c-youtube-settings`) and library steps (`c-library-setting`, `c-library`, `c-library-again`), D's second song and pause (`d-song2`, `d-paused`), and G's room while the beat plays (`g-room`), checked for more than 10 colors so a blank window fails.

## Safety, enforced by the script

- **Discord.** It refuses to start while a `discord_capture` PipeWire node exists, the same test as `mosh_audio::capture::discord_share_active()`. An unreadable PipeWire counts as live. The e2e scripts check `discord_share` again inside the app. A `discord_capture` client without nodes is normal and does not block.
- **mpv is silent.** `launch_player` is the only way to start mpv. It runs mpv with `--no-config`, at volume 0, with no window, and only into a null sink: CI's `mosh-null`, or locally `mosh-verify-null`, which D or F loads with `pactl load-module module-null-sink` and unloads on exit. It refuses to start unless `pw-dump` shows that sink made by `support.null-audio-sink`.
- **E plays into a null sink only.** `launch_tone` is the only way to start E's tone app. It refuses unless `pw-dump` shows a null sink made by `support.null-audio-sink`, and while a Discord share is live, and it starts `pw-play` with `node.dont-reconnect` and `node.dont-fallback`, so the tone never moves to another sink, and under a 40 s `timeout`. Locally E loads the same `mosh-verify-null` as D. WirePlumber saves a stream's volume under its `media.role` first and restores it on the next run. `pw-play`'s default role is Music, which the owner's own players share, so the tone has the role `mosh-level-tone` and E's steps change no other app's saved volume. E still ends the tone at full volume and unmuted.
- **No sound.** Without an output, the app (`MOSH_E2E_OUTPUT` unset) and the `mosh` CLI (`--output` unset) both default to a real audio device. So the script starts them only through `launch_app` and `launch_mosh`, which take the output as a required argument and refuse anything but `none` or `wav:<path>`. A new journey must use them.
- **No secrets.** Ticket lines on stdout go through `strip` into `target/verify/.secret/` (mode 700), logs show `<redacted>`, and the directory is deleted on exit. The join script is generated there with the ticket and deleted too. The last check greps `target/verify` for any `mosh1...` or `mosh2...` ticket, which covers deep links and page links too, since they carry the ticket. Never `set -x` the script and never echo a ticket.

- **App data.** The app runs with `XDG_DATA_HOME=target/verify/xdg`, cleared at run start, so the WebKit profile (the saved name) never touches the owner's `~/.local/share/dev.audiomosh.desktop/`.
- **Display.** No Xvfb is installed on the dev machine, so test windows open on the owner's live desktop (`:1`, or `VERIFY_DISPLAY`). A Discord video share would show them. `import -window AudioMosh` can also capture another AudioMosh window. CI runs on its own Xvfb, below.

## In CI: the proof gallery

Every PR and every push to `main` runs the `proof` job of `.github/workflows/ci.yml`. It downloads the debug app and `mosh` that `build-app` built, and runs `scripts/ci.sh` inside `dbus-run-session`. `ci.sh` refuses to run outside CI. It starts a private PipeWire whose only sink is the null sink `mosh-null`, made the default, and Xvfb `:99` at the window's 1100x720, then runs `VERIFY_CI=1 verify.sh`.

`VERIFY_CI=1` changes three things and no guard. It skips the build and refuses when `target/debug/mosh` or `audiomosh-app` is missing. Doctor also requires `ffmpeg` and `mosh-null` as the default sink. Each journey is recorded with `ffmpeg -f x11grab` into `target/verify/<a|b|c|d|g>.mkv`, and G's stage card alone at 20 frames a second into `g-bars.mkv`. The Discord guard, the `none` or `wav:` output rule, ticket stripping, the final ticket grep and `XDG_DATA_HOME` run as they do locally.

`ci.sh` then writes the gallery to `target/verify/proof/`:

- per journey the lobby and room screenshots (C has no lobby: its room is `c-queue.png`), and the extra images `SHOTS` lists (A's move notice and room modes, B's stage bars, C's repeat, effects, queue fallback, YouTube links and Library panel steps, D's share sheet, second song and pause, E's level chart and spectrogram, G's room and chart), metadata stripped
- the close-ups `CLIPS` lists as GIFs at the first frame rate that fits: G's stage card at 20 frames a second (`g-bars.gif`)
- `<j>.gif`: the recording in real time, two-pass `palettegen`/`paletteuse`, at most 5 MB. It drops from 8 frames per second down to 2 to fit, never the size, so the scan reads its text at the size the canary proves
- `<j>-spec.png`: `sox` spectrogram from 0 to 2 kHz of the recorded WAV, with `tone.py`'s line as caption, and `<j>-wave.png` from `showwavespic`
- `checks.txt`: the report without its header line, which names the checkout's path
- `proof.json`: the manifest, completed with URLs by `.github/scripts/proof.sh prepare`, which also writes `comment.md`

`.github/scripts/proof-scan.sh` must pass before anything leaves the runner. It greps every file, binaries included, for ticket text and local paths, and OCRs every PNG and every distinct GIF frame. It first OCRs 18 fixed canaries, three fake tickets that together hold every base32 character, at 12, 13 and 14 px in both dark on light and light on dark, and fails unless it reads every one, so a broken OCR fails the scan. The OCR is a backstop, not a guarantee: it splits about one random ticket rendering in five into words, which the ticket pattern does not match, and the canaries are strings it reads. The pictures cannot show a ticket in the first place: the app never renders a ticket or a link (the host copies links straight to the clipboard), and `join.js` pastes only into a masked password field and stops otherwise (`B the ticket field masks the pasted ticket`). Then `proof.sh publish` pushes the gallery to the orphan branch `proof` and edits the PR's sticky comment. `docs/releasing.md` (Proof galleries) covers the branch, the comment and their limits.

`ci.sh gallery` rebuilds only the gallery from an existing `target/verify` and starts nothing. A new journey needs a line in `ci.sh`'s `JOURNEYS`, and `rec_start`/`rec_stop` around its app in `verify.sh`. A new screenshot past the lobby and the room needs a line in `SHOTS`, and a close-up recording a line in `CLIPS`.

`proof.json`, about 2.5 KB, is what tools read instead of the images:

```json
{"v":1,"pr":46,"commit":"abc1234","result":"RESULT OK","base":"https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/pr-46/abc1234/",
 "before":"https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/main/def5678/","run":"https://github.com/.../actions/runs/1",
 "journeys":[{"id":"A","what":"app hosts and shares a 523 Hz tone, mosh join records it","pass":true,"hz":523,"freq":523.0,"rms":0.212,"purity":1.0,
   "files":[["a-lobby.png","lobby as the app opens"],["a-room.png","room while the tone plays"],["a.gif","recording of the whole journey"],["a-spec.png","..."],["a-wave.png","..."]]}]}
```

A file's URL is `base` plus its name. `pr` is null on `main`, and `before` is null until `main` has a gallery.

## Show and tell

Every PR that changes what a user sees or hears shows it in its body, in `## Show and tell`, right after `## Why`. That is the bar in `AGENTS.md` (Workflow), and `.github/pull_request_template.md` has the section. Two or three sentences say what is new and why. A fenced `show` block declares what proves it, one line each:

````markdown
```show
b-bars: the stage card while mosh host plays 440 Hz: the bars stand at the tone's band
c.gif: the whole queue journey, with the loop pressed on the stage bar
mermaid: how a knock reaches the host
```
````

- `<file>: <caption>` names a file of this PR's gallery: the journey's letter, dashed words, then `.png`, `.gif`, `.webp`, `.webm` or `.svg`, with `.png` when left out. Today the gallery makes `.png` and `.gif`: the lobby and room shots, each `SHOTS` entry, each `CLIPS` GIF, `<j>.gif`, `<j>-spec.png` and `<j>-wave.png`. The proof comment lists them all, and so does `proof.json`.
- `mermaid: <caption>` declares a ```` ```mermaid ```` block in the same section, which GitHub draws itself. No file needed.
- `none: <reason>` alone, for a refactor, CI or docs that nobody sees or hears.
- The caption says what to look at, and for a chart its measured number, such as `440 Hz heard, purity 1.0`. Up to 12 lines.

Pick the format by what it shows. This is how a PR body showed each one from a `raw.githubusercontent.com/.../proof/...` URL on 2026-12-08 (#85). GitHub links raw URLs directly, with no camo proxy, and raw serves each by its extension:

| Format | Served as | In a PR body or comment | Use it for |
|---|---|---|---|
| `.png` | `image/png` | shows | a still of the exact screen, the default |
| `.webp` | `image/webp` | shows, and an animated one moves | a short animation of one step, far smaller than a GIF |
| `.gif` | `image/gif` | shows and moves | an animation where WebP will not do |
| `.svg` | `image/svg+xml` | shows as an `<img>`; give it a width | a measured chart or a diagram |
| `.webm` | `audio/webm` | does not play: `<video>` is stripped, `<img>` is broken, a bare URL is a link | a long recording, linked, with a `.webp` or `.gif` of it shown beside it |
| `mermaid` | no file | GitHub draws it | a flow or state diagram, in a ```` ```mermaid ```` block of the section |

The `show-and-tell` job of `.github/workflows/show-and-tell.yml` runs on every PR and on every edit of its body. It fails when the PR changes code under `app/src`, `app/src-tauri/src` or `crates/*/src` (not `*.test.ts` and not test folders) and the body declares nothing, and on any malformed `show` block. Its log says what to add. `.github/scripts/show-and-tell.cjs` parses the body as untrusted input: it never runs it or echoes it.

**Adding a shot for your change.** The shot should show the exact screen of the change, scripted by a journey. In the journey's e2e script, bring the screen up, report a line such as `REPEAT_SHOWN`, and wait about 2.5 s. In `verify.sh`, add `wait_for 60 has_line "$log" REPEAT_SHOWN && shot c-repeat` at the matching point. In `ci.sh`, add a `SHOTS` line (`"C c-repeat <what it shows>"`). For behavior with no screen, point at the measured files, `<j>-spec.png` and `<j>-wave.png`, with `tone.py`'s numbers in the caption.

**Pasting the images.** Once the proof comment is up, paste the declared files under the block, from the proof branch:

```markdown
| main `d9cff10` | this PR `d6a3f10` |
|---|---|
| <img src="https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/main/d9cff10/b-room.png" width="400"> | <img src="https://raw.githubusercontent.com/OneEyeTurner/AudioMosh/proof/pr-78/d6a3f10/b-bars.png" width="400"> |
```

The PR's folder is `pr-<N>/<short sha>/`, the comment's "all files" link. main's is the comment's before, `proof.json`'s `before`. Write a shot main lacks as new, with no before. Paste `raw.githubusercontent.com/<owner>/<repo>/proof/...` URLs (or github.com `raw` or `blob` URLs of the branch `proof`), so `publish` can find them. Each publish keeps the newest gallery of every open PR whole. Of older galleries, and after the merge, it keeps only the files a PR body links, up to 24 files and 16 MB per body, so pasted images outlive later pushes. Paste again only to show a newer gallery.

## Doctor

`verify.sh doctor` checks tools, the X socket and the Discord guard. Run it first when a run fails before building.

## Driving the app yourself

The debug hook, from `app/src-tauri/src/e2e.rs`: `MOSH_E2E_SCRIPT=<file>` runs a JavaScript file in the webview, `e2e_report` prints `E2E <line>` and `EXIT <code>` exits the app, `MOSH_E2E_OUTPUT` sets the output, `MOSH_IDENTITY` picks a key file so two instances run side by side (AudioMosh's yt-dlp and Deno then live in `<key>.tools`), `MOSH_E2E_TOOLS=<absolute dir>` replaces GitHub with a folder laid out as `tools_fixture` makes it and ignores any yt-dlp installed on the machine. `MOSH_E2E_MOVED=1` makes `update_info` answer as AudioMosh Dev's last build, so the move notice shows. Scripts are `scripts/e2e/lib.js` (helpers: `wait`, `click`, `type` by `data-testid`) plus `host.js` or `join.js`. To add a journey, write a new script and call it from `verify.sh` the same way. Use `data-testid` handles, never coordinates.

The script builds the app through the Tauri CLI (`npm --prefix app run tauri build -- --debug --no-bundle`), the way CI's `build-app` job does. The CLI builds the frontend and embeds `app/dist`, and it fails when an npm package and its Rust crate differ in minor version, such as `@tauri-apps/plugin-dialog` and `tauri-plugin-dialog`. A plain `cargo build` skips that check, and without `--features tauri/custom-protocol` it points the window at `localhost:1420`, so the lobby never appears.

## Failure triage

- `no Discord share live` fails: a share is on. Stop it, do not bypass the guard.
- A lobby wait times out: read `a-app.err` or `b-app.err`, check `build.log`.
- `mosh join` or the app never connects: read `a-join.err`, `b-host.err`. The CLI peers use `--relays disabled`, so they need a direct path on localhost.
- Tone fails: `tone.py` prints frequency, RMS and purity. `min_rms_1s` is the quietest whole second of the window and must clear 0.01, so a tone that stops or only bursts fails. Low means silence reached the WAV. The frequency may sit up to 0.5% off, because drift correction resamples by up to 0.5% while it steers the queue fill, so `tone.py` allows 0.6%. Off by 8 to 9% means a wrong sample rate, such as 44.1 kHz played at 48 kHz. `python3 -I scripts/test_tone.py` tests the check.

## Cleanup

The script kills only the PIDs it started and deletes the secret directory on any exit. If you kill it with SIGKILL, remove `target/verify/.secret` by hand. Evidence is deleted only when the next run starts, never by `doctor`.

## Features

See `features/README.md` for the maintained feature map and what this run does not cover.
