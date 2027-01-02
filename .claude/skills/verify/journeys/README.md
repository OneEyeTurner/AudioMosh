# Journeys in their own folders

A journey in `journeys/<name>/` registers from its folder. `scripts/verify.sh` runs each folder after the lettered journeys, and `scripts/ci.sh` puts the folder's files in the proof gallery. A PR that adds a journey adds one folder and changes no list in `verify.sh`, `ci.sh` or `SKILL.md`, so two such PRs merge without a conflict.

Journeys A to T still live in the lists of `verify.sh` and `ci.sh`. Add no journey there.

## Add a journey

1. Pick a name. A name is a letter, then 1 to 23 of `a` to `z` and `0` to `9`, with no dash. Use a word such as `transfer`, not the next letter. A one-letter name belongs to a lettered journey.
2. Create `journeys/<name>/` with `run.sh`, `gallery` and `README.md`, as the sections below describe. Put the journey's e2e script and its Python check in the same folder.
3. Start the name of every file the journey writes with `<name>-`, such as `transfer-menu.png` and `transfer-app.log`. The whole recording is `<name>.mkv`.
4. Run `scripts/test_journeys.sh`. It reads every folder's name and `gallery` without the app. Then run `scripts/verify.sh`.
5. In the PR's `show` block, name a file as the gallery does: `transfer-menu: the guest's host menu`.

Two PRs that pick one name both add `journeys/<name>/run.sh`. Git reports `CONFLICT (add/add)` when the second PR merges, and that PR takes another name. No claim on the "In-flight work" issue is needed.

A journey must pass when it runs alone. Read no file that another journey writes.

### `run.sh`

`run.sh` defines `run()`, and functions of its own if it needs them. `verify.sh` sources the file, then calls `run`. A command outside a function that writes to stderr stops the journey from loading.

`run` uses the helpers of `verify.sh`: `say`, `check`, `wait_for`, `has_line`, `has_file`, `launch_app`, `launch_mosh`, `shot`, `rec_start`, `rec_stop`, `tone` and the others above `# Run A` in that file. `$JDIR` is the journey's folder, `$OUT` is `target/verify`, `$SECRET` holds tickets and keys, and `$E2E` holds `lib.js`.

`pipe <name> [ticket]` is the one helper that only a folder journey uses. It makes the fifo `$OUT/<name>.fifo` and starts `strip` on it. A child that writes its stdout to the fifo gets its lines in `$OUT/<name>.log`, and its ticket in `$SECRET/<ticket>.ticket`, never in a log. Without `[ticket]`, the ticket file takes the journey's name.

```bash
# transfer: the app hands the room to a mosh peer and stays in it as a guest.
run() {
  say "--- transfer: the app hands the room to a mosh peer"
  local log=$OUT/transfer-app.log
  pipe transfer-app               # the app's ticket goes to $SECRET/transfer.ticket
  pipe transfer-join transfer-new # the peer's own ticket goes to $SECRET/transfer-new.ticket
  cat "$E2E/lib.js" "$JDIR/transfer.js" >"$OUT/transfer-script.js"
  rec_start transfer
  launch_app none "$OUT/transfer-script.js" "$SECRET/transfer-app.key" "$OUT/transfer-app.fifo" "$OUT/transfer-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/transfer.ticket"; check "transfer app hosted (ticket issued)" $?
  wait_for 60 has_line "$log" MENU && shot transfer-menu
  wait "$app"; local rc=$?
  rec_stop
  check "transfer app exit 0" "$rc" "exit $rc"
}
```

Start every process that can make a sound through its helper:

- Start the app through `launch_app` and `mosh` through `launch_mosh`, with the output `none` or `wav:<path>`.
- Start mpv through `launch_player` and `pw-play` through `launch_tone`. Each plays into a null sink only, and refuses while a Discord share with audio is live. Call `media_sink "$JOURNEY" || return` first. It sets `MEDIA_SINK` to that null sink and `MPV_DIR` to the folder for mpv's IPC socket.
- mpv starts at volume 0. Turn it up through `loud_player` only, and back down through `quiet_player`. The mpv rule in `SKILL.md` says what the two check.

A journey never starts a player, `"$APP"` or `"$MOSH"` itself. Each helper adds the process to `PIDS`, so the process stops when `verify.sh` exits. The safety rules in `SKILL.md` hold for every journey.

Leave the EXIT trap to `verify.sh`, whose trap stops those processes and deletes `$SECRET`. Delete a temp file at the end of `run` instead. Declare each variable of `run` with `local`, and set no variable of `verify.sh` such as `JOURNEY`, `FAILS` or `OUT`.

