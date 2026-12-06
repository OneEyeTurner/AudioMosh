---
name: verify
description: Prove AudioMosh host, join, share and hear on the Linux dev machine. Builds the Tauri app and the `mosh` CLI, drives the real app window through the debug e2e hook against a `mosh` peer in all three journeys, measures the tones, and screenshots the window. Use after any change to the app, engine, audio or CLI, and before a PR.
---

# Verify AudioMosh

One command runs everything. It needs Linux with PipeWire, an X display (`:1`, or set `VERIFY_DISPLAY`), `python3` with numpy, and ImageMagick (`import`, `identify`).

```bash
.claude/skills/verify/scripts/verify.sh          # build, run both directions, print the report (about 1 min when built, see below)
.claude/skills/verify/scripts/verify.sh doctor   # read-only checks, writes only target/verify/doctor.txt
```

Run it from the worktree you changed. The script takes the repo from the current directory, prints it as `root` in the report header, and refuses when it is not the script's own repo. A fresh worktree compiles Tauri and iroh first, which takes many minutes: give the command a 10-minute timeout or run it in the background. Outputs land in `target/verify/` and survive the run. Exit 0 means every check passed. `report.txt` there holds the same lines the script prints.

## What it proves

- **A, the app hosts and shares.** The app window hosts, shares `tone:523` from the Share dialog, and `mosh join --listen solo:0:0 --output wav:` records it. Checks: share is `live`, the guest appears, the app sent packets, the recording holds 523 Hz within 1 Hz.
- **B, the app joins.** `mosh host --publish tone:440 --output none` hosts, the app joins from the lobby with `MOSH_E2E_OUTPUT=wav:`. Checks: the guest sees the mode buttons disabled with the reason, the host refuses the guest's `SetMode` with a toast and the mode stays Open, packets received, zero underruns, one stream, stage `playing`, a clean leave, the recording holds 440 Hz within 1 Hz.
- **C, the app queues a file.** The app hosts, queues a generated 660 Hz WAV three times through `enqueue_files` (the real dialog cannot be scripted), then switches to Queue mode. A folder and a missing file must come back as errors. `mosh join --queue <the WAV> --listen stage --output wav:` queues one track and records the stage. Checks: Skip is disabled until Queue mode, the queue panel marks the head on stage, the guest's track lands behind the host's next one (owners take turns), the host removes the guest's entry, two Skip presses before the state comes back skip one track, the stage plays, the queue source is hidden from "Your audio", the owner removes the two entries left and the keyboard focus lands on the queue heading, the recording holds 660 Hz within 1 Hz.
- Screenshots of the lobby and the room, one pair per direction, checked for more than 10 colors so a blank window fails.

## Safety, enforced by the script

- **Discord.** It refuses to start while a `discord_capture` PipeWire node exists, the same test as `mosh_audio::capture::discord_share_active()`. An unreadable PipeWire counts as live. The e2e scripts check `discord_share` again inside the app. A `discord_capture` client without nodes is normal and does not block.
- **No sound.** Without an output, the app (`MOSH_E2E_OUTPUT` unset) and the `mosh` CLI (`--output` unset) both default to a real audio device. So the script starts them only through `launch_app` and `launch_mosh`, which take the output as a required argument and refuse anything but `none` or `wav:<path>`. A new journey must use them.
- **No secrets.** Ticket lines on stdout go through `strip` into `target/verify/.secret/` (mode 700), logs show `<redacted>`, and the directory is deleted on exit. The join script is generated there with the ticket and deleted too. The last check greps `target/verify` for any `mosh1...` string. Never `set -x` the script and never echo a ticket.

- **App data.** The app runs with `XDG_DATA_HOME=target/verify/xdg`, cleared at run start, so the WebKit profile (the saved name) never touches the owner's `~/.local/share/dev.audiomosh.desktop/`.
- **Display.** No Xvfb is installed, so test windows open on the owner's live desktop (`:1`, or `VERIFY_DISPLAY`). A Discord video share would show them. `import -window AudioMosh` can also capture another AudioMosh window.

## Doctor

`verify.sh doctor` checks tools, the X socket and the Discord guard. Run it first when a run fails before building.

## Driving the app yourself

The debug hook, from `app/src-tauri/src/e2e.rs`: `MOSH_E2E_SCRIPT=<file>` runs a JavaScript file in the webview, `e2e_report` prints `E2E <line>` and `EXIT <code>` exits the app, `MOSH_E2E_OUTPUT` sets the output, `MOSH_IDENTITY` picks a key file so two instances run side by side. Scripts are `scripts/e2e/lib.js` (helpers: `wait`, `click`, `type` by `data-testid`) plus `host.js` or `join.js`. To add a journey, write a new script and call it from `verify.sh` the same way. Use `data-testid` handles, never coordinates.

The script builds the app through the Tauri CLI (`npm --prefix app run tauri build -- --debug --no-bundle`), the way CI's `build-app` job does. The CLI builds the frontend and embeds `app/dist`, and it fails when an npm package and its Rust crate differ in minor version, such as `@tauri-apps/plugin-dialog` and `tauri-plugin-dialog`. A plain `cargo build` skips that check, and without `--features tauri/custom-protocol` it points the window at `localhost:1420`, so the lobby never appears.

## Failure triage

- `no Discord share live` fails: a share is on. Stop it, do not bypass the guard.
- A lobby wait times out: read `a-app.err` or `b-app.err`, check `build.log`.
- `mosh join` or the app never connects: read `a-join.err`, `b-host.err`. The CLI peers use `--relays disabled`, so they need a direct path on localhost.
- Tone fails: `tone.py` prints frequency, RMS and purity. `min_rms_1s` is the quietest whole second of the window and must clear 0.01, so a tone that stops or only bursts fails. Low means silence reached the WAV.

## Cleanup

The script kills only the PIDs it started and deletes the secret directory on any exit. If you kill it with SIGKILL, remove `target/verify/.secret` by hand. Evidence is deleted only when the next run starts, never by `doctor`.

## Features

See `features/README.md` for the maintained feature map and what this run does not cover.
