---
name: verify
description: Prove AudioMosh host, join, share and hear on the Linux dev machine. Builds the Tauri app and the `mosh` CLI, drives the real app window through the debug e2e hook against a `mosh` peer in both directions, measures the 440 Hz tone, and screenshots the window. Use after any change to the app, engine, audio or CLI, and before a PR.
---

# Verify AudioMosh

One command runs everything. It needs Linux with PipeWire, an X display (`:1`, or set `VERIFY_DISPLAY`), `python3` with numpy, and ImageMagick (`import`, `identify`).

```bash
.claude/skills/verify/scripts/verify.sh          # build, run both directions, print the report (about 1 min)
.claude/skills/verify/scripts/verify.sh doctor   # read-only checks only
```

Run it from the worktree you changed. Outputs land in that worktree's `target/verify/` and survive the run. Exit 0 means every check passed. `report.txt` there holds the same lines the script prints.

## What it proves

- **A, the app hosts and shares.** The app window hosts, shares `tone:440` from the Share dialog, and `mosh join --listen solo:0:0 --output wav:` records it. Checks: share is `live`, the guest appears, the app sent packets, the recording holds 440 Hz within 1 Hz.
- **B, the app joins.** `mosh host --publish tone:440 --output none` hosts, the app joins from the lobby with `MOSH_E2E_OUTPUT=wav:`. Checks: packets received, zero underruns, one stream, stage `playing`, a clean leave, the recording holds 440 Hz within 1 Hz.
- Screenshots of the lobby and the room, one pair per direction, checked for more than 10 colors so a blank window fails.

## Safety, enforced by the script

- **Discord.** It refuses to start while a `discord_capture` PipeWire node exists, the same test as `mosh_audio::capture::discord_share_active()`. An unreadable PipeWire counts as live. The e2e scripts check `discord_share` again inside the app. A `discord_capture` client without nodes is normal and does not block.
- **No sound.** The app output is `none` or `wav:`, the CLI output is `none` or `wav:`. Nothing opens a real device. Do not add a `device` output.
- **No secrets.** Ticket lines on stdout go through `strip` into `target/verify/.secret/` (mode 700), logs show `<redacted>`, and the directory is deleted on exit. The join script is generated there with the ticket and deleted too. The last check greps `target/verify` for any `mosh1...` string. Never `set -x` the script and never echo a ticket.

## Doctor

`verify.sh doctor` checks tools, the X socket and the Discord guard. Run it first when a run fails before building.

## Driving the app yourself

The debug hook, from `app/src-tauri/src/e2e.rs`: `MOSH_E2E_SCRIPT=<file>` runs a JavaScript file in the webview, `e2e_report` prints `E2E <line>` and `EXIT <code>` exits the app, `MOSH_E2E_OUTPUT` sets the output, `MOSH_IDENTITY` picks a key file so two instances run side by side. Scripts are `scripts/e2e/lib.js` (helpers: `wait`, `click`, `type` by `data-testid`) plus `host.js` or `join.js`. To add a journey, write a new script and call it from `verify.sh` the same way. Use `data-testid` handles, never coordinates.

The debug binary embeds `app/dist` only when built with `--features tauri/custom-protocol`, which the script does. A plain build points the window at `localhost:1420` and the lobby never appears.

## Failure triage

- `no Discord share live` fails: a share is on. Stop it, do not bypass the guard.
- A lobby wait times out: read `a-app.err` or `b-app.err`, check `build.log`.
- `mosh join` or the app never connects: read `a-join.err`, `b-host.err`. The CLI peers use `--relays disabled`, so they need a direct path on localhost.
- Tone fails: `tone.py` prints frequency, RMS and purity. Low RMS means silence reached the WAV.

## Cleanup

The script kills only the PIDs it started and deletes the secret directory on any exit. If you kill it with SIGKILL, remove `target/verify/.secret` by hand. Evidence is never deleted until the next run starts.

## Features

See `features/README.md` for the maintained feature map and what this run does not cover.