### `gallery`

`gallery` lists what the proof gallery shows for the journey, one entry on a line. A blank line or a line that starts with `#` is skipped.

```
what  the app hands the room to a mosh peer from its host menu and stays in it as a guest
tone  330 transfer-heard.wav
shot  transfer-menu the guest's host menu: Make host now alone
clip  transfer-close 20,15,10 the stage card as the host changes
```

| Line | Fields | The gallery gets |
|---|---|---|
| `what` | the journey in one sentence | the journey's heading. Required, once |
| `tone` | the frequency in Hz, then the WAV that recorded it | `<name>-spec.png` and `<name>-wave.png`, with what `tone.py` measured. At most once |
| `shot` | a screenshot's name, then its caption | `<shot>.png` |
| `clip` | a close-up recording's name, the frame rates to try, then its caption | `<clip>.gif`, at the first frame rate that fits 5 MB |

`<name>-lobby.png` and `<name>.gif`, the whole recording, are in the gallery without a line. The proof comment shows a before and after for a shot named `<name>-room`.

### `README.md`

The journey's `README.md` says what the journey proves: each step, the checks that judge it, and the files it leaves. For a lettered journey that text is its bullet under "What it proves" in `SKILL.md`.

### Tests

`.github/workflows/ci.yml` runs each `journeys/*/test_*.py` with `python3 -I` before the journeys. Put the test of a journey's Python check beside the check.

## What the scripts refuse

- **A second definition of a helper.** The functions of `verify.sh` are read-only once the first folder loads. A `run.sh` that defines `shot`, or any other helper, fails the check `<name> loads from journeys/<name>`, and its `run` never runs. The check's detail names the file and the line.
- **Another journey's name.** `pipe`, `shot`, `crop_card`, `crop_box`, `rec_start`, `rec_card`, `rec_window` and `clip` fail a check and write nothing when the name is not the journey's name or `<name>-` and more. A `gallery` line with such a name stops the journey from loading, and `ci.sh` leaves the line out.
- **A folder that is not a journey.** A folder with another kind of name, or without `run.sh`, `gallery` or `README.md`, fails a check.
- **A link.** The folder and every file in it are the journey's own. `verify.sh` sources nothing through a symlink. A linked `journeys/`, journey folder, `run.sh`, `gallery` or `README.md` fails a check. A linked `journeys/` runs no journey, and `ci.sh` lists none from it. `test_journeys.sh` fails for a symlink anywhere under `journeys/`, so CI runs no linked `test_*.py`.
- **A player started directly.** `test_journeys.sh` fails for a line of a `journeys/*/*.sh` that starts `mpv`, `pw-play`, `pw-cat`, `paplay`, `aplay`, `ffplay`, `"$APP"` or `"$MOSH"` itself, and names the file and the line.
- **mpv turned up directly.** `test_journeys.sh` fails for a line of a `journeys/*/*.sh` that sets or adds to mpv's `volume` or `ao-volume` itself, and names the file and the line.
- **An EXIT trap.** A `trap` on EXIT in the journey's main shell is refused as it runs. It fails the check `<name> leaves the EXIT trap to verify.sh`, and the trap stays `cleanup`. A trap that a subshell sets for itself is fine. `test_journeys.sh` fails for a line of a `journeys/*/*.sh` that calls `builtin trap` or `command trap`, and names the file and the line.

`verify.sh` writes how many checks each folder journey failed to `target/verify/journeys.tsv`, and `ci.sh` takes the journey's `pass` in `proof.json` from that file. So a check counts for its journey whatever the check is called. Still start each check's name with the journey's name, so a reader of the report can tell the journeys apart.

## Move an open PR's journey into a folder

A PR that adds a lettered journey conflicts with every other such PR in the lists. Move the journey when you next rebase:

1. Move the `run_<x>` function to `journeys/<name>/run.sh` as `run()`. Change the letter at the start of its file names to the name.
2. Delete its entries from the `mkfifo` list, the `strip` lines and the call list at the end of `verify.sh`. Add its `pipe` lines to `run`.
3. Move its `JOURNEYS`, `SHOTS` and `CLIPS` lines from `ci.sh` to `gallery`. Its room shot becomes a `shot` line with a caption of its own.
4. Move its `SKILL.md` bullet to `journeys/<name>/README.md`, and its e2e script and Python check into the folder.

After that, the PR changes `verify.sh`, `ci.sh` and `SKILL.md` only where it changes another journey.
