#!/usr/bin/env bash
# verify.sh [doctor|run]
#   doctor  read-only: tools, display, Discord share. Writes only target/verify/doctor.txt.
#   run     doctor, build, then journeys A to D, G, H, J, L and P against a `mosh` peer, E and F between
#           two `mosh` peers, I, N and R between the app and two `mosh` peers, S between the app and three,
#           T between the app and 15, K with the app alone, M as the app hands the room to a `mosh`
#           peer, O against this build's `mosh` and the last stable one, and Q against the last stable
#           `mosh` alone. Default.
# Outputs go to <worktree>/target/verify/. Exit 0 only if every check passed.
# Sound never plays: launch_app and launch_mosh refuse any output but `none` or `wav:<path>`,
# launch_player plays mpv at volume 0 into a null sink only, and only loud_player turns it up, for D's
# beat, after a second Discord check. launch_tone plays into a null sink only.
# Run it from the worktree you changed: ROOT is the current directory's repo and must be this script's repo.
# No invite reaches a log: `strip` moves every ticket line into $SECRET.
# VERIFY_CI=1 is the proof job in CI (ci.sh): it skips the build and uses the binaries in target/debug,
# requires the null sink as the default sink, and records each journey from the Xvfb display. Every
# other guard runs as before. Unset, the script behaves as it always has.
# A journey can also live in its own folder, ../journeys/<name>/. Those run after the lettered ones
# (../journeys/README.md).
set -uo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git rev-parse --show-toplevel) || exit 1
[ "$ROOT" = "$(git -C "$HERE" rev-parse --show-toplevel)" ] ||
  { echo "refusing: the current directory is in $ROOT but this script belongs to another repo; cd to the worktree that holds it" >&2; exit 1; }
OUT=$ROOT/target/verify
SECRET=$OUT/.secret
MOSH=$ROOT/target/debug/mosh
APP=$ROOT/target/debug/audiomosh-app
# Renders test signals through the queue's effects chain, offline. It plays nothing.
FX=$ROOT/target/debug/examples/effects_proof
E2E=$HERE/e2e
DISP=${VERIFY_DISPLAY:-:1}
# XDG_DATA_HOME keeps the WebKit profile (localStorage) out of the owner's ~/.local/share/dev.audiomosh.desktop.
# NO_PROXY keeps C's link to the local server (start_web) off a proxy the shell may name.
LOOPBACK="127.0.0.1,localhost"
APP_ENV=(GDK_BACKEND=x11 "DISPLAY=$DISP" WEBKIT_DISABLE_DMABUF_RENDERER=1 "XDG_DATA_HOME=$OUT/xdg"
  "NO_PROXY=$LOOPBACK${NO_PROXY:+,$NO_PROXY}" "no_proxy=$LOOPBACK${no_proxy:+,$no_proxy}")
REPORT=$OUT/report.txt
CI_MODE=${VERIFY_CI:-}
# The window's size in tauri.conf.json, which is also ci.sh's Xvfb screen, so a recording holds only the window.
REC_SIZE=1100x720
REC_PID=
# The null sink a local run of D and E loads with pactl, unloaded on exit. CI's mosh-null is ci.sh's.
NULL_MODULE=
MEDIA_SINK= # the null sink mpv plays into, once media_sink found or loaded it
MPV_DIR= # holds mpv's IPC socket, short enough for the 108-byte limit
PIDS=()
PLAYERS=() # mpv and E's tone app: cleanup ends them before it unloads their null sink
FAILS=0

say() { printf '%s\n' "$*" | tee -a "$REPORT"; }
check() { # check <name> <0|1 pass> [detail]
  if [ "$2" = 0 ]; then say "PASS $1${3:+: $3}"; else say "FAIL $1${3:+: $3}"; FAILS=$((FAILS + 1)); fi
}

app_errors_to_job_log() { # app_errors_to_job_log <rc> <app stderr>
  [ "$1" = 0 ] && return 0
  grep -E 'panicked|ERROR|WARN' "$2" 2>/dev/null | tail -n 20 | sed 's/^/  app: /' >&2
}

# True while a player cleanup signalled is still alive.
players_alive() {
  local p
  for p in "${PLAYERS[@]:-}"; do [ -n "$p" ] && kill -0 "$p" 2>/dev/null && return 0; done
  return 1
}
# Waits up to 2 s for the players to exit, kills any left with SIGKILL, and waits up to 1 s more.
# Returns 1 if one is still alive.
end_players() {
  local i p
  for ((i = 0; i < 40; i++)); do players_alive || return 0; sleep 0.05; done
  for p in "${PLAYERS[@]:-}"; do [ -n "$p" ] && kill -KILL "$p" 2>/dev/null; done
  for ((i = 0; i < 20; i++)); do players_alive || return 0; sleep 0.05; done
  return 1
}

# mpv goes to volume 0 first, then every child gets SIGTERM. Unloading a null sink while a stream
# still plays into it would let WirePlumber move that stream to the default output, so the module
# is unloaded only once every player is gone, and stays loaded if one outlives SIGKILL.
cleanup() {
  local p s
  if [ -n "$MPV_DIR" ]; then
    for s in "$MPV_DIR"/*; do [ -S "$s" ] && mpv_quiet "$s"; done
  fi
  for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
  if [ -n "$NULL_MODULE" ]; then
    if end_players; then
      pactl unload-module "$NULL_MODULE" 2>/dev/null
    else
      echo "a player outlived SIGKILL, so the null sink $MEDIA_SINK stays loaded" >&2
    fi
    NULL_MODULE=
  fi
  if [ -n "$MPV_DIR" ]; then rm -r -f -- "$MPV_DIR"; MPV_DIR=; fi
  rm -r -f -- "$SECRET"
}
trap cleanup EXIT

# Moves the ticket line of a child's stdout into a private file and logs a redacted line.
strip() { # strip <ticket file> <log>
  local line t
  while IFS= read -r line; do
    case $line in
      "E2E TICKET "*) t=${line#E2E TICKET }; echo "E2E TICKET <redacted>" >>"$2" ;;
      "ticket: "*) t=${line#ticket: }; echo "ticket: <redacted>" >>"$2" ;;
      *) echo "$line" >>"$2"; continue ;;
    esac
    printf '%s\n' "$t" >"$1.tmp" && mv "$1.tmp" "$1"
  done
}

# Every object pw-dump shows, as one JSON array. Fails when PipeWire cannot be read (pwdump.py).
pw_objects() { timeout 10 pw-dump 2>/dev/null | python3 -I "$HERE/pwdump.py"; }

# True when a Discord share with audio is live, or when PipeWire cannot be read (fail closed).
# Same test as mosh_audio::capture::discord_share_active: a node named discord_capture.
discord_live() {
  local n
  n=$(pw_objects | python3 -c '
import json, sys
d = json.load(sys.stdin)
print(sum(1 for o in d if o.get("type") == "PipeWire:Interface:Node"
          and o.get("info", {}).get("props", {}).get("node.name") == "discord_capture"))') || return 0
  [ "$n" != 0 ]
}

doctor() {
  local t
  for t in cargo npm python3 pw-dump import identify montage node; do
    command -v "$t" >/dev/null; check "tool $t" $?
  done
  # saucer-looks.mjs imports the app's .ts modules, which node runs by stripping their types (22.6 and later).
  node -e 'const [a, b] = process.versions.node.split(".").map(Number); process.exit(a > 22 || (a === 22 && b >= 6) ? 0 : 1)' 2>/dev/null
  check "node 22.6 or later, to run the app's .ts modules" $? "$(node --version 2>/dev/null)"
  # -I as tone.py and effects_proof.py run: a numpy only in the user's site-packages does not count.
  python3 -I -c 'import numpy' 2>/dev/null; check "python numpy" $?
  if [ -n "$CI_MODE" ]; then
    command -v ffmpeg >/dev/null; check "tool ffmpeg" $?
    # D's and E's player. A local run skips D and E without them.
    command -v mpv >/dev/null && [ -n "$(mpris_plugin)" ]; check "tool mpv with mpv-mpris" $?
    # J reads the keys mpv takes over MPRIS. A local run skips J without it.
    command -v busctl >/dev/null; check "tool busctl" $?
    # E's tone app and its recorder. A local run skips E without them.
    command -v pw-play >/dev/null && command -v pw-record >/dev/null && command -v pw-cli >/dev/null
    check "tool pw-play, pw-record and pw-cli" $?
    # F's timeline chart.
    python3 -I -c 'import PIL' 2>/dev/null; check "python PIL" $?
    # Defense in depth: even a stream that left the WAV path could only reach the null sink.
    timeout 10 wpctl inspect @DEFAULT_AUDIO_SINK@ 2>/dev/null | grep -q 'node.name = "mosh-null"'
    check "default sink is the null sink mosh-null" $?
  fi
  [ -S "/tmp/.X11-unix/X${DISP#:}" ]; check "display $DISP" $?
  if discord_live; then
    check "no Discord share live" 1 "a discord_capture node exists, or PipeWire is unreadable; refusing to run"
  else
    check "no Discord share live" 0
  fi
}

build() {
  if [ -n "$CI_MODE" ]; then # the build-app job built both, the proof job downloaded them
    [ -x "$MOSH" ] && [ -x "$APP" ] && [ -x "$FX" ]; check "prebuilt mosh, app and effects_proof" $?
    return
  fi
  say "build: frontend, mosh, effects_proof, app (log: target/verify/build.log)"
  {
    # Reinstall when the lock changed since the last install, so a stale package cannot fail the build.
    [ "$ROOT/app/node_modules/.package-lock.json" -nt "$ROOT/app/package-lock.json" ] || npm --prefix "$ROOT/app" ci
    # The Tauri CLI, as in CI's build-app job: it builds the frontend, embeds app/dist, and fails
    # when an npm package and its Rust crate differ in minor version, which `cargo build` never checks.
    cargo build --manifest-path "$ROOT/Cargo.toml" -p mosh-cli &&
      cargo build --manifest-path "$ROOT/Cargo.toml" -p mosh-audio --example effects_proof &&
      npm --prefix "$ROOT/app" run tauri build -- --debug --no-bundle
  } >"$OUT/build.log" 2>&1
  check "build" $? "$(tail -n1 "$OUT/build.log")"
}

wait_for() { # wait_for <secs> <command...>: poll until the command succeeds
  local end=$((SECONDS + $1)); shift
  while [ $SECONDS -lt $end ]; do "$@" && return 0; sleep 0.3; done
  return 1
}
has_line() { grep -q "^E2E $2" "$1" 2>/dev/null; } # has_line <log> <prefix>
has_file() { [ -s "$1" ]; }
maker_done() { has_line "$1" ALIENS || has_line "$1" MAKER_FAIL; } # maker_done <log>: A's alien steps ended

# card_rect <log> [line]: x,y,w,h in device pixels of the stage card that a `card=` on the first E2E
# line starting with <line> places, or on the log's first such line.
card_rect() { grep "^E2E ${2:-}" "$1" | grep -o 'card=[0-9]*,[0-9]*,[0-9]*,[0-9]*' | head -n1 | cut -d= -f2; }
crop_card() { # crop_card <name> <log> [line]: cut a screenshot down to the stage card that card_rect places
  own "$1" || return 1
  local r; r=$(card_rect "$2" "${3:-}")
  [ -n "$r" ] || return 0
  IFS=, read -r x y w h <<<"$r"
  convert "$OUT/$1.png" -crop "$((w + 16))x$((h + 16))+$((x > 8 ? x - 8 : 0))+$((y > 8 ? y - 8 : 0))" +repage "$OUT/$1.png"
}

# crop_box <name> <log> <line>: cut a screenshot down to the `box=x,y,w,h` (device pixels) of the first E2E line starting with <line>, and enlarge it 3 times.
crop_box() {
  own "$1" || return 1
  local r x y w h; r=$(grep "^E2E $3" "$2" | grep -o ' box=[0-9,]*' | head -n1 | cut -d= -f2)
  [ -n "$r" ] || return 0
  IFS=, read -r x y w h <<<"$r"
  convert "$OUT/$1.png" -crop "${w}x${h}+${x}+${y}" +repage -filter Lanczos -resize 300% "$OUT/$1.png"
}

shot() { # shot <name>: screenshot the app window
  local f=$OUT/$1.png colors
  own "$1" || return 1
  env "${APP_ENV[@]}" timeout 20 import -window AudioMosh "$f" 2>"$OUT/$1.shot.err"
  colors=$(identify -format %k "$f" 2>/dev/null || echo 0)
  [ "$colors" -gt 10 ]; check "screenshot $1" $? "target/verify/$1.png, $colors colors"
}

# CI only: record the display while a journey runs, for the PR's proof gallery. A no-op locally.
rec_start() { # rec_start <name>; also ends a recording that a journey's early return left running
  own "$1" || return 1
  [ -n "$CI_MODE" ] || return 0
  rec_stop
  ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 0 -framerate 10 -video_size "$REC_SIZE" -i "$DISP" \
    -c:v libx264 -preset ultrafast -qp 0 -y "$OUT/$1.mkv" 2>"$OUT/$1.rec.err" &
  REC_PID=$!; PIDS+=("$REC_PID")
}
rec_stop() {
  [ -n "$REC_PID" ] || return 0
  kill -INT "$REC_PID" 2>/dev/null; wait "$REC_PID" 2>/dev/null; REC_PID=
}
# rec_card <name> <log> <secs> [line]: CI only, record just the stage card that card_rect places, at 20
# frames a second, for the gallery's close-up GIF. It stops by itself after <secs>.
rec_card() {
  own "$1" || return 1
  [ -n "$CI_MODE" ] || return 0
  local r; r=$(card_rect "$2" "${4:-}")
  [ -n "$r" ] || return 0
  IFS=, read -r x y w h <<<"$r"
  x=$((x > 8 ? x - 8 : 0)); y=$((y > 8 ? y - 8 : 0)); w=$(((w + 16) / 2 * 2)); h=$(((h + 16) / 2 * 2))
  # The crop stays inside the recorded screen (even sizes, as x264 needs), or ffmpeg fails and the clip is lost.
  local sw=${REC_SIZE%x*} sh=${REC_SIZE#*x}
  [ $((x + w)) -le "$sw" ] || w=$(((sw - x) / 2 * 2))
  [ $((y + h)) -le "$sh" ] || h=$(((sh - y) / 2 * 2))
  [ "$w" -ge 2 ] && [ "$h" -ge 2 ] || return 0
  ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 0 -framerate 20 -video_size "${w}x$h" -i "$DISP+$x,$y" \
    -t "$3" -c:v libx264 -preset ultrafast -qp 0 -y "$OUT/$1.mkv" 2>"$OUT/$1.rec.err" &
  PIDS+=($!)
}

# rec_window <name>: CI only, record the whole window at 10 frames a second until rec_window_stop, for a
# close-up GIF of a change that takes a few seconds, such as the colors changing with the song.
CLIP_PID=
rec_window() {
  own "$1" || return 1
  [ -n "$CI_MODE" ] || return 0
  rec_window_stop
  ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 0 -framerate 10 -video_size "$REC_SIZE" -i "$DISP" \
    -t 30 -c:v libx264 -preset ultrafast -qp 0 -y "$OUT/$1.mkv" 2>"$OUT/$1.rec.err" &
  CLIP_PID=$!; PIDS+=("$CLIP_PID")
}
rec_window_stop() {
  [ -n "$CLIP_PID" ] || return 0
  kill -INT "$CLIP_PID" 2>/dev/null; wait "$CLIP_PID" 2>/dev/null; CLIP_PID=
}

clip() {
  own "$1" || return 1
  [ -n "$CI_MODE" ] || return 0
  ffmpeg -nostdin -loglevel error -f x11grab -draw_mouse 0 -framerate 15 -video_size "$REC_SIZE" -i "$DISP" \
    -t "$2" -c:v libx264 -preset ultrafast -qp 0 -y "$OUT/$1.mkv" 2>"$OUT/$1.rec.err"
}

tone() { # tone <name> <wav> <hz>
  local r
  r=$(python3 "$HERE/tone.py" "$2" "$3" 2>&1); check "$1: tone $3 Hz within 0.6%" $? "$r"
}

# The only ways to start the app and `mosh`. Both default to a real audio device when the output is
# left out, so each takes the output as a required argument and refuses anything but none or wav:<path>.
safe_output() { case ${1:-} in none | wav:?*) ;; *) echo "refusing output '${1:-}': only none or wav:<path>" >&2; exit 1 ;; esac; }
# launch_app <output> <script> <identity key> <stdout fifo> <stderr file>; sets LAUNCHED to the pid.
# The app stops after APP_TIMEOUT seconds, 120 unless set.
launch_app() {
  safe_output "${1:-}"
  env "${APP_ENV[@]}" MOSH_IDENTITY="$3" MOSH_E2E_SCRIPT="$2" MOSH_E2E_OUTPUT="$1" \
    timeout "${APP_TIMEOUT:-120}" "$APP" >"$4" 2>"$5" &
  LAUNCHED=$!; PIDS+=("$LAUNCHED")
}
# launch_mosh <output> <stdin> <stdout> <stderr> <mosh args...>; sets LAUNCHED to the pid.
launch_mosh() {
  safe_output "${1:-}"
  local out=$1 in=$2 so=$3 se=$4; shift 4
  "${MOSH_BIN:-$MOSH}" "$@" --output "$out" <"$in" >"$so" 2>"$se" &
  LAUNCHED=$!; PIDS+=("$LAUNCHED")
}

# The mpv-mpris plugin, wherever the distribution put it. mpv runs with --no-config, so it loads
# only this script and none of the owner's settings.
mpris_plugin() {
  local f
  for f in /etc/mpv/scripts/mpris.so /usr/lib/*/mpv-mpris/mpris.so /usr/lib/mpv-mpris/mpris.so \
    /usr/share/mpv/scripts/mpris.so "$HOME/.config/mpv/scripts/mpris.so"; do
    [ -f "$f" ] && { printf '%s\n' "$f"; return; }
  done
}
# True when the PipeWire node named $1 is a null sink.
null_sink() {
  pw_objects | python3 -c '
import json, sys
d = json.load(sys.stdin)
# A removal pw-dump prints after an object, {"id": N, "info": null}, means it went away while it read.
gone = lambda i, n: any(r.get("id") == n and "info" in r and r["info"] is None for r in d[i + 1:])
sys.exit(0 if any(o.get("type") == "PipeWire:Interface:Node"
                  and o.get("info", {}).get("props", {}).get("node.name") == sys.argv[1]
                  and o["info"]["props"].get("factory.name") == "support.null-audio-sink"
                  and not gone(i, o.get("id"))
                  for i, o in enumerate(d)) else 1)' "$1"
}
# The only way to start mpv. It plays at volume 0, into the null sink $1 only, with no window, and
# never moves to another sink; loud_player alone turns it up.
# launch_player <null sink> <ipc socket> <log> <files...>; sets LAUNCHED to the pid
launch_player() {
  local sink=$1 ipc=$2 log=$3; shift 3
  null_sink "$sink" || { echo "refusing to play: $sink is not a null sink" >&2; exit 1; }
  if discord_live; then echo "refusing to play: a Discord share with audio is live, or PipeWire is unreadable" >&2; exit 1; fi
  PIPEWIRE_PROPS='{ node.dont-reconnect = true node.dont-fallback = true }' \
    mpv --no-config --script="$(mpris_plugin)" --no-terminal --vid=no --force-window=no --volume=0 \
    --ao=pipewire --audio-device="pipewire/$sink" --input-ipc-server="$ipc" --log-file="$log" "$@" \
    </dev/null >/dev/null 2>&1 &
  LAUNCHED=$!; PIDS+=("$LAUNCHED"); PLAYERS+=("$LAUNCHED")
}

# mpv_quiet <ipc socket>: asks mpv for volume 0. Fails when mpv cannot be reached.
mpv_quiet() { mpv_ipc "$1" '["set_property", "volume", 0]' 2>/dev/null; }

# loud_player <mpv pid> <ipc socket> <reason file>: the only way to turn mpv up, to 100 for D's beat,
# still into the null sink launch_player checked. A Discord share that started after mpv launched
# would capture it, so it checks for one again first. While mpv is loud, a loop checks every 2 s and
# stops mpv on a share or an unreadable PipeWire, and ends once mpv has exited, so it never signals a
# process that took mpv's pid. A loop that ends any other way turns mpv down as it goes, or stops it
# when mpv cannot be reached. Either refusal writes its reason to the file.
# Returns 1 when it refuses.
loud_player() {
  local pid=$1 ipc=$2 why=$3
  if discord_live; then
    echo "a Discord share with audio is live, or PipeWire is unreadable, so mpv stays at volume 0" >"$why"
    return 1
  fi
  mpv_ipc "$ipc" '["set_property", "volume", 100]' || return 1
  (
    trap 'mpv_quiet "$ipc" || kill "$pid" 2>/dev/null' EXIT
    while sleep 2 && kill -0 "$pid" 2>/dev/null; do
      discord_live || continue
      kill "$pid" 2>/dev/null
      echo "a Discord share with audio started, or PipeWire became unreadable, while mpv played at 100, so mpv was stopped" >"$why"
      exit
    done
  ) &
  LOUD_GUARD=$!; PIDS+=("$LOUD_GUARD")
}
# quiet_player <mpv pid> <ipc socket>: mpv back to volume 0, or stopped when it cannot be reached,
# and loud_player's loop stops.
quiet_player() {
  mpv_quiet "$2" || kill "$1" 2>/dev/null
  [ -n "${LOUD_GUARD:-}" ] && kill "$LOUD_GUARD" 2>/dev/null
  LOUD_GUARD=
}

# The only way to start E's tone app. pw-play plays the WAV into the null sink $1 only, as the app
# mosh-level-tone, never moves to another sink, and stops after 40 s. It runs as the script's own
# child, not under timeout, so PLAYERS holds its pid and cleanup's SIGKILL reaches it. WirePlumber
# saves a stream's volume under its media.role first, and pw-play's default role is Music, which the
# owner's own players share. So the tone has a role of its own, and its volume steps touch no other
# app's.
# launch_tone <null sink> <wav> <log>; sets LAUNCHED to the pid and LAUNCHED_AT to the start time
launch_tone() {
  local sink=$1 wav=$2 log=$3
  null_sink "$sink" || { echo "refusing to play: $sink is not a null sink" >&2; exit 1; }
  if discord_live; then echo "refusing to play: a Discord share with audio is live, or PipeWire is unreadable" >&2; exit 1; fi
  LAUNCHED_AT=$(now)
  pw-play --target "$sink" \
    -P '{ application.name = "mosh-level-tone" media.role = "mosh-level-tone" node.dont-reconnect = true node.dont-fallback = true }' \
    "$wav" </dev/null >"$log" 2>&1 &
  LAUNCHED=$!; PIDS+=("$LAUNCHED"); PLAYERS+=("$LAUNCHED")
  local tone=$LAUNCHED
  (
    for ((i = 0; i < 40; i++)); do sleep 1; kill -0 "$tone" 2>/dev/null || exit; done
    kill "$tone" 2>/dev/null
  ) &
  PIDS+=("$!")
}
# The PipeWire node of E's tone app, once it plays.
tone_node() {
  pw_objects | python3 -c '
import json, sys
print(next((o["id"] for o in json.load(sys.stdin) if o.get("type") == "PipeWire:Interface:Node"
            and o.get("info", {}).get("props", {}).get("application.name") == "mosh-level-tone"
            and o["info"]["props"].get("media.class") == "Stream/Output/Audio"), ""))'
}
has_tone_node() { TONE_ID=$(tone_node); [ -n "$TONE_ID" ]; } # sets TONE_ID
now() { local t=$EPOCHREALTIME; echo "${t/[^0-9]/.}"; } # epoch seconds with a point, whatever the locale
# sleep_until <epoch seconds>
sleep_until() { sleep "$(awk -v t="$1" -v now="$(now)" 'BEGIN { d = t - now; printf "%.3f", (d > 0 ? d : 0) }')"; }

. "$HERE/journeys.sh"
JOURNEY= # the folder journey that runs now; empty while a lettered journey runs
JDIR= # that journey's folder, for its own scripts

exit_trap_ours() { [ "$(builtin trap -p EXIT)" = "trap -- 'cleanup' EXIT" ]; }
journey_main_shell() { [ -n "$JOURNEY" ] && [ "$BASH_SUBSHELL" = 0 ]; }

trap() {
  journey_main_shell || { builtin trap "$@"; return; }
  local rc=0
  builtin trap "$@" || rc=$?
  if ! exit_trap_ours; then
    builtin trap cleanup EXIT
    check "$JOURNEY leaves the EXIT trap to verify.sh" 1 "it called trap on EXIT; the trap stays cleanup"
    return 1
  fi
  return "$rc"
}

# own <name>: true while a lettered journey runs, and in a folder journey when <name> is the journey's
# own (owns). Otherwise it fails a check that names the journey and the name, and returns 1.
own() {
  [ -z "$JOURNEY" ] && return 0
  owns "$JOURNEY" "$1" && return 0
  check "$JOURNEY writes only files that start with its name" 1 "$1 is not $JOURNEY's"
  return 1
}

# pipe <name> [ticket]: makes target/verify/<name>.fifo and starts `strip` on it, so a child's stdout
# lands in <name>.log and its ticket in $SECRET/<ticket>.ticket (the journey's name when left out). Both
# names must be the journey's own.
pipe() {
  local t=${2:-$JOURNEY}
  own "$1" && own "$t" || return 1
  mkfifo "$OUT/$1.fifo" || return 1
  strip "$SECRET/$t.ticket" "$OUT/$1.log" <"$OUT/$1.fifo" & PIDS+=($!)
}

# Bash shows a function's locals to the functions it calls, so after `run` this reads only $1, $2 and globals.
journey() {
  local reason rc=0
  JOURNEY=$1 JDIR=$JOURNEYS_DIR/$1
  unset -f run
  if ! own_file "$1" run.sh; then reason="journeys/$1/run.sh is missing or a link"
  elif ! own_file "$1" gallery; then reason="journeys/$1/gallery is missing or a link"
  elif ! own_file "$1" README.md; then reason="journeys/$1/README.md is missing or a link"
  else
    reason=$(gallery_lines "$1" 2>&1 >/dev/null | head -n1)
    if [ -z "$reason" ]; then
      # shellcheck disable=SC1091 # the journey's own file
      source "$JDIR/run.sh" 2>"$OUT/$1.load.err"
      reason=$(head -n1 "$OUT/$1.load.err")
      reason=${reason//"$JOURNEYS_DIR/"/journeys/}
      [ -n "$reason" ] || declare -F run >/dev/null || reason="journeys/$1/run.sh defines no run()"
    fi
  fi
  [ -z "$reason" ] || rc=1
  check "$1 loads from journeys/$1" "$rc" "$reason"
  [ "$rc" = 0 ] && run
  rec_stop
  if ! exit_trap_ours; then
    builtin trap cleanup EXIT
    check "$1 leaves the EXIT trap to verify.sh" 1 "it set an EXIT trap through builtin or command; verify.sh set cleanup again"
  fi
  printf '%s\t%s\n' "$1" "$((FAILS - $2))" >>"$OUT/journeys.tsv"
}

# run_journeys: runs each folder journey, in the order of the names. A folder that is not a journey's
# name is one failed check. With no folder it prints nothing. Every function defined so far turns
# read-only first, so a journey that redefines a helper is caught: bash only writes `<file>: line N:
# <fn>: readonly function` to stderr and goes on, so that stderr is the only sign. A journey that does
# not load is one failed check and does not run. $OUT/journeys.tsv gets a row of <name> and how many
# checks it failed, which ci.sh reads.
run_journeys() {
  local names bad name
  names=$(journey_names 2>/dev/null)
  bad=$(journey_names 2>&1 >/dev/null | head -n1)
  [ -z "$bad" ] || check "journey folders are named for a journey" 1 "$bad"
  [ -n "$names" ] || return 0
  unset -f run
  # shellcheck disable=SC2046 # function names never hold a blank
  readonly -f $(compgen -A function)
  for name in $names; do journey "$name" "$FAILS"; done
  JOURNEY= JDIR=
}

# Run A: the app hosts and shares tone:523, `mosh join` records it.
run_app_hosts() {
  say "--- A: app hosts and shares, mosh joins and records"
  local log=$OUT/a-app.log; : >"$log"
  cat "$E2E/lib.js" "$E2E/host.js" >"$OUT/a-script.js"
  # The guest's queued track, which takes the stage when the app switches to Queue mode.
  python3 - "$OUT/a-track.wav" <<'PY'
import sys, wave, numpy as np
t = np.arange(48000 * 60) / 48000
x = (0.5 * np.sin(2 * np.pi * 392 * t) * 32767).astype("<i2")
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  rec_start a
  launch_app none "$OUT/a-script.js" "$SECRET/a-app.key" "$OUT/a-app.fifo" "$OUT/a-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot a-lobby
  wait_for 30 has_line "$log" UPDATES_OFF && shot a-updates-off
  wait_for 30 has_line "$log" UPDATES_ON && shot a-updates-on
  # A maker that fails reports MAKER_FAIL and no ALIENS, and the run goes on to host at once.
  local step
  for step in "MAKER :a-maker" "PICKER :a-picker" "SAVED :a-saved" "WORN :a-worn"; do
    wait_for 30 has_line "$log" "${step%%:*}" || break
    shot "${step#*:}"
  done
  wait_for 30 maker_done "$log" && has_line "$log" ALIENS && shot a-aliens
  wait_for 60 has_file "$SECRET/a.ticket"; check "A app hosted (ticket issued)" $?
  [ -s "$SECRET/a.ticket" ] || { kill "$app" 2>/dev/null; return; }
  local friend=12,1,5,3,7,2,3,5,4,2,3,28,150,60,90,120,170,10,199
  launch_mosh "wav:$OUT/a-join.wav" "$SECRET/a.ticket" /dev/null "$OUT/a-join.err" \
    join - --name guest --identity "$SECRET/a-guest.key" --listen solo:0:0 --publish tone:330 --queue "$OUT/a-track.wav" \
    --look="$friend" --relays disabled --duration 70
  local peer=$LAUNCHED
  wait_for 60 has_line "$log" FRIEND && shot a-friend
  wait_for 60 has_line "$log" LOOKS_TAB && shot a-looks-tab
  wait_for 60 has_line "$log" READY && shot a-room
  for step in OPEN:a-open OPEN_2COL:a-open-2col OPEN_2COL_AUDIO:a-open-2col-audio OPEN_1COL:a-open-1col OPEN_1COL_AUDIO:a-open-1col-audio OPEN_1COL_ROOM:a-open-1col-room SETTINGS_NARROW:a-settings-narrow ELECTED_OTHER:a-elected-other ELECTED_ME:a-elected-me QUEUE_OTHER:a-queue-other; do
    wait_for 30 has_line "$log" "${step%%:*} " || break
    shot "${step#*:}"
  done
  wait "$app"; local rc=$?
  rec_stop
  wait "$peer"; local prc=$?
  sleep 0.5
  check "A app exit 0" "$rc" "exit $rc"
  check "A mosh join exit 0" "$prc" "exit $prc"
  grep -q '^E2E SETTINGS_OPEN tab=settings-tab-profile focus=settings-tab-profile$' "$log"; check "A Settings opens on Profile, with the focus on its tab" $? "$(grep '^E2E SETTINGS_OPEN' "$log")"
  grep -q '^E2E SETTINGS_KEYS tab=settings-tab-about focus=settings-tab-about$' "$log"; check "A End on the focused tab reaches About" $? "$(grep '^E2E SETTINGS_KEYS' "$log")"
  grep -q '^E2E SETTINGS_NARROW orient=horizontal tab=settings-tab-profile$' "$log"; check "A at 640 px Settings lists its categories as a row of tabs" $? "$(grep '^E2E SETTINGS_NARROW' "$log")"
  grep -q '^E2E UPDATES_OFF dev=false disabled=false saved=stable' "$log"; check "A Get dev builds starts off, on the stable channel" $? "$(grep '^E2E UPDATES_OFF' "$log")"
  grep -q '^E2E UPDATES_ON dev=true saved=dev help=".*go back to the latest stable release' "$log"; check "A ticking Get dev builds saves the dev channel and says how to go back" $? "$(grep '^E2E UPDATES_ON' "$log")"
  grep -q '^E2E UPDATES_RESET dev=false saved=stable' "$log"; check "A unticking it saves the stable channel again" $? "$(grep '^E2E UPDATES_RESET' "$log")"
  grep -q '^E2E SHARED state=live' "$log"; check "A share is live in the UI" $?
  grep -q '^E2E KNOCK name=guest device=[1-9]' "$log"; check "A the guest knocks with a device code, and the host admits it" $? "$(grep '^E2E KNOCK' "$log")"
  grep -q '^E2E GUEST_JOINED' "$log"; check "A guest appears in the room" $?
  grep -q '^E2E MAKER tile=true hue=true saved=true$' "$log"
  check "A the lobby's alien opens the maker, and a head tile and the hue slider save" $? "$(grep '^E2E MAKER' "$log")"
  grep -q '^E2E PICKER classic=true old=orchid checked=true$' "$log"
  check "A the Orchid classic saves, and 0.4.0 sees orchid skin" $? "$(grep '^E2E PICKER' "$log")"
  grep -q '^E2E SAVED kept=true name=true text=true markup=false focus=saved-look-0$' "$log"
  check "A a look saved and renamed with markup keeps it as text, with focus on its place" $? "$(grep '^E2E SAVED' "$log")"
  grep -q '^E2E WORN look=true preview=true label=".*, wearing now"$' "$log"
  check "A after eight Randomize presses, the saved look is worn again" $? "$(grep '^E2E WORN' "$log")"
  grep -q '^E2E ALIENS 8 focus=lobby-alien' "$log"; check "A eight Randomize presses, and closing Settings returns focus to the lobby's alien" $? "$(grep '^E2E ALIENS' "$log")"
  grep -q '^E2E ROOM_ALIENS mine=true old=false ' "$log"
  check "A the Everyone here list draws the app's whole look, not its nearest 0.4.0 alien" $? "$(grep '^E2E ROOM_ALIENS' "$log")"
  grep -q "^E2E FRIEND look=$friend default=false\$" "$log"
  check "A the room carries the guest's look, and the Everyone here list draws it" $? "$(grep '^E2E FRIEND' "$log")"
  local alien; alien=$(sed -n 's/^E2E ALIEN //p' "$log" | tail -n1)
  [ -n "$alien" ] && grep -qF "\"ada\"=$alien" "$OUT/a-join.err"; check "A mosh join sees the app's nearest 0.4.0 alien" $? "$alien"
  local look; look=$(sed -n 's/^E2E LOOK //p' "$log" | tail -n1)
  [ -n "$look" ] && grep -qE "^looks: .*\"ada\"=$look( |\$)" "$OUT/a-join.err"
  check "A mosh join sees the saved look the app wears" $? "$look"
  grep -q '^E2E LOOKS_TAB worn=true slots=3 label=".*, wearing now"$' "$log"
  check "A the temperament sheet's Looks tab wears saved look 2 in a click" $? "$(grep '^E2E LOOKS_TAB' "$log")"
  grep -q '^E2E LOOKS_CLOSED focus=temper-open$' "$log"; check "A closing the sheet gives focus back to the status bar's button" $? "$(grep '^E2E LOOKS_CLOSED' "$log")"
  look=$(sed -n 's/^E2E LOOK2 //p' "$log" | tail -n1)
  [ -n "$look" ] && grep -qE "^looks: .*\"ada\"=$look( |\$)" "$OUT/a-join.err"
  check "A mosh join sees the look worn from the Looks tab" $? "$look"
  grep '^E2E STATS' "$log" | grep -q '"tx":[1-9]'; check "A app sent packets" $? "$(grep '^E2E STATS' "$log")"
  # The window's own width only has to draw the 3-column layout; the zoom brings it to 860 and 640.
  local w; w=$(sed -n 's/^E2E OPEN width=\([0-9]*\).*/\1/p' "$log")
  [ "${w:-0}" -ge 1000 ] && grep -q '^E2E OPEN_2COL width=8[4-7][0-9]$' "$log" && grep -q '^E2E OPEN_1COL width=6[2-5][0-9]$' "$log"
  check "A the zoom draws the room about 860 and 640 px wide" $? "$(grep -E '^E2E OPEN(_[12]COL)? ' "$log" | tr '\n' ' ')"
  grep -q '^E2E OPEN_2COL_AUDIO seen=true mine=On stage$' "$log" && grep -q '^E2E OPEN_1COL_AUDIO seen=true mine=On stage$' "$log" && grep -q '^E2E OPEN_1COL_ROOM seen=true room=open$' "$log"
  check "A the narrow shots draw the audio popover whole, whose Your audio marks the share On stage, and Ready to play, which names the mode" $? "$(grep -E '^E2E OPEN_.COL_' "$log" | tr '\n' ' ')"
  grep -q '^E2E OPEN width=[0-9]* owner=ada (you)$' "$log"
  check "A the stage card shows the app's own tone on stage in Open mode" $? "$(grep '^E2E OPEN ' "$log")"
  grep -q "^E2E QUEUE_CARD row=Queue next=a-track stage=true panel=0 note=Queue songs, then take the stage to play them\.$" "$log"
  check "A in Open mode the guest's queued track waits on its row, with a stage button, and not in the app's queue" $? "$(grep '^E2E QUEUE_CARD' "$log")"
  grep -q '^E2E ELECTED_OTHER owner=guest room=elected bar=true mine=none ' "$log" && grep -q '^E2E ELECTED_ME owner=ada (you) ' "$log"
  check "A in Elected the host's vote moves the stage, and Ready to play names the mode" $? "$(grep '^E2E ELECTED' "$log" | tr '\n' ' ')"
  grep -q "^E2E ELECTED_OTHER .* row=Queue next=a-track stage=false panel=0 note=Queue songs, and they play when your queue wins the vote\. vote=Vote for guest's queue tally=0 votes$" "$log"
  check "A in Elected the guest's queued track waits on its row with a vote button, Vote for guest's queue, and the app's queue lists only its own tracks" $? "$(grep '^E2E ELECTED_OTHER' "$log")"
  grep -q '^E2E ELECTED_ME .* bar=true barSong=none mine=On stage note=Not played back to you$' "$log"
  check "A Your audio marks the app's share On stage, and the stage bar leaves its label and song to Your audio" $? "$(grep '^E2E ELECTED_ME' "$log")"
  grep -q '^E2E QUEUE_OTHER owner=guest room=queue$' "$log"; check "A in Queue the guest's track takes the stage" $? "$(grep '^E2E QUEUE_OTHER' "$log")"
  tone "A mosh join heard the app" "$OUT/a-join.wav" 523
}

# Run B: `mosh host --publish tone:440`, the app joins and records what it plays.
run_app_joins() {
  say "--- B: mosh hosts and publishes, app joins and records"
  local log=$OUT/b-app.log; : >"$log"
  python3 - "$OUT/b-host-track.wav" "$OUT/b-my-track.wav" <<'PY'
import sys, wave, numpy as np
x = (0.5 * np.sin(2 * np.pi * 392 * np.arange(48000 * 10) / 48000) * 32767).astype("<i2")
for path in sys.argv[1:]:
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  launch_mosh none /dev/null "$OUT/b-host.fifo" "$OUT/b-host.err" \
    host --name h --publish tone:440 --lock-mode --queue "$OUT/b-host-track.wav" --relays disabled --identity "$SECRET/b-host.key" --duration 60
  local host=$LAUNCHED
  wait_for 30 has_file "$SECRET/b.ticket"; check "B mosh host ready (ticket issued)" $?
  [ -s "$SECRET/b.ticket" ] || return
  local t js; t=$(<"$SECRET/b.ticket"); js=$(cat "$E2E/lib.js" "$E2E/join.js"); js=${js//__TRACK__/$OUT/b-my-track.wav}
  printf '%s' "${js//__TICKET__/$t}" >"$SECRET/b-script.js"; t=
  rec_start b
  launch_app "wav:$OUT/b-app.wav" "$SECRET/b-script.js" "$SECRET/b-app.key" "$OUT/b-app.fifo" "$OUT/b-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot b-lobby
  wait_for 60 has_line "$log" RULE && shot b-rule
  wait_for 90 has_line "$log" LOOK && shot b-visual && crop_card b-visual "$log" LOOK
  wait_for 90 has_line "$log" BARS && shot b-bars && crop_card b-bars "$log" BARS
  wait_for 90 has_line "$log" READY && shot b-room
  wait "$app"; local rc=$?
  rec_stop
  kill "$host" 2>/dev/null; wait "$host" 2>/dev/null
  sleep 0.5
  check "B app exit 0" "$rc" "exit $rc"
  grep -q '^E2E MASKED type=password$' "$log"; check "B the ticket field masks the pasted ticket" $?
  grep -q '^E2E JOINED' "$log"; check "B app joined the room" $?
  grep -q '^E2E MODE locked=true why=.' "$log"; check "B a guest of a host that locked the mode sees it locked, with the reason" $? "$(grep '^E2E MODE ' "$log")"
  grep -q '^E2E RULE expanded=true rule=..* who=Only the host can change the mode\.$' "$log"
  check "B a guest's mode chip opens the room's rule, and says only the host can change the mode" $? "$(grep '^E2E RULE ' "$log")"
  grep -q '^E2E MODE_REFUSED toasts=.*The host locked the mode\..* mode=open$' "$log"
  check "B the host that locked the mode refuses a guest's mode change" $? "$(grep '^E2E MODE_REFUSED' "$log")"
  grep -q '^E2E MY_QUEUE failed=0 mine=Your queue|b-my-track host=Queue|b-host-track panel=b-my-track$' "$log"
  check "B in Open mode the app's queue lists only its own track, and the host's waits on the host's row" $? "$(grep '^E2E MY_QUEUE' "$log")"
  local st; st=$(grep '^E2E STATS' "$log")
  grep -q '"rx":[1-9]' <<<"$st" && grep -q '"underruns":0' <<<"$st" && grep -q '"streams":1[,}]' <<<"$st"
  check "B app received packets, no underruns, one stream" $? "$st"
  grep -q '^E2E UI .*stage=playing' "$log"; check "B stage shows playing" $?
  grep -q '^E2E LOOK default=haloRibbons canvases=2 bars=false drawn=true card=' "$log"
  check "B a new install's stage card shows Halo + Ribbons: two canvases with ink on them and no bars" $? "$(grep '^E2E LOOK ' "$log")"
  # 440 Hz sits in the fourth of the seven bands, near its lower edge, so the third may rise too.
  local bars; bars=$(grep '^E2E BARS' "$log")
  python3 -c 'import re, sys
m = re.search(r"h=([\d.,]+) animated=false", sys.argv[1])
h = [float(x) for x in m.group(1).split(",")] if m else []
sys.exit(0 if len(h) == 7 and h[3] >= 0.8 and max(h[0], h[1], h[4], h[5], h[6]) <= 0.1 else 1)' "$bars"
  check "B the stage bars follow the 440 Hz tone, with no animation" $? "$bars"
  grep -q '^E2E LEFT' "$log"; check "B app left cleanly" $?
  tone "B app heard mosh host" "$OUT/b-app.wav" 440
}

# tools_fixture <dir>: a folder that stands in for the yt-dlp and Deno releases on GitHub, for the
# debug-only MOSH_E2E_TOOLS. yt-dlp's checksums and their signature come from the engine's test data,
# signed with its test key, and the yt-dlp build is the fake one they list. Deno's zip and its
# checksum are made here. The app downloads, checks and installs from it as it would from GitHub.
tools_fixture() {
  local d=$1 td=$ROOT/crates/mosh-engine/src/tools/testdata triple ytf
  case $(uname -m) in
    x86_64) triple=x86_64-unknown-linux-gnu ytf=yt-dlp_linux ;;
    aarch64) triple=aarch64-unknown-linux-gnu ytf=yt-dlp_linux_aarch64 ;;
    *) return 1 ;;
  esac
  rm -r -f -- "$d" && mkdir -p "$d/yt-dlp" "$d/deno" "$d/thumbs" || return 1
  cp "$td/test.key" "$d/trusted.key" && cp "$td/SHA2-256SUMS" "$td/SHA2-256SUMS.sig" "$d/yt-dlp/" || return 1
  cp "$td/yt-dlp" "$d/yt-dlp/$ytf" || return 1
  printf '2026.12.06\n' >"$d/yt-dlp/latest"
  printf 'v2.9.8\n' >"$d/deno/latest"
  python3 -I -c '
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("deno", "#!/bin/sh\necho \"deno 2.9.8 (fake for AudioMosh tests)\"\n")' "$d/deno/deno-$triple.zip" || return 1
  (cd "$d/deno" && sha256sum "deno-$triple.zip" >"deno-$triple.zip.sha256sum")
}

# search_fixture <out> <tools dir>: writes <out>/c-ytdlp.sh, the script MOSH_FAKE_YTDLP names, and two
# thumbnails into <tools dir>/thumbs.
search_fixture() {
  local d=$1 t=$2
  cat >"$d/c-ytdlp.sh" <<EOF || return 1
#!/bin/sh
D='$d'
EOF
  cat >>"$d/c-ytdlp.sh" <<'EOF' || return 1
for last; do :; done
case $last in
  ytsearch3:*)
    n=$(ls "$D"/c-search-*.args 2>/dev/null | wc -l)
    printf '%s\n' "$@" >"$D/c-search-$((n + 1)).args"
    cat <<'HITS'
audiomosh-hit {"id": "AudioMosh01", "title": "Night Drive (Official Audio)", "channel": "The Null Sinks", "uploader": "The Null Sinks", "duration": 214, "url": "https://example.invalid/not-this-link"}
audiomosh-hit {"id": "../../../x", "title": "A result whose id is no id", "channel": "Nobody", "duration": 100}
audiomosh-hit {"id": "AudioMosh02", "title": "Night Drive (Live at the Sine Wave Festival, full set)", "uploader": "Sine Wave Festival", "duration": 3723.4}
{"id": "AudioMosh09", "title": "A line without the marker", "duration": 100}
audiomosh-hit {"id": "AudioMosh03", "title": "Night Drive Radio 24/7", "channel": "Lo-fi Null", "live_status": "is_live"}
audiomosh-hit {"id": "AudioMosh04", "title": "A fourth result", "channel": "Nobody", "duration": 60}
HITS
    ;;
  'https://www.youtube.com/watch?v=AudioMosh01')
    printf '%s\n' "$@" >"$D/c-pick.args"
    echo 'audiomosh-meta {"title": "Night Drive (Official Audio)", "duration": 12, "ext": "wav"}' >&2
    cat "$D/c-web/c-keep.wav"
    ;;
  *) echo "ERROR: journey C's yt-dlp was asked for something else" >&2; exit 1 ;;
esac
EOF
  chmod +x "$d/c-ytdlp.sh" || return 1
  convert -size 320x180 gradient:'#1d2b53-#ff77a8' "$t/thumbs/AudioMosh01.jpg" &&
    convert -size 320x180 gradient:'#008751-#ffec27' "$t/thumbs/AudioMosh02.jpg"
}

args_end() { tail -n 2 "$1" 2>/dev/null | paste -sd'|'; }

# start_web <dir>: serves <dir> on 127.0.0.1 for the library's pasted link. Writes the port to
# <dir>.port and one line per request ("GET /name") to <dir>.log, so a check can count downloads.
start_web() {
  local d=$1
  rm -f -- "$d.port" "$d.log" # a run before this one left its own
  python3 -I - "$d" "$d.port" "$d.log" <<'PY' &
import functools, http.server, os, sys
d, port_file, log = sys.argv[1:4]
class H(http.server.SimpleHTTPRequestHandler):
    def log_message(self, fmt, *args):
        with open(log, "a") as f:
            f.write("%s %s\n" % (self.command, self.path))
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=d))
with open(port_file + ".tmp", "w") as f:  # renamed whole, so a reader never sees half a port
    f.write(str(srv.server_address[1]))
os.replace(port_file + ".tmp", port_file)
srv.serve_forever()
PY
  PIDS+=($!)
}

# Run C: the app hosts in Queue mode and queues a generated WAV through `enqueue_files`, `mosh join` queues it once and records the stage.
# Then it turns on YouTube links from the queue panel against tools_fixture, and updates and removes them in Settings.
# Last, the library: it saves a link from start_web, lists the WAV, queues both again and removes them.
run_app_queues() {
  say "--- C: app queues a file in Queue mode, mosh joins and records"
  local log=$OUT/c-app.log track=$OUT/c-track.wav; : >"$log"
  python3 - "$track" <<'PY'
import sys, wave, numpy as np
t = np.arange(48000 * 40) / 48000
x = (0.5 * np.sin(2 * np.pi * 660 * t) * 32767).astype("<i2")
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  python3 - "$OUT/c-web-keep.wav" <<'PY'
import sys, wave, numpy as np
t = np.arange(48000 * 12) / 48000
x = (0.3 * np.sin(2 * np.pi * 440 * t) * 32767).astype("<i2")
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  mkdir -p "$OUT/c-web" && cp "$track" "$OUT/c-web/c-link.wav" && mv "$OUT/c-web-keep.wav" "$OUT/c-web/c-keep.wav" && start_web "$OUT/c-web"
  wait_for 10 has_file "$OUT/c-web.port"; check "C a local server for the library's link" $?
  local base; base="http://127.0.0.1:$(cat "$OUT/c-web.port" 2>/dev/null)"
  local link=$base/c-link.wav keep_link=$base/c-keep.wav
  local js; js=$(cat "$E2E/lib.js" "$E2E/queue.js")
  js=${js//__TRACK__/$track}
  js=${js//__KEEP_LINK__/$keep_link}
  printf '%s' "${js//__LINK__/$link}" >"$OUT/c-script.js"
  tools_fixture "$OUT/tools"; check "C stand-in for the yt-dlp and Deno releases" $?
  search_fixture "$OUT" "$OUT/tools"; check "C a yt-dlp that answers a search, and two thumbnails, with no network" $?
  rec_start c
  MOSH_FAKE_YTDLP=$OUT/c-ytdlp.sh MOSH_E2E_TOOLS=$OUT/tools APP_TIMEOUT=180 launch_app none "$OUT/c-script.js" "$SECRET/c-app.key" "$OUT/c-app.fifo" "$OUT/c-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/c.ticket"; check "C app hosted (ticket issued)" $?
  [ -s "$SECRET/c.ticket" ] || { kill "$app" 2>/dev/null; return; }
  launch_mosh "wav:$OUT/c-join.wav" "$SECRET/c.ticket" /dev/null "$OUT/c-join.err" \
    join - --name guest --identity "$SECRET/c-guest.key" --listen stage --queue "$track" --relays disabled --duration 20
  local peer=$LAUNCHED
  wait_for 60 has_line "$log" MOVE_SHOWN && shot c-move
  wait_for 60 has_line "$log" LINE_SHOWN && shot c-progress && crop_card c-progress "$log" LINE_SHOWN
  wait_for 60 has_line "$log" LASER_ARM && rec_window c-laser
  if wait_for 30 has_line "$log" LASER_SHOWN; then
    shot c-laser
    grep -q "^E2E LASER_SHOWN fired=true" "$log"; check "C the Loop press fires the app's own laser" $? "$(grep -m1 '^E2E LASER_SHOWN' "$log")"
    sleep 1; rec_window_stop
  fi
  wait_for 60 has_line "$log" REPEAT_SHOWN && shot c-repeat
  wait_for 60 has_line "$log" AGAIN_SHOWN && shot c-again
  wait_for 60 has_line "$log" READY && shot c-queue
  wait_for 60 has_line "$log" SCRUB_START && rec_card c-scrub "$log" 5 SCRUB_START
  wait_for 30 has_line "$log" "SCRUB " && shot c-scrub && crop_card c-scrub "$log" SCRUB_START
  wait_for 60 has_line "$log" STAGE_FX && shot c-effects
  wait_for 30 has_line "$log" FX_TIP && shot c-fx-tip && crop_card c-fx-tip "$log" FX_TIP
  wait_for 30 has_line "$log" PITCH_FX && shot c-effects-pitch
  wait_for 30 has_line "$log" QUEUE_FX && shot c-effects-queue
  wait_for 90 has_line "$log" FALLBACK && shot c-fallback
  wait_for 30 has_line "$log" QUEUE_BACK && shot c-queue-back
  wait_for 30 has_line "$log" WAITING && shot c-waiting
  wait_for 30 has_line "$log" "MENU " && shot c-menu
  wait_for 60 has_line "$log" YT_OFFER && shot c-youtube
  wait_for 30 has_line "$log" YT_ON && shot c-youtube-on
  wait_for 30 has_line "$log" "SEARCH " && shot c-search
  local pasted=
  wait_for 30 has_line "$log" SEARCH_PASTE && pasted=$(ls "$OUT"/c-search-*.args 2>/dev/null | wc -l) && shot c-paste
  wait_for 30 has_line "$log" YT_SETTINGS && shot c-youtube-settings
  wait_for 60 has_line "$log" STAGE_KEEP && shot c-stage-keep && crop_card c-stage-keep "$log" STAGE_KEEP
  wait_for 30 has_line "$log" KEEP_PRESSED && shot c-keep
  wait_for 60 has_line "$log" LIB_KEEP && shot c-library-setting
  wait_for 60 has_line "$log" LIB_PANEL && shot c-library
  wait_for 60 has_line "$log" LIB_AGAIN && shot c-library-again
  # Opened read-write, so neither side waits.
  local bo= keys
  if wait_for 120 has_line "$log" SEAT_ARM; then
    mkfifo "$SECRET/c-bo-keys"
    exec {keys}<>"$SECRET/c-bo-keys"
    launch_mosh none "$SECRET/c-bo-keys" /dev/null "$OUT/c-bo.err" \
      join - --name bo --identity "$SECRET/c-bo.key" --publish tone:330 --keys-from-stdin --relays disabled --duration 180
    bo=$LAUNCHED
    printf '%s\n' "$(<"$SECRET/c.ticket")" >&"$keys"
    wait_for 60 has_line "$log" "BO leave-stage" && printf 'leave-stage\n' >&"$keys"
    wait_for 30 has_line "$log" "BO join-stage" && rec_window c-seat && printf 'join-stage\n' >&"$keys"
    wait_for 30 has_line "$log" SEAT_SHOWN && shot c-seat
    wait_for 30 has_line "$log" SEAT_TAKEN; rec_window_stop
    wait_for 30 has_line "$log" "BO seat-level" && sed -n 's/^E2E BO \(seat-level .*\)$/\1/p' "$log" >&"$keys"
    wait_for 30 has_line "$log" FAVORITES && shot c-favorites
    wait_for 60 has_line "$log" HOST_ARM && rec_window c-host
    wait_for 30 has_line "$log" HOST_SHOWN && shot c-host
    wait_for 30 has_line "$log" HANDED; rec_window_stop
  fi
  wait "$app"; local rc=$?
  rec_stop
  wait "$peer"; local prc=$?
  [ -n "$bo" ] && { kill -INT "$bo" 2>/dev/null; wait "$bo" 2>/dev/null; }
  [ -n "$keys" ] && exec {keys}>&-
  sleep 0.5
  check "C app exit 0" "$rc" "exit $rc"
  check "C mosh join exit 0" "$prc" "exit $prc"
  grep -q '^E2E BAD_FILES 2$' "$log"; check "C a folder and a missing file are refused" $?
  grep -q '^E2E QUEUED failed=0$' "$log"; check "C the WAV queued" $?
  grep -q '^E2E ON_STAGE' "$log"; check "C the queue panel marks the track on stage" $?
  grep -q '^E2E SKIP outside=true queue=false$' "$log"; check "C Skip is enabled only while a track plays" $? "$(grep '^E2E SKIP' "$log")"
  grep '^E2E STATS' "$log" | grep -q '"tx":[1-9]'; check "C app sent packets" $? "$(grep '^E2E STATS' "$log")"
  grep -q '^E2E UI stage=playing queue-share=hidden' "$log"; check "C stage playing, queue source not under Your audio" $? "$(grep '^E2E UI' "$log")"
  grep -q '^E2E ORDER 0,0,1,0$' "$log"; check "C the guest's track lands behind the host's next one" $? "$(grep '^E2E ORDER' "$log")"
  grep -q '^E2E MOVE head_grip=false pressed=true said=c-track, position 2 of 4\. order=0,1,0,0 ids=true$' "$log"
  check "C the queue dropdown gives the head no grip, and the host's keyboard move puts the guest's entry on its own next entry's place: 0,1,0,0" $? "$(grep '^E2E MOVE ' "$log")"
  grep -q '^E2E MOVE_REFUSED toast=The song that plays stays where it is\. order=0,1,0,0$' "$log"
  check "C a move of the song that plays is refused in words and changes nothing" $? "$(grep '^E2E MOVE_REFUSED' "$log")"
  grep -q '^E2E MOVE_BACK order=0,0,1,0 ids=true$' "$log"
  check "C the guest's entry goes back to where it was" $? "$(grep '^E2E MOVE_BACK' "$log")"
  grep -q '^E2E HOST_REMOVED button=true gone=true$' "$log"; check "C the host removes the guest's entry" $? "$(grep '^E2E HOST_REMOVED' "$log")"
  grep -q '^E2E LOOP pressed=true head=loop$' "$log"; check "C Loop on the stage bar loops the track on stage" $? "$(grep '^E2E LOOP' "$log")"
  grep -q '^E2E AGAIN chip=×3 fewer=true$' "$log"; check "C Play again sets a queued entry to play 3 times" $? "$(grep '^E2E AGAIN' "$log")"
  grep -q '^E2E SKIPPED left=2$' "$log"; check "C two Skip presses on the looping track skip it once" $? "$(grep '^E2E SKIPPED' "$log")"
  grep -q '^E2E PROGRESS runs=true counts=true max=40000 heard=40000 seekable=true ' "$log"
  check "C the owner's line runs and its time left counts down, and its slider spans the track's heard length" $? "$(grep '^E2E PROGRESS' "$log")"
  grep -Eq '^progress ada/255 [0-9]+:[0-9]{2} of 0:40 playing$' "$OUT/c-join.err"
  check "C the guest's progress line names the same length, 0:40" $? "$(grep -m1 '^progress ada/255 ' "$OUT/c-join.err")"
  local seek to; seek=$(grep '^E2E SEEK ' "$log"); to=$(grep -o ' to=[0-9]*' <<<"$seek" | cut -d= -f2)
  grep -q '^E2E SEEK key=ArrowRight jumped=true ' <<<"$seek"; check "C ArrowRight on the owner's slider moves the line 5 s on at once" $? "$seek"
  [ -n "$to" ] && sed -n 's#^progress ada/255 \([0-9]*\):\([0-9]*\) of 0:40 playing$#\1 \2#p' "$OUT/c-join.err" |
    awk -v to="$to" '{ d = $1 * 60 + $2 - to / 1000; if (d <= 1 && d >= -1) ok = 1 } END { exit !ok }'
  check "C the guest prints a progress line where the seek landed, within 1 s" $? "seek to ${to:-?} ms; guest: $(grep '^progress ' "$OUT/c-join.err" | paste -sd'|' -)"
  grep -Eq '^E2E SCRUB aiming=true open=6px thumb=1 bubble=0:24 left=Time left ?−0:16$' "$log"
  check "C the keyboard on the slider opens the line, and aimed at 61% its bubble names 0:24 and the time left counts from there" $? "$(grep '^E2E SCRUB ' "$log")"
  grep -q '^E2E SCRUB_SEEK landed=true .* aiming=false$' "$log"; check "C a click on the line seeks the track there" $? "$(grep '^E2E SCRUB_SEEK' "$log")"
  grep -q '^E2E SPEED kept=true length=40000,32000 fits=true ' "$log"
  check "C Nightcore mid-song keeps the line's place while its length and time left become 100/125" $? "$(grep '^E2E SPEED' "$log")"
  grep -q '^E2E FX_TIP shown=true preset=Nightcore rows=Speed 125%,Pitch +3.9 st moves with speed card=' "$log"
  check "C a click on the effects chip opens its tip: the preset and a row per effect" $? "$(grep '^E2E FX_TIP' "$log")"
  grep -q '^E2E STAGE_FX chip=Nightcore speed=125 pressed=true open=true$' "$log"
  check "C Nightcore from the stage bar shows on the stage card" $? "$(grep '^E2E STAGE_FX' "$log")"
  grep -q '^E2E PITCH_FX chip=125% · pitch +2 effects=125,2 follows=false$' "$log"
  check "C the pitch set apart from the speed shows on the stage card" $? "$(grep '^E2E PITCH_FX' "$log")"
  grep -q '^E2E QUEUE_FX chip=Slowed + reverb effects=85,0,40$' "$log"
  check "C Slowed + reverb on a queued entry shows in its row" $? "$(grep '^E2E QUEUE_FX' "$log")"
  grep -q '^E2E REMOVABLE 2$' "$log" && grep -q '^E2E REMOVED' "$log"; check "C the owner removed the 2 entries left after the skip" $?
  grep -q '^E2E REMOVED focus=queue-title$' "$log"; check "C focus stays on the queue heading after a removal" $? "$(grep '^E2E REMOVED' "$log")"
  grep -q '^E2E FALLBACK mode=queue stage=0:0 state=playing note=Queue mode: playing your audio until someone queues a song.$' "$log"
  check "C with the queue empty, a live share holds the stage in Queue mode and the card says so" $? "$(grep '^E2E FALLBACK' "$log")"
  grep -q '^E2E QUEUE_BACK failed=0 stage=0:255 note=none share=Next$' "$log"; check "C a queued song takes the stage back from the share, and the share is Next, since that song is the last" $? "$(grep '^E2E QUEUE_BACK' "$log")"
  grep -q "^E2E WAITING title=Shares wait while the queue plays items=1 who=ada (you) row=false$" "$log"
  check "C a second queued song means the share no longer plays next, so it waits in the dashed card and has no row of its own" $? "$(grep '^E2E WAITING' "$log")"
  grep -q '^E2E MENU groups=One at a time|Everyone at once one=Open,Elected,Round robin,Queue all=Multi options=5 pressed=Queue$' "$log"
  check "C the open mode chip groups Open, Elected, Round robin and Queue under One at a time and Multi under Everyone at once, and marks Queue" $? "$(grep '^E2E MENU' "$log")"
  grep -q '^E2E SHARE_BACK stage=0:0 note=Queue mode: playing your audio until someone queues a song.$' "$log"
  check "C the share gets the stage back when the queue empties" $? "$(grep '^E2E SHARE_BACK' "$log")"
  grep -q '^E2E SHARE_STOPPED live=false stage=none note=Queue mode: queue a song or share some audio to start the stage.$' "$log"
  check "C with nothing shared, the empty stage says what starts it" $? "$(grep '^E2E SHARE_STOPPED' "$log")"
  grep -q '^E2E YT_OFFER notice=true commands=true open=false$' "$log"
  check "C the queue bar offers Enable YouTube links, the notice and closed install commands, while its link box is in use" $? "$(grep '^E2E YT_OFFER ' "$log")"
  grep -q '^E2E YT_ON offer=false ytdlp=true versions=2026.12.06,2.9.8 focus=queue-link-input$' "$log"
  check "C one click installs yt-dlp and Deno, and focus goes to the paste box" $? "$(grep '^E2E YT_ON' "$log")"
  grep -q '^E2E SEARCH count=3 role=combobox expanded=true controls=true list=listbox paused=true thumbs=2 remote=0 button=Search marked=0 said=3 results. Use the up and down arrow keys to choose one. rows=Night Drive (Official Audio) / The Null Sinks / 3:34 | Night Drive (Live at the Sine Wave Festival, full set) / Sine Wave Festival / 1:02:03 | Night Drive Radio 24/7 / Lo-fi Null / Live$' "$log"
  check "C words in the link box list three YouTube results after a pause, each with its title, channel and length, two with a thumbnail from a data: URL, none marked yet, in a listbox whose count the screen reader hears" $? "$(grep '^E2E SEARCH ' "$log")"
  [ "$(args_end "$OUT/c-search-1.args")" = "--|ytsearch3:night drive" ] && grep -qx -- '--flat-playlist' "$OUT/c-search-1.args" &&
    grep -qx -- '--simulate' "$OUT/c-search-1.args" && grep -q '^deno:/' "$OUT/c-search-1.args" && ! grep -qx -- '-o' "$OUT/c-search-1.args"
  check "C the search runs AudioMosh's yt-dlp with its Deno, no download, and the words as the last argument after --" $? "$(args_end "$OUT/c-search-1.args")"
  grep -q '^E2E SEARCH_KEYS walk=0,1,2 marked=2 live=true queued=0 error=Live streams cannot be queued.$' "$log"
  check "C the arrow keys walk the results, one marked at a time, and Enter on the live one queues nothing and says why" $? "$(grep '^E2E SEARCH_KEYS' "$log")"
  grep -q '^E2E SEARCH_PICK wrapped=0 queued=Night Drive (Official Audio) text="" list=false focus=queue-link-input$' "$log"
  check "C ArrowDown wraps to the first result, and Enter queues it, clears the box and keeps the focus" $? "$(grep '^E2E SEARCH_PICK' "$log")"
  [ "$(args_end "$OUT/c-pick.args")" = "--|https://www.youtube.com/watch?v=AudioMosh01" ]
  check "C the picked result is fetched by the watch link AudioMosh builds from its id, not the link in yt-dlp's output" $? "$(args_end "$OUT/c-pick.args")"
  grep -q '^E2E SEARCH_PASTE expanded=false list=false busy=false button=Search text=--exec touch pwned$' "$log" && [ "$pasted" = 1 ]
  check "C pasted words wait in the box: three pauses later nothing is listed and yt-dlp has not run again" $? "$(grep '^E2E SEARCH_PASTE' "$log") runs=$pasted"
  grep -q '^E2E SEARCH_ESC expanded=false list=false text=--exec touch pwned queue=0$' "$log"
  check "C Escape closes the results and keeps the words" $? "$(grep '^E2E SEARCH_ESC' "$log")"
  [ "$(args_end "$OUT/c-search-2.args")" = "--|ytsearch3:--exec touch pwned" ] && [ ! -e "$OUT/c-search-3.args" ]
  check "C Enter searches the pasted words, which start with -- and stay one search argument, and the two searches ran yt-dlp twice" $? "$(args_end "$OUT/c-search-2.args") $(ls "$OUT"/c-search-*.args 2>/dev/null | wc -l) runs"
  grep -q '^E2E YT_SETTINGS ytdlp=2026.12.06 deno=2.9.8$' "$log"; check "C Settings shows the installed versions" $? "$(grep '^E2E YT_SETTINGS' "$log")"
  grep -q '^E2E YT_UPDATE yt-dlp 2026.12.06 and Deno 2.9.8 are the latest.$' "$log"; check "C Update now finds both current" $? "$(grep '^E2E YT_UPDATE' "$log")"
  grep -q '^E2E YT_REMOVED installed=false left=null$' "$log"; check "C Remove deletes AudioMosh's copies" $? "$(grep '^E2E YT_REMOVED' "$log")"
  grep -q '^E2E YT_OFFER_AGAIN' "$log"; check "C the queue bar offers the button again after Remove" $?
  [ ! -e "$SECRET/c-app.key.tools/yt-dlp" ] && [ ! -e "$SECRET/c-app.key.tools/deno" ]; check "C no yt-dlp or Deno left in the app's folder" $?
  grep -q '^E2E LIB_KEEP_OPEN tab=settings-tab-library focus=library-keep$' "$log"; check "C Library's Change in Settings link opens Settings on Library, at Save every download" $? "$(grep '^E2E LIB_KEEP_OPEN' "$log")"
  grep -q '^E2E STAGE_KEEP first=keep state=kept pressed=true disabled=true ' "$log"
  check "C Keep in the stage bar copies the pasted song on stage into the library and says Kept" $? "$(grep '^E2E STAGE_KEEP' "$log")"
  grep -q '^E2E KEEP_PRESSED first=keep state=kept pressed=true disabled=true$' "$log"
  check "C the song's queue row offered Keep too, and now says Kept" $? "$(grep '^E2E KEEP_PRESSED' "$log")"
  grep -q '^E2E KEEP_LISTED left=0 entries=1 file=true$' "$log"
  check "C the song left the queue and the library lists it with its file" $? "$(grep '^E2E KEEP_LISTED' "$log")"
  grep -q '^E2E KEEP_REQUEUED queued=1 ' "$log"; check "C the kept song queues from the Library panel" $? "$(grep '^E2E KEEP_REQUEUED' "$log")"
  grep -q '^E2E KEEP_CLEARED queue=0 library=0$' "$log"; check "C the queue and the library are empty again" $? "$(grep '^E2E KEEP_CLEARED' "$log")"
  grep -q '^E2E LIB_KEEP before=false after=true$' "$log"; check "C saving downloads is off until Settings turns it on" $? "$(grep '^E2E LIB_KEEP' "$log")"
  grep -q '^E2E LIB_LINK queued=1 keep=kept$' "$log"; check "C a pasted link queues, and Save every download marks its row Kept" $? "$(grep '^E2E LIB_LINK' "$log")"
  grep -q '^E2E LIB_ADD failed=2 entries=2 download=true local=c-track.wav$' "$log"
  check "C the library lists the saved download and the local file, and refuses a folder and a missing file" $? "$(grep '^E2E LIB_ADD' "$log")"
  grep -Eq '^E2E LIB_PANEL rows=2 shown=2 summary=2 songs · [0-9.]+ MB sizes=[0-9.]+ MB,[0-9.]+ MB$' "$log"
  check "C the Library panel shows both songs, their sizes and the total" $? "$(grep '^E2E LIB_PANEL' "$log")"
  grep -q '^E2E LIB_AGAIN queued=2 pasted=1$' "$log"; check "C Queue in the panel and the same link pasted again both queue" $? "$(grep '^E2E LIB_AGAIN' "$log")"
  local gets; gets=$(grep -c '^GET /c-link.wav' "$OUT/c-web.log" 2>/dev/null)
  [ "$gets" = 1 ]; check "C the link downloaded once: the saved file queued again" $? "GET $gets"
  grep -q '^E2E LIB_REMOVED left=0 summary=No songs yet$' "$log"; check "C both entries removed from the library" $? "$(grep '^E2E LIB_REMOVED' "$log")"
  grep -q '^E2E SEAT_LEFT seats=0 landed=true said=".*bo left the stage' "$log"
  check "C bo leaves its seat: bo's laser lands where the seat was, and the line says so" $? "$(grep '^E2E SEAT_LEFT' "$log")"
  grep -q '^E2E SEAT_SHOWN shot=true$' "$log" && grep -q '^E2E SEAT_TAKEN aim=seat:[0-9]*/0 landed=true said=".*bo put .* on stage' "$log"
  check "C bo takes a seat again: bo's laser lands on its seat, and the line says so" $? "$(grep '^E2E SEAT_TAKEN' "$log")"
  grep -q '^E2E SEAT_FROM saucer=true ' "$log"
  check "C bo's laser starts at bo's saucer, not at bo's row in Ready to play" $? "$(grep '^E2E SEAT_FROM' "$log")"
  grep -q '^E2E SEAT_LEVEL said=".*bo set their seat to 40%' "$log"
  check "C bo sets its seat's level right after taking it: the line says the level, not a second take" $? "$(grep '^E2E SEAT_LEVEL' "$log")"
  grep -Eq '^shot from "bo": seat:[0-9]+/0$' "$OUT/c-bo.err"
  check "C the host aims bo's seat changes at bo's seat" $? "$(grep '^shot from' "$OUT/c-bo.err" | paste -sd '|' -)"
  grep -q '^E2E FAVORITES mine=true spot=settings-button$' "$log" && grep -q '^at work: .*"ada" in favorites' "$OUT/c-bo.err"
  check "C Favorites is a menu with presence: bo hears ada at work in it, ada's alien sits on it, friends see it at Settings" $? "$(grep '^E2E FAVORITES' "$log") | $(grep -m1 'in favorites' "$OUT/c-bo.err")"
  grep -q '^E2E HOST_SHOWN shot=true$' "$log" && grep -q '^E2E HANDED host=bo landed=true ' "$log"
  check "C Make host now fires the app's laser at bo, who hosts after it" $? "$(grep '^E2E HANDED' "$log")"
  grep -q '^E2E HOST_FROM avatar=true covered=true clear=false ' "$log"
  check "C with the app's saucer under the open Everyone here panel, its laser starts at its avatar on the panel" $? "$(grep '^E2E HOST_FROM' "$log")"
  grep -Eq '^shot from "ada": member:[0-9]+$' "$OUT/c-bo.err"
  check "C bo, the new host, hears the shot at itself" $? "$(grep '^shot from "ada"' "$OUT/c-bo.err")"
  [ -d "$SECRET/c-app.key.library" ] && [ -z "$(ls -A "$SECRET/c-app.key.library")" ]
  check "C removing the saved download deleted its file" $?
  [ -s "$track" ]; check "C removing the local file left it on disk" $?
  tone "C mosh join heard the queued file" "$OUT/c-join.wav" 660
  run_effects_charts
}

# Part of C: the queue's effects chain, measured offline. effects_proof renders a tone or noise before
# and after each preset to WAVs, nothing plays, and effects_proof.py measures them with its own numpy
# code and draws c-fx-*.png with the numbers in fx/charts.tsv, which ci.sh uses as captions. The
# names start with the journey's letter, as a PR body's show block names gallery files.
run_effects_charts() {
  local line rc
  "$FX" "$OUT/fx" >"$OUT/fx.log" 2>&1; check "C effects_proof rendered the presets" $? "$(tail -n1 "$OUT/fx.log")"
  [ -s "$OUT/fx/nightcore-after.wav" ] || return
  python3 -I "$HERE/effects_proof.py" "$OUT/fx" "$OUT" >"$OUT/fx-measure.log" 2>&1; rc=$?
  while read -r line; do
    case $line in
      PASS\ *) line=${line#PASS }; check "C ${line%% *} measured" 0 "${line#* }" ;;
      FAIL\ *) line=${line#FAIL }; check "C ${line%% *} measured" 1 "${line#* }" ;;
    esac
  done <"$OUT/fx-measure.log"
  [ "$rc" = 0 ] || grep -q '^FAIL ' "$OUT/fx-measure.log" || check "C effects charts" 1 "$(tail -n1 "$OUT/fx-measure.log")"
  for line in nightcore slowed pitch tempo bass; do
    [ -s "$OUT/c-fx-$line.png" ]; check "C chart c-fx-$line" $? "target/verify/c-fx-$line.png"
  done
}

# media_fixture <dir>: tagged tracks for mpv, each in its own folder with its cover, where
# mpv-mpris looks for art.
media_fixture() {
  local d=$1
  rm -r -f -- "$d" && mkdir -p "$d/1" "$d/2" "$d/3" || return 1
  ffmpeg -nostdin -loglevel error -f lavfi -i sine=frequency=330:duration=300 \
    -metadata title="Night Drive" -metadata artist="Mosh Test" -c:a flac "$d/1/track.flac" &&
    ffmpeg -nostdin -loglevel error -f lavfi -i sine=frequency=392:duration=300 \
      -metadata title="Second Wind" -metadata artist="Mosh Test" -c:a flac "$d/2/track.flac" &&
    convert -size 300x300 gradient:'#ff6a3d-#4b3dff' "$d/1/cover.jpg" &&
    convert -size 300x300 gradient:'#2bd4a4-#122a5c' "$d/2/cover.jpg" &&
    python3 "$HERE/beat.py" make "$d/3/beat.wav" &&
    ffmpeg -nostdin -loglevel error -i "$d/3/beat.wav" -metadata title="Low End" -metadata artist="Mosh Test" \
      -c:a flac "$d/3/track.flac" && rm -f -- "$d/3/beat.wav" &&
    convert -size 300x300 gradient:'#ff2d95-#ffb02e' "$d/3/cover.jpg"
}

# media_sink <journey>: sets MEDIA_SINK to the null sink mpv may play into, and MPV_DIR to the folder
# of its IPC sockets, once per run. Locally it loads a null sink, and fails, saying why, without
# mpv, mpv-mpris, ffmpeg, pactl or a session bus. CI's sink is ci.sh's mosh-null.
media_sink() {
  if [ -z "$MEDIA_SINK" ]; then
    if [ -n "$CI_MODE" ]; then
      MEDIA_SINK=mosh-null
    elif ! command -v mpv >/dev/null || [ -z "$(mpris_plugin)" ] || ! command -v ffmpeg >/dev/null ||
      ! command -v pactl >/dev/null || [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
      say "--- $1: skipped, it needs mpv, mpv-mpris, ffmpeg, pactl and a session bus"
      return 1
    else
      MEDIA_SINK=mosh-verify-null
      NULL_MODULE=$(pactl load-module module-null-sink "sink_name=$MEDIA_SINK") || NULL_MODULE=
    fi
  fi
  [ -n "$MPV_DIR" ] || MPV_DIR=$(mktemp -d /tmp/mosh-mpv.XXXXXX) || return 1
}

# mpv_ipc <socket> <command>: sends mpv one JSON command array over its IPC socket.
mpv_ipc() {
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(2); s.connect(sys.argv[1])
s.sendall(b"{\"command\": " + sys.argv[2].encode() + b"}\n")' "$1" "$2"
}

# Run D: mpv plays three tagged tracks into a null sink, silent but for the third, journey G's beat,
# which loud_player turns up for the backdrop's glow after a second Discord check. The app hosts,
# shares mpv with "Show what's playing" on and puts it on stage; `mosh join --love` prints the songs
# it hears and loves each, which the app shows as a toast. When the app shows the first song, mpv
# moves to the second, then pauses and plays again. Then the app turns the switch off.
run_app_shows_playing() {
  media_sink D || return
  local sink=$MEDIA_SINK
  say "--- D: app shares mpv with Show what's playing on, mosh joins and hears the songs"
  local log=$OUT/d-app.log; : >"$log"
  local -A glow_cpu=()
  local loud=$OUT/d-loud; rm -f "$loud"
  media_fixture "$OUT/d-media"; check "D media fixture" $?
  wait_for 10 null_sink "$sink"; check "D $sink is a null sink" $?
  [ -s "$OUT/d-media/3/cover.jpg" ] && null_sink "$sink" || return
  local ipc=$MPV_DIR/ipc
  launch_player "$sink" "$ipc" "$OUT/d-mpv.log" "$OUT/d-media/1/track.flac" "$OUT/d-media/2/track.flac" "$OUT/d-media/3/track.flac"
  local player=$LAUNCHED
  local js; js=$(cat "$E2E/lib.js" "$E2E/playing.js")
  printf '%s' "${js//__TRACK__/$OUT/d-media/2/track.flac}" >"$OUT/d-script.js"
  rec_start d
  # Saved a day ago, so the manager dates it Yesterday.
  printf '{"favorites":[{"title":"Moon 🌙 Drive","artist":"Mosh Test","atMs":%s}]}' \
    "$(($(date +%s) * 1000 - 86400000))" >"$SECRET/d-app.key.favorites.json"
  APP_TIMEOUT=180 launch_app none "$OUT/d-script.js" "$SECRET/d-app.key" "$OUT/d-app.fifo" "$OUT/d-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot d-lobby
  wait_for 60 has_file "$SECRET/d.ticket"; check "D app hosted (ticket issued)" $?
  [ -s "$SECRET/d.ticket" ] || { kill "$app" "$player" 2>/dev/null; return; }
  launch_mosh none "$SECRET/d.ticket" /dev/null "$OUT/d-join.err" \
    join - --name guest --identity "$SECRET/d-guest.key" --listen stage --relays disabled --duration 180 --love
  local peer=$LAUNCHED
  wait_for 30 has_line "$log" APPS && shot d-share
  # From just before the app hearts Night Drive: its alien cheers, then dances. In the background,
  # so the toast's shot is not held up.
  local clipping=
  if wait_for 60 has_line "$log" CLIP; then clip d-dance 5 & clipping=$!; fi
  wait_for 30 has_line "$log" SAVED && shot d-saved
  wait_for 60 has_line "$log" LOVED && shot d-loved
  wait_for 30 has_line "$log" BADGE && shot d-fans-still
  # THEME1 comes once the first cover's colors have settled, and THEME2 once the second's have.
  if wait_for 60 has_line "$log" THEME1; then
    shot d-song1
    rec_window d-theme
    mpv_ipc "$ipc" '["playlist-next"]'
    check "D mpv moved to the second track" $?
    if wait_for 40 has_line "$log" THEME2; then
      shot d-song2
      sleep 3
      rec_window_stop
      mpv_ipc "$ipc" '["set_property", "pause", true]'
      check "D mpv paused" $?
      if wait_for 40 has_line "$log" PAUSED; then
        shot d-paused
        mpv_ipc "$ipc" '["set_property", "pause", false]'
        check "D mpv plays again" $?
      fi
    fi
    if wait_for 60 has_line "$log" GLOW_READY; then
      mpv_ipc "$ipc" '["playlist-next"]'
      check "D mpv moved to the beat" $?
      loud_player "$player" "$ipc" "$loud"
      check "D mpv plays the beat at 100, into the null sink, only after a second Discord check" $? "$(cat "$loud" 2>/dev/null)"
      local side secs rec xpid xjob; xpid=$(pgrep -o -x Xvfb)
      for side in on off; do
        wait_for 90 has_line "$log" "GLOW_START $side " || continue
        secs=10 rec=10; [ "$side" = off ] && secs=6 rec=8
        rec_card "d-glow-$side" "$log" "$rec" "GLOW_START $side "
        xjob=; [ -n "$xpid" ] && { python3 "$HERE/cpu.py" "$xpid" "$secs" >"$OUT/d-xcpu-$side" & xjob=$!; }
        glow_cpu[$side]=$(python3 "$HERE/cpu.py" "$app" "$secs")
        [ -n "$xjob" ] && wait "$xjob"
        glow_cpu[$side]="app ${glow_cpu[$side]:-?}%, X ${xjob:+$(cat "$OUT/d-xcpu-$side" 2>/dev/null)}%"
        if [ "$side" = on ]; then
          wait_for 30 has_line "$log" GLOW_PAUSE && mpv_ipc "$ipc" '["set_property", "pause", true]'
          wait_for 30 has_line "$log" "GLOW paused " && mpv_ipc "$ipc" '["set_property", "pause", false]'
        fi
      done
      wait_for 90 has_line "$log" "GLOW still "
      quiet_player "$player" "$ipc"
    fi
    wait_for 40 has_line "$log" FAVMGR && shot d-favorites
    wait_for 20 has_line "$log" FAVMARKS && shot d-search
    wait_for 20 has_line "$log" APPEARANCE && shot d-appearance
    wait_for 20 has_line "$log" LIBSAVED && shot d-library
    wait_for 20 has_line "$log" LIBREMOVED && shot d-removed
    wait_for 40 has_line "$log" "HINT " && shot d-hint && crop_card d-hint "$log"
  fi
  # Before the app exits: the secret folder holds its identity, and its favorites beside it.
  local favs; favs=$(cat "$SECRET/d-app.key.favorites.json" 2>/dev/null)
  # The cover saved from the song's art, beside them: one 64 px JPEG named by the favorite's key.
  local covers; covers=$(cd "$SECRET/d-app.key.favorite-covers" 2>/dev/null && for f in *; do
    printf '%s %s %s\n' "$f" "$(stat -c %s "$f")" "$(ffprobe -v error -show_entries stream=width,height -of csv=p=0 "$f" 2>/dev/null)"
  done)
  wait "$app"; local rc=$?
  rec_stop
  rec_window_stop
  [ -n "$clipping" ] && wait "$clipping"
  kill "$peer" "$player" 2>/dev/null; wait "$peer" "$player" 2>/dev/null
  sleep 0.5
  check "D app exit 0" "$rc" "exit $rc"
  grep -q '^E2E SWITCH default=false' "$log"; check "D Show what's playing starts off for mpv" $?
  grep -q '^E2E SWITCH on=true' "$log"; check "D the share sheet turns it on" $?
  grep -q '^E2E APPS hint=true' "$log"; check "D the share sheet tells the sharer to keep the player at full" $?
  grep -q '^E2E SHARED state=live' "$log"; check "D share is live in the UI" $?
  local one two
  one=$(grep '^E2E SONG1' "$log"); two=$(grep '^E2E SONG2' "$log")
  grep -q 'title=Night Drive artist=Mosh Test art=128x128 data=true bar=true barSong=none mine=Night Drive · Mosh Test On stage$' <<<"$one"
  check "D the stage shows mpv's song, its artist and its art, and Your audio marks the share On stage" $? "$one"
  grep -q 'title=Second Wind artist=Mosh Test art=128x128 data=true bar=true barSong=none mine=Second Wind · Mosh Test On stage$' <<<"$two"
  check "D the stage follows the track change" $? "$two"
  # The room's colors follow the cover: each song sets its own accent and mood on the root, and white text
  # on the strong accent keeps 4.5:1 for both, measured in the page.
  local t1 t2 a1 a2 m1 m2 c1 c2
  t1=$(grep '^E2E THEME1 ' "$log"); t2=$(grep '^E2E THEME2 ' "$log")
  grep -q ' mood=album accent=#[0-9a-f]\{6\} ' <<<"$t1" && grep -q ' mood=album accent=#[0-9a-f]\{6\} ' <<<"$t2"
  check "D with Album art each cover sets the accent and the mood on the root" $? "$t1 | $t2"
  a1=$(sed -nE 's/.* accent=(#[0-9a-f]+) .*/\1/p' <<<"$t1"); a2=$(sed -nE 's/.* accent=(#[0-9a-f]+) .*/\1/p' <<<"$t2")
  m1=$(sed -nE 's/.* mood1=(#[0-9a-f]+) .*/\1/p' <<<"$t1"); m2=$(sed -nE 's/.* mood1=(#[0-9a-f]+) .*/\1/p' <<<"$t2")
  [ -n "$a1" ] && [ -n "$a2" ] && [ "$a1" != "$a2" ] && [ -n "$m1" ] && [ -n "$m2" ] && [ "$m1" != "$m2" ]
  check "D the two covers give different accents and moods" $? "accent $a1 then $a2, mood $m1 then $m2"
  # Each cover sets its own ground behind the room, the backdrop drifts, and the text keeps 7:1 on the ground.
  local g1 g2 x1 x2
  g1=$(sed -nE 's/.* ground=(#[0-9a-f]+) .*/\1/p' <<<"$t1"); g2=$(sed -nE 's/.* ground=(#[0-9a-f]+) .*/\1/p' <<<"$t2")
  x1=$(sed -nE 's/.* text=([0-9.]+) .*/\1/p' <<<"$t1"); x2=$(sed -nE 's/.* text=([0-9.]+) .*/\1/p' <<<"$t2")
  [ -n "$g1" ] && [ -n "$g2" ] && [ "$g1" != "$g2" ] && grep -q ' drift=running ' <<<"$t1" && grep -q ' drift=running ' <<<"$t2"
  check "D each cover sets its own ground, and the backdrop drifts" $? "ground $g1 then $g2"
  [ -n "$x1" ] && [ -n "$x2" ] && awk -v a="$x1" -v b="$x2" 'BEGIN { exit !(a >= 7 && b >= 7) }'
  check "D the text keeps 7:1 on each cover's ground" $? "$x1 and $x2"
  c1=$(sed -nE 's/.* contrast=([0-9.]+)$/\1/p' <<<"$t1"); c2=$(sed -nE 's/.* contrast=([0-9.]+)$/\1/p' <<<"$t2")
  [ -n "$c1" ] && [ -n "$c2" ] && awk -v a="$c1" -v b="$c2" 'BEGIN { exit !(a >= 4.5 && b >= 4.5) }'
  check "D white on --accent-strong is at least 4.5:1 for both covers" $? "$c1 and $c2"
  local held resumed
  held=$(grep '^E2E PAUSED' "$log"); resumed=$(grep '^E2E RESUMED' "$log")
  grep -q 'state=Paused title=Second Wind artist=Mosh Test art=128x128 data=true bar=true barSong=none mine=Second Wind · Mosh Test On stage dim=true row=Second Wind · Mosh Test rowPaused=true minePaused=true look=haloRibbons drawn=true frames=1$' <<<"$held"
  check "D a paused song stays on the stage card, dimmed, and on the share row and in Your audio, all marked Paused, with the stage visual at rest on one picture" $? "$held"
  grep -q 'state=Playing title=Second Wind artist=Mosh Test art=128x128 data=true bar=true barSong=none mine=Second Wind · Mosh Test On stage dim=false rowPaused=false look=haloRibbons drawn=true frames=[0-9]*' <<<"$resumed" &&
    [ "$(sed -nE 's/.* frames=([0-9]+)$/\1/p' <<<"$resumed")" -ge 5 ]
  check "D playing again shows the same song live, and the stage visual moves again" $? "$resumed"
  # Without the beat at 100 every glow reading means nothing, so a refusal fails them all.
  local refused; refused=$(cat "$loud" 2>/dev/null)
  local glow; glow=$(grep '^E2E GLOW on ' "$log")
  [ -z "$refused" ] && grep -q ' drift=running$' <<<"$glow" && awk '{ for (i = 1; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] } }
    END { exit !(v["max"] >= 0.5 && v["min"] <= 0.1 && v["changes"] >= 2 && v["changes"] <= 7) }' <<<"$glow"
  check "D with Background reacts to the music on, as a new install has it, a glow rises and falls with the beat at the backdrop's 6 updates a second" $? "${refused:+$refused; }$glow; CPU ${glow_cpu[on]:-no reading}"
  [ -z "$refused" ] && grep -q '^E2E GLOW paused max=0.00 ' "$log"
  check "D the glow falls back once the song pauses" $? "${refused:+$refused; }$(grep '^E2E GLOW paused' "$log")"
  [ -z "$refused" ] && grep -q '^E2E GLOW off max=0.00 .* was=little$' "$log"
  check "D with the setting at No the glow rests" $? "${refused:+$refused; }$(grep '^E2E GLOW off' "$log"); CPU ${glow_cpu[off]:-no reading}, with it on ${glow_cpu[on]:-no reading}"
  local still; still=$(grep '^E2E GLOW still ' "$log")
  [ -z "$refused" ] && grep -q ' max=0.00 .* drift=still$' <<<"$still" &&
    awk '{ for (i = 1; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] } } END { exit !(v["before"] > 0.1) }' <<<"$still"
  check "D reduced motion drops a live glow to 0 at once and holds the backdrop still" $? "${refused:+$refused; }$still"
  grep -q '^E2E CLEARED art=false mine=false switch=false' "$log"; check "D turning the switch off clears the song" $? "$(grep '^E2E CLEARED' "$log")"
  grep -q '^E2E HINT failed=0 role=note lead=No clashing with the stage items=3 held=mpv paused while your queued track plays card=' "$log"
  check "D the first time the hand-off pauses mpv, Your audio explains it in a note: a bold lead and three points" $? "$(grep '^E2E HINT ' "$log")"
  grep -q '^E2E HINT_OK gone=true$' "$log"; check "D Got it closes the hint" $? "$(grep '^E2E HINT_OK' "$log")"
  grep -q '^E2E HEART before=off had=1 after=on pressed=true saved=Night Drive · Mosh Test,Moon 🌙 Drive · Mosh Test$' "$log"
  check "D the heart favorites the song on stage" $? "$(grep '^E2E HEART ' "$log")"
  grep -q '^E2E SAVED Saved Night Drive to your favorites, with its cover. thumb=64x64 bump=true$' "$log"
  check "D a toast says the song went to your favorites, with the cover it kept, and the Favorites button bumps" $? "$(grep '^E2E SAVED' "$log")"
  grep -q '^E2E HEART2 state=off$' "$log"; check "D the next song's heart is empty" $? "$(grep '^E2E HEART2' "$log")"
  grep -q '^E2E LOVED guest loved Night Drive$' "$log"
  check "D the app, the song's owner, shows that guest loved it" $? "$(grep '^E2E LOVED' "$log")"
  grep -q '^loved the song on stage$' "$OUT/d-join.err"; check "D mosh join loved the song on stage" $?
  ! grep -q '" loved "' "$OUT/d-join.err"; check "D the guest that loved hears nothing back" $?
  grep -q '^E2E CHEER me=cheer$' "$log"; check "D the app's alien cheers when its member hearts the song" $? "$(grep '^E2E CHEER' "$log")"
  grep -qE '^E2E DANCE me=(cheer|dance) guest=(cheer|dance)$' "$log"
  check "D both aliens cheer or dance while their members love the song on stage" $? "$(grep '^E2E DANCE ' "$log")"
  grep -q '^E2E DANCING me=dance guest=dance$' "$log"; check "D after the cheer, both dance" $? "$(grep '^E2E DANCING' "$log")"
  grep -q '^E2E BADGE reduce=grid,grid anim=none$' "$log"
  check "D with reduced motion the aliens keep still and show a heart badge" $? "$(grep '^E2E BADGE ' "$log")"
  grep -q '^E2E BADGE_OFF full=none$' "$log"; check "D with full motion the badge hides" $? "$(grep '^E2E BADGE_OFF' "$log")"
  grep -qE '^E2E FANS2 me=bob guest=(cheer|dance)$' "$log"
  check "D the next song clears the app's flag, the guest's comes back for it, and the app's alien bobs along" $? "$(grep '^E2E FANS2' "$log")"
  grep -q '^fans: "ada" "guest"$' "$OUT/d-join.err"; check "D mosh join sees both members love the song" $? "$(grep '^fans:' "$OUT/d-join.err" | head -3)"
  grep -q '^E2E FAVMGR rows=2 title=Night Drive cover=64x64 data=true focus=favorites-search summary=2 songs dates=Today,Yesterday$' "$log"
  check "D the stage card's Favorites button opens the manager, with the song, its 64 px cover, the dates Today and Yesterday, and the search focused" $? "$(grep '^E2E FAVMGR' "$log")"
  grep -q '^E2E FAVMARKS rows=2 marks=Drive,Drive$' "$log"
  check "D the search marks Drive in both songs, after the emoji in Moon 🌙 Drive too" $? "$(grep '^E2E FAVMARKS' "$log")"
  grep -q '^E2E FAVNONE true$' "$log"; check "D a search with no match says so" $? "$(grep '^E2E FAVNONE' "$log")"
  grep -q '^E2E FAVUNDO removed rows=0 toast=Undo back rows=1 title=Night Drive cover=64x64 data=true$' "$log"
  check "D Delete removes the song, and Undo brings it back with its cover" $? "$(grep '^E2E FAVUNDO' "$log")"
  grep -qE '^E2E FAVCLOSE presses=[1-4] open=false focus=favorites-button$' "$log"
  check "D Esc closes the manager, and focus goes back to the Favorites button" $? "$(grep '^E2E FAVCLOSE' "$log")"
  grep -q '^E2E FAVCOUNT 2 songs on this computer. open=true$' "$log"
  check "D Settings shows the count and a button to the manager" $? "$(grep '^E2E FAVCOUNT' "$log")"
  grep -qE '^[0-9a-f]{16}\.jpg [0-9]+ 64,64$' <<<"$covers" && [ "$(wc -l <<<"$covers")" -eq 1 ] \
    && awk '{ exit !($2 <= 4096) }' <<<"$covers"
  check "D the cover is one 64 px JPEG of at most 4 KiB, named by the favorite's key" $? "$covers"
  grep -q '^E2E APPEARANCE accent=album mood=album$' "$log"; check "D Settings shows Album art picked, as a new install has it" $? "$(grep '^E2E APPEARANCE' "$log")"
  grep -q '^E2E LIBSAVED pressed=true label=Favorite Second Wind saved=Second Wind,Night Drive,Moon 🌙 Drive toast=Saved Second Wind to your favorites.$' "$log"
  check "D a Library entry's heart saves its song, and a toast says so" $? "$(grep '^E2E LIBSAVED' "$log")"
  grep -q '^E2E LIBREMOVED pressed=false label=Favorite Second Wind saved=Night Drive,Moon 🌙 Drive toast=Removed Second Wind from your favorites.$' "$log"
  check "D pressed again, the Library heart removes the song, and a toast says so" $? "$(grep '^E2E LIBREMOVED' "$log")"
  python3 -I -c '
import json, sys
f = json.loads(sys.argv[1])["favorites"]
n = [x for x in f if x["title"] == "Night Drive"]
sys.exit(not (len(f) == 2 and len(n) == 1 and n[0]["artist"] == "Mosh Test" and n[0]["atMs"] > 0))' "$favs" 2>/dev/null
  check "D favorites.json keeps the title, artist and date" $? "$favs"
  grep -q '^playing on 0:0: "Night Drive" by "Mosh Test" (art [0-9]* bytes)' "$OUT/d-join.err"
  check "D mosh join hears the song with its art" $?
  grep -q '^playing on 0:0: "Second Wind" by "Mosh Test" (art [0-9]* bytes)' "$OUT/d-join.err"
  check "D mosh join hears the track change" $?
  grep -q '^playing on 0:0: "Second Wind" by "Mosh Test" (art [0-9]* bytes) (paused)$' "$OUT/d-join.err"
  check "D mosh join hears the song paused" $?
  sed -n '/"Second Wind".*(paused)$/,$p' "$OUT/d-join.err" | grep -q '^playing on 0:0: "Second Wind" by "Mosh Test" (art [0-9]* bytes)$'
  check "D mosh join hears it play again" $?
  sed -n '/"Second Wind"/,$p' "$OUT/d-join.err" | grep -q '^playing: nothing'
  check "D mosh join hears the song cleared" $?
}

# Run E: a tone app plays into the null sink and `mosh host` shares it. While `mosh join` records what a
# friend hears, the app's own volume goes 1.0, 0.5, 0.1, muted and 1.0 again, 3 s each and 5 s for
# the last, as a mixer slider sets it. Each step plays its own frequency, so levels.py finds it in a
# recording whatever the delay. The null sink's monitor records the app's own output, which is what
# AudioMosh sent before it undid the app's volume. levels.py measures both and draws e-levels.png.
run_app_volume() {
  local sink=mosh-null
  if [ -z "$CI_MODE" ]; then
    if ! command -v pw-play >/dev/null || ! command -v pw-record >/dev/null || ! command -v pw-cli >/dev/null ||
      ! command -v pactl >/dev/null; then
      say "--- E: skipped, it needs pw-play, pw-record, pw-cli and pactl"
      return
    fi
    sink=mosh-verify-null
    [ -n "$NULL_MODULE" ] || NULL_MODULE=$(pactl load-module module-null-sink "sink_name=$sink") || NULL_MODULE=
  fi
  say "--- E: mosh shares a tone app at app volume 1.0, 0.5, 0.1 and muted, mosh join records it"
  wait_for 10 null_sink "$sink"; check "E $sink is a null sink" $?
  python3 -I "$HERE/levels.py" fixture "$OUT/e-tone.wav"; check "E tone fixture" $?
  null_sink "$sink" && [ -s "$OUT/e-tone.wav" ] || return
  launch_mosh none /dev/null "$OUT/e-host.fifo" "$OUT/e-host.err" \
    host --name host --publish app:mosh-level-tone --identity "$SECRET/e-host.key" --relays disabled --duration 60
  local host=$LAUNCHED
  wait_for 30 has_file "$SECRET/e.ticket"; check "E mosh host ready (ticket issued)" $?
  [ -s "$SECRET/e.ticket" ] || { kill "$host" 2>/dev/null; return; }
  launch_mosh "wav:$OUT/e-join.wav" "$SECRET/e.ticket" /dev/null "$OUT/e-join.err" \
    join - --name guest --identity "$SECRET/e-guest.key" --listen solo:0:0 --relays disabled --duration 45
  local peer=$LAUNCHED
  wait_for 30 grep -q '^joined as member' "$OUT/e-join.err"; check "E mosh join joined" $?
  # A capture of the sink's monitor: it records, and plays nothing.
  pw-record --target "$sink" -P '{ stream.capture.sink = true node.dont-reconnect = true node.dont-fallback = true }' \
    --format f32 --rate 48000 --channels 2 "$OUT/e-app.wav" </dev/null >/dev/null 2>"$OUT/e-monitor.err" &
  local monitor=$!; PIDS+=("$monitor")
  sleep 2
  launch_tone "$sink" "$OUT/e-tone.wav" "$OUT/e-tone.log"
  local player=$LAUNCHED t0=$LAUNCHED_AT id=
  TONE_ID=
  wait_for 5 has_tone_node; id=$TONE_ID
  [ -n "$id" ]; check "E the tone app plays into $sink" $? "node $id"
  if [ -n "$id" ]; then
    # WirePlumber restores the tone's last volume, so the steps start from full, and end there. Each
    # step is set at its time in the tone, counted from the player's start, so a slow pw-cli or
    # pw-dump delays one step and not the ones after it.
    local step at err set=0
    for step in '{ volume: 1.0, mute: false, channelVolumes: [ 1.0, 1.0 ] }@0' \
      '{ channelVolumes: [ 0.5, 0.5 ] }@3.1' '{ channelVolumes: [ 0.1, 0.1 ] }@6.1' '{ mute: true }@9.1' \
      '{ mute: false, channelVolumes: [ 1.0, 1.0 ] }@12.1'; do
      at=${step##*@}
      [ "$at" = 0 ] || sleep_until "$(awk -v a="$t0" -v b="$at" 'BEGIN { printf "%.3f", a + b }')"
      # pw-cli exits 0 on an error too, and prints it on stderr.
      err=$(pw-cli set-param "$id" Props "${step%@*}" 2>&1 >/dev/null) && [ -z "$err" ] && set=$((set + 1))
    done
    [ "$set" = 5 ]; check "E pw-cli set all five volume steps, the last one back to full" $? "$set of 5"
  fi
  wait "$player"
  sleep 1
  kill -INT "$monitor" 2>/dev/null; wait "$monitor" 2>/dev/null
  # Ctrl-C, which the CLI takes as the end of its stay: the WAV is finished.
  kill -INT "$peer" "$host" 2>/dev/null; wait "$peer" "$host" 2>/dev/null
  local r
  r=$(python3 -I "$HERE/levels.py" "$OUT/e-join.wav" "$OUT/e-app.wav" "$OUT/e-levels.png" 2>&1)
  grep -q '^held=1' <<<"$r"
  check "E the friend hears the app at full level at app volume 1.0, 0.5 and 0.1" $? "$(grep '^step=' <<<"$r" | tr '\n' ' ')"
  grep -q ' silent=1' <<<"$r"; check "E the friend hears the muted app as silence" $?
  grep -q ' followed=1' <<<"$r"; check "E the app's own output follows its volume, so the volume did change" $? "$(tail -n1 <<<"$r")"
  if command -v sox >/dev/null && [ -s "$OUT/e-join.wav" ]; then
    sox "$OUT/e-join.wav" -n remix 1 rate 4k spectrogram -x 900 -y 257 \
      -t "E: what the friend heard, app volume 1.0, 0.5, 0.1, muted, 1.0" -o "$OUT/e-heard.png"
  fi
}

run_personal_queue() {
  say "--- H: in Open mode the app puts mosh join's queue on stage, then claims the free stage"
  local log=$OUT/h-app.log; : >"$log"
  python3 -I "$HERE/stages.py" fixture "$OUT"; check "H two test tracks, 440 and 660 Hz" $?
  local js; js=$(cat "$E2E/lib.js" "$E2E/spotlight.js")
  js=${js//__ONE__/$OUT/h-one.wav}
  printf '%s' "${js//__TWO__/$OUT/h-two.wav}" >"$OUT/h-script.js"
  rec_start h
  launch_app "wav:$OUT/h-app.wav" "$OUT/h-script.js" "$SECRET/h-app.key" "$OUT/h-app.fifo" "$OUT/h-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/h.ticket"; check "H app hosted (ticket issued)" $?
  [ -s "$SECRET/h.ticket" ] || { kill "$app" 2>/dev/null; return; }
  wait_for 60 has_line "$log" LIFTED && shot h-move
  wait_for 60 has_line "$log" MOVED
  launch_mosh "wav:$OUT/h-join.wav" "$SECRET/h.ticket" /dev/null "$OUT/h-join.err" \
    join - --name guest --identity "$SECRET/h-guest.key" --listen stage --relays disabled --duration 27 \
    --queue "$OUT/h-one.wav" --queue "$OUT/h-two.wav"
  local peer=$LAUNCHED
  wait_for 60 has_line "$log" PICK && shot h-pick
  wait_for 60 has_line "$log" TURN && shot h-turn
  wait_for 30 has_line "$log" PUCKS && shot h-pucks
  wait_for 30 has_line "$log" PUCK_FOCUS && shot h-focus
  wait_for 30 has_line "$log" SPOTLIGHT && shot h-spotlight
  wait_for 30 has_line "$log" CREW_QUIET && shot h-crew
  wait_for 30 has_line "$log" CLAIMED && shot h-claimed
  wait "$app"; local rc=$?
  rec_stop
  wait "$peer"; local prc=$?
  sleep 0.5
  check "H app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/h-app.err"
  check "H mosh join exit 0" "$prc" "exit $prc"
  grep -q '^E2E QUEUED failed=0 room=a,b,c grips=3$' "$log"
  check "H three of the app's own songs queue, and each shows a grip in its fold" $? "$(grep '^E2E QUEUED' "$log")"
  grep -q '^E2E LIFTED pressed=true shown=c,a,b room=a,b,c focus=true label=Move <title> help=Space picks it up, the arrow keys move it, Space puts it down, Escape puts it back said=h-one, position 1 of 3\.$' "$log"
  check "H Space picks the third song up and two ArrowUp move it to the top of the fold: the grip is pressed, named for the song and described by the keys, the preview shows it first and the room has not changed" $? "$(grep '^E2E LIFTED' "$log")"
  grep -q '^E2E KEYS room=c,a,b shown=c,a,b pressed=false focus=true said=h-one moved to position 1 of 3\.$' "$log"
  check "H Space puts it down: the room's queue now runs c, a, b, the grip is released and keeps the focus" $? "$(grep '^E2E KEYS' "$log")"
  grep -q '^E2E DRAG pressed=true over=c,b,a room=c,b,a shown=c,b,a pressed_after=false$' "$log"
  check "H a pointer drag of b onto a's row previews c, b, a, and on release the room's queue runs c, b, a" $? "$(grep '^E2E DRAG' "$log")"
  grep -q '^E2E MOVED left=0 focus1=fold-remove-b focus2=stage-0-255$' "$log"
  check "H the removals leave the queue empty, the focus goes to the next song's Remove, and once the fold closes it stays on the row's play button, not the page" $? "$(grep '^E2E MOVED' "$log")"
  grep -q '^E2E OWN_PLAY label=Put your queue on stage title=Put on stage$' "$log"
  check "H in Open mode the app's own queue row keeps its name, Put your queue on stage" $? "$(grep '^E2E OWN_PLAY' "$log")"
  grep -q '^E2E FOLD_REPEAT chip=×3 sr=, plays 3 times$' "$log"
  check "H a song that plays 3 times shows the ×3 chip in the row's fold, and says so after its title" $? "$(grep '^E2E FOLD_REPEAT' "$log")"
  grep -q '^E2E NO_SONG sub=No song shown$' "$log"; check "H the app's tone share shows no song, and its row says so" $? "$(grep '^E2E NO_SONG' "$log")"
  grep -q "^E2E PICK label=Put guest's queue on stage disabled=false$" "$log"
  check "H the guest's queue row has a stage button named for the guest" $? "$(grep '^E2E PICK' "$log")"
  grep -q "^E2E PUCKS expanded=false rows=0 pucks=2 name=Show guest's queue play=Put guest's queue on stage mark=On stage$" "$log"
  check "H the list's chevron folds it to two pucks, the guest's named Show guest's queue, each play button keeping its name" $? "$(grep '^E2E PUCKS' "$log")"
  grep -q '^E2E PUCK_CLICK expanded=true pucks=0 marked=true focus=true$' "$log"
  check "H a click on a puck unfolds the list, marks the app's share row and gives it the focus" $? "$(grep '^E2E PUCK_CLICK' "$log")"
  grep -q '^E2E PUCK_FOCUS marked=false focus=true keyboard=true ring=solid 2px$' "$log"
  check "H once the mark ends, the row still holds the focus and shows a keyboard user's focus ring" $? "$(grep '^E2E PUCK_FOCUS' "$log")"
  grep -q "^E2E TURN stage=1:255 state=playing card=h-one on=true panel=0 note=Queue songs, then take the stage to play them\.$" "$log"
  check "H the app put the guest's queue on stage, and the guest's engine started it: it plays in the app, its track on the guest's row, not in the app's queue" $? "$(grep '^E2E TURN' "$log")"
  grep -q "^E2E SPOTLIGHT stage=none role=status text=The spotlight's free 🎤 button=Take the stage with .* focus=false count=1$" "$log"
  check "H the queue ran out: one spotlight toast, a status that takes no focus, its button named" $? "$(grep '^E2E SPOTLIGHT' "$log")"
  grep -q '^E2E STILL_FREE stage=none count=1$' "$log"
  check "H the app's live share does not take the free stage, and the toast shows once" $? "$(grep '^E2E STILL_FREE' "$log")"
  grep -q '^E2E CREW guest=2 queued ada=Sharing .* quiet=none$' "$log"
  check "H Everyone here gives each member a line: the guest's two queued songs, the app's share" $? "$(grep '^E2E CREW ' "$log")"
  grep -q "^E2E CREW_QUIET guest=Not sharing quiet=guest has nothing to play, so they have no row in Ready to play\.$" "$log"
  check "H once the guest's queue ran out, its line says Not sharing and a note says why it has no row" $? "$(grep '^E2E CREW_QUIET' "$log")"
  grep -q '^E2E CLAIMED stage=0:0 toast=0 focus=stage-title$' "$log"; check "H Take the stage puts the app's share on stage, and the focus on the stage heading" $? "$(grep '^E2E CLAIMED' "$log")"
  sed -n 's/^E2E TIMELINE //p' "$log" >"$OUT/h-timeline.json"
  local r
  r=$(python3 -I "$HERE/stages.py" "$OUT/h-timeline.json" "$OUT/h-join.wav" "$OUT/h-stages.png" 2>&1)
  grep -q '^ok=1$' <<<"$r"
  check "H the stage went ada, the guest's queue, free, ada, and the guest heard both tracks in full" $? "$(head -n1 <<<"$r")"
  if command -v sox >/dev/null && [ -s "$OUT/h-join.wav" ]; then
    sox "$OUT/h-join.wav" -n remix 1 rate 4k spectrogram -x 900 -y 257 \
      -t "H: what the guest heard: its own 440 and 660 Hz tracks, the free stage, then the app's 523 Hz" -o "$OUT/h-heard.png"
  fi
}

run_elected_queue() {
  say "--- P: in Elected mode mosh join's queue wins the vote, then the stage falls to the next most voted"
  local log=$OUT/p-app.log; : >"$log"
  python3 -I "$HERE/stages.py" fixture "$OUT"; check "P two test tracks, 440 and 660 Hz" $?
  local js; js=$(cat "$E2E/lib.js" "$E2E/elected.js")
  printf '%s' "$js" >"$OUT/p-script.js"
  rec_start p
  launch_app "wav:$OUT/p-app.wav" "$OUT/p-script.js" "$SECRET/p-app.key" "$OUT/p-app.fifo" "$OUT/p-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/p.ticket"; check "P app hosted (ticket issued)" $?
  [ -s "$SECRET/p.ticket" ] || { kill "$app" 2>/dev/null; return; }
  launch_mosh "wav:$OUT/p-join.wav" "$SECRET/p.ticket" /dev/null "$OUT/p-join.err" \
    join - --name guest --identity "$SECRET/p-guest.key" --listen stage --relays disabled --duration 30 \
    --publish tone:392 --queue "$OUT/h-one.wav" --queue "$OUT/h-two.wav" --vote queue
  local peer=$LAUNCHED
  wait_for 30 grep -q '^joined as member 1' "$OUT/p-join.err"
  wait_for 60 has_line "$log" TIE && shot p-tie
  wait_for 30 has_line "$log" ARMED && rec_window p-win
  launch_mosh none "$SECRET/p.ticket" /dev/null "$OUT/p-bo.err" \
    join - --name bo --identity "$SECRET/p-bo.key" --listen stage --relays disabled --duration 30 \
    --publish tone:330 --vote 0:0
  local bo=$LAUNCHED
  wait_for 60 has_line "$log" WON && shot p-won
  rec_window_stop
  wait_for 60 has_line "$log" FELL && shot p-fell
  wait "$app"; local rc=$?
  rec_stop
  wait "$peer"; local prc=$?
  wait "$bo"; local brc=$?
  sleep 0.5
  check "P app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/p-app.err"
  check "P mosh join guest exit 0" "$prc" "exit $prc"
  check "P mosh join bo exit 0" "$brc" "exit $brc"
  grep -q '^E2E ELECTED mode=elected stage=0:0 rule=elected$' "$log"
  check "P the mode chip sets Elected, and ada's share keeps the stage" $? "$(grep '^E2E ELECTED' "$log")"
  grep -q "^E2E TIE stage=0:0 queue=1 share=1 label=Vote for guest's queue pressed=false tally=1 vote rows=3$" "$log"
  check "P one vote each for the guest's queue and ada's share, the app's own: the share on stage keeps it, and three rows show the guest's queue with its vote button" $? "$(grep '^E2E TIE' "$log")"
  grep -q "^E2E RUNNER_UP next=true hint=One more vote takes it voters=Voted by guest share=50%$" "$log"
  check "P the guest's queue, tied with the share on stage, is Next: one more vote takes it, its voter's alien named, the share's bar at half the votes" $? "$(grep '^E2E RUNNER_UP' "$log")"
  grep -q '^E2E WON stage=1:255 state=playing queue=2 pressed=true tally=2 votes$' "$log"
  check "P the app's vote makes the guest's queue the most voted: it takes the stage and plays" $? "$(grep '^E2E WON' "$log")"
  grep -q "^E2E WIN share_plus=+1 queue_plus=+1 drop=true flash=true ghost=true landed=true voters=Voted by ada, guest said=guest's queue has the most votes and is on stage\.$" "$log"
  check "P each vote pops +1 on its count and drops its voter's alien in; the win flashes the queue's row, flies its cover to the stage, pulses the stage card and says so" $? "$(grep '^E2E WIN' "$log")"
  grep -q '^E2E FELL stage=0:0 myvote=1:255 queued=0 row=false share=1 vote$' "$log"
  check "P the queue ran out: the stage fell to ada's share, the next most voted, and the app's vote for the empty queue stayed" $? "$(grep '^E2E FELL' "$log")"
  sed -n 's/^E2E TIMELINE //p' "$log" >"$OUT/p-timeline.json"
  local r
  r=$(python3 -I "$HERE/stages.py" elected "$OUT/p-timeline.json" "$OUT/p-join.wav" "$OUT/p-stages.png" 2>&1)
  grep -q '^ok=1$' <<<"$r"
  check "P the stage went ada, the guest's queue, ada, and the guest heard both tracks in full, then ada" $? "$(head -n1 <<<"$r")"
}

# Run F: mpv plays the two tracks of D, silent and into the null sink. `mosh host` shares mpv and
# lets every member press its keys. `mosh join` hears the first song, then presses.py presses
# Next, Previous and Play/Pause twice through its stdin, times each until mpv's own state changes,
# and draws the timeline for the gallery.
run_cli_presses_next() {
  media_sink F || return
  local sink=$MEDIA_SINK
  # The timeline needs PIL. CI's doctor requires it, so only a local run skips.
  if ! python3 -I -c 'import PIL' 2>/dev/null; then
    say "--- F: skipped, it needs Python's PIL for the timeline"
    return
  fi
  say "--- F: mosh shares mpv and lets the room press, mosh join presses Next and mpv skips"
  [ -s "$OUT/d-media/2/track.flac" ] || media_fixture "$OUT/d-media"
  [ -s "$OUT/d-media/2/track.flac" ] && null_sink "$sink"; check "F media fixture and $sink" $?
  [ -s "$OUT/d-media/2/track.flac" ] && null_sink "$sink" || return
  local ipc=$MPV_DIR/f-ipc
  launch_player "$sink" "$ipc" "$OUT/f-mpv.log" "$OUT/d-media/1/track.flac" "$OUT/d-media/2/track.flac"
  local player=$LAUNCHED
  wait_for 20 test -S "$ipc"
  launch_mosh none /dev/null "$OUT/f-host.fifo" "$OUT/f-host.err" \
    host --name h --publish app:mpv --show-playing --let-room-press --relays disabled \
    --identity "$SECRET/f-host.key" --duration 90
  local host=$LAUNCHED
  wait_for 30 has_file "$SECRET/f.ticket"; check "F mosh host ready (ticket issued)" $?
  [ -s "$SECRET/f.ticket" ] || { kill "$host" "$player" 2>/dev/null; return; }
  # The join's stdin carries the ticket, then the keys. Opened read-write, so neither side waits.
  mkfifo "$SECRET/f-keys"
  local keys
  exec {keys}<>"$SECRET/f-keys"
  launch_mosh none "$SECRET/f-keys" /dev/null "$OUT/f-join.err" \
    join - --name guest --identity "$SECRET/f-guest.key" --listen stage --keys-from-stdin \
    --relays disabled --duration 60
  local peer=$LAUNCHED
  printf '%s\n' "$(<"$SECRET/f.ticket")" >&"$keys"
  local heard=1 line
  wait_for 60 grep -q '^playing on 0:0: "Night Drive"' "$OUT/f-join.err" && heard=0
  check "F mosh join hears mpv's first song" "$heard"
  : >"$OUT/f-presses.txt"
  if [ "$heard" = 0 ]; then
    python3 -I "$HERE/presses.py" "$ipc" "$SECRET/f-keys" "$OUT/f-join.err" "$OUT/f-timeline.png" \
      >"$OUT/f-presses.txt" 2>&1
  fi
  # Each line: the key, the room's answer, the delay until mpv changed, and what changed.
  line=$(sed -n 1p "$OUT/f-presses.txt"); grep -qE '^next Done [0-9]+ ms playlist-pos=1$' <<<"$line"
  check "F Next moves mpv to its second track" $? "$line"
  line=$(sed -n 2p "$OUT/f-presses.txt"); grep -qE '^previous Done [0-9]+ ms playlist-pos=0$' <<<"$line"
  check "F Previous moves mpv back to its first track" $? "$line"
  line=$(sed -n 3p "$OUT/f-presses.txt"); grep -qE '^play-pause Done [0-9]+ ms pause=true$' <<<"$line"
  check "F Play/Pause pauses mpv" $? "$line"
  line=$(sed -n 4p "$OUT/f-presses.txt"); grep -qE '^play-pause Done [0-9]+ ms pause=false$' <<<"$line"
  check "F Play/Pause plays mpv again" $? "$line"
  grep -q '^playing on 0:0: "Second Wind"' "$OUT/f-join.err"
  check "F mosh join hears mpv's second song" $?
  identify "$OUT/f-timeline.png" >/dev/null 2>&1; check "F timeline chart" $? "target/verify/f-timeline.png"
  exec {keys}>&-
  kill "$peer" "$host" "$player" 2>/dev/null; wait "$peer" "$host" "$player" 2>/dev/null
  # The host neither pressed nor hears any answer: each goes to the presser alone.
  grep -q '^pressed ' "$OUT/f-host.err"
  check "F the answers go to the presser alone" $((1 - $?))
}

# mpv's value of <property>, over its IPC socket.
mpv_get() { # mpv_get <ipc> <property>
  python3 -I -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1])
s.sendall(json.dumps({"command": ["get_property", sys.argv[2]], "request_id": 7}).encode() + b"\n")
f = s.makefile("rb")
for line in f:
    m = json.loads(line)
    if m.get("request_id") == 7:
        print(json.dumps(m.get("data")))
        break' "$1" "$2"
}

# answers_past <join stderr> <Action> <n>: true once the join printed more than n answers to <Action>.
answers_past() { [ "$(grep -c "^pressed $2 on " "$1")" -gt "$3" ]; }
# mpv_is <ipc> <property> <json value>: true while mpv's <property> is that value.
mpv_is() { [ "$(mpv_get "$1" "$2")" = "$3" ]; }

# mpris_keys <mpv pid>: the stage bar's keys that mpv says over MPRIS it takes now, in the bar's
# order. Play/Pause reads CanPause, since mpv plays throughout. mpv-mpris adds an instance suffix
# when the name is taken, so the name is the one that pid owns. Each busctl call is capped at 5 s,
# as sd-bus would wait 25 s on a player that does not answer.
mpris_keys() {
  local name k out=()
  name=$(timeout 5 busctl --user list --no-legend 2>/dev/null |
    awk -v pid="$1" '$1 ~ /^org\.mpris\.MediaPlayer2\.mpv/ && $2 == pid { print $1; exit }')
  [ -n "$name" ] || { echo "no MPRIS name for pid $1"; return 1; }
  for k in CanGoPrevious:previous CanPause:playPause CanGoNext:next; do
    [ "$(timeout 5 busctl --user get-property "$name" /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player "${k%%:*}" 2>/dev/null)" = "b true" ] &&
      out+=("${k#*:}")
  done
  local IFS=,; echo "${out[*]}"
}

# press_until <fifo fd> <join stderr> <key> <Action> <answer> <ipc>: writes the key until the room
# answers it with <answer>, at most 5 times, 2.2 s apart. Prints the last answer, and mpv's
# playlist-pos just before that press and once it was answered, so a check can tell what that
# press did whatever else moved mpv before it.
press_until() {
  local fd=$1 err=$2 key=$3 action=$4 want=$5 ipc=$6 seen got before after i
  for i in 1 2 3 4 5; do
    seen=$(grep -c "^pressed $action on " "$err")
    before=$(mpv_get "$ipc" playlist-pos)
    printf '%s\n' "$key" >&"$fd"
    got= after=
    wait_for 5 answers_past "$err" "$action" "$seen" &&
      got=$(grep "^pressed $action on " "$err" | sed -n "$((seen + 1))p" | sed 's/.*: //')
    [ "$got" = "$want" ] && { after=$(mpv_get "$ipc" playlist-pos); break; }
    sleep 2.2
  done
  echo "${got:-none} ${before:-none} ${after:-none}"
}

# Run J: mpv plays the two tracks of D and the first again, silent and into the null sink, so the
# second sits mid-list, where every mpv-mpris takes Previous and Next (from 1.2 it takes neither at
# an end of the list). The app hosts, shares mpv and puts it on stage, and its stage bar offers
# exactly the keys mpv says it takes. A `mosh join` guest presses Next, which the host refuses while
# the app does not let the room control its player. The app presses Next on its own stage bar,
# which moves mpv on, and the bar offers Previous too. Then the app turns on "Let the room control
# my player" in Settings, and the guest's Previous moves mpv back.
run_app_offers_keys() {
  [ -n "$CI_MODE" ] || command -v busctl >/dev/null || { say "--- J: skipped, it needs busctl"; return; }
  media_sink J || return
  local sink=$MEDIA_SINK
  say "--- J: app shares mpv and presses Next on its stage bar, mosh join presses Previous only after the app lets the room"
  local log=$OUT/j-app.log; : >"$log"
  [ -s "$OUT/d-media/2/track.flac" ] || media_fixture "$OUT/d-media"
  [ -s "$OUT/d-media/2/track.flac" ] && null_sink "$sink"; check "J media fixture and $sink" $?
  [ -s "$OUT/d-media/2/track.flac" ] && null_sink "$sink" || return
  local ipc=$MPV_DIR/j-ipc
  launch_player "$sink" "$ipc" "$OUT/j-mpv.log" "$OUT/d-media/1/track.flac" "$OUT/d-media/2/track.flac" \
    "$OUT/d-media/1/track.flac"
  local player=$LAUNCHED
  wait_for 20 test -S "$ipc"
  cat "$E2E/lib.js" "$E2E/keys.js" >"$OUT/j-script.js"
  rec_start j
  launch_app none "$OUT/j-script.js" "$SECRET/j-app.key" "$OUT/j-app.fifo" "$OUT/j-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot j-lobby
  wait_for 60 has_file "$SECRET/j.ticket"; check "J app hosted (ticket issued)" $?
  [ -s "$SECRET/j.ticket" ] || { kill "$app" "$player" 2>/dev/null; rec_stop; return; }
  # The join's stdin carries the ticket, then the keys. Opened read-write, so neither side waits.
  mkfifo "$SECRET/j-keys"
  local keys
  exec {keys}<>"$SECRET/j-keys"
  launch_mosh none "$SECRET/j-keys" /dev/null "$OUT/j-join.err" \
    join - --name guest --identity "$SECRET/j-guest.key" --listen stage --keys-from-stdin \
    --relays disabled --duration 100
  local peer=$LAUNCHED
  printf '%s\n' "$(<"$SECRET/j.ticket")" >&"$keys"
  local refused after offers1="" offers2=""
  if wait_for 60 has_line "$log" KEYS; then
    # Before the shot: the app presses Next 8 s after KEYS.
    offers1=$(mpris_keys "$player")
    shot j-keys
    refused=$(press_until "$keys" "$OUT/j-join.err" next Next NotAllowed "$ipc")
    # The answer, then mpv's playlist-pos before the refused press and after its answer.
    [ "$refused" = "NotAllowed 0 0" ]
    check "J the host refuses a guest's Next while the app does not let the room" $? "answer and playlist-pos before and after: $refused"
  fi
  if wait_for 30 has_line "$log" PRESSED; then
    shot j-pressed
    wait_for 5 mpv_is "$ipc" playlist-pos 1
    check "J the app's Next on its stage bar moves mpv to its second track" $? "playlist-pos $(mpv_get "$ipc" playlist-pos)"
  fi
  if wait_for 30 has_line "$log" KEYS2; then
    offers2=$(mpris_keys "$player")
    shot j-song2
  fi
  if wait_for 30 has_line "$log" "CONSENT on="; then
    sleep 1; shot j-settings
    # The app puts the focus on its own Previous before the guest presses.
    wait_for 20 has_line "$log" FOCUSED
    after=$(press_until "$keys" "$OUT/j-join.err" previous Previous Done "$ipc")
    wait_for 5 mpv_is "$ipc" playlist-pos 0 && [ "${after%% *}" = Done ]
    check "J after the switch, the guest's Previous moves mpv back to its first track" $? \
      "answer and playlist-pos before and after: $after; now $(mpv_get "$ipc" playlist-pos)"
  fi
  wait_for 20 has_line "$log" BACK && shot j-back
  wait "$app"; local rc=$?
  rec_stop
  exec {keys}>&-
  kill "$peer" "$player" 2>/dev/null; wait "$peer" "$player" 2>/dev/null
  check "J app exit 0" "$rc" "exit $rc"
  # mpv-mpris 1.2 and later take no Previous on the first track; 0.7 to 1.1 take it on every track.
  local bar1 bar2
  bar1=$(sed -n 's/^E2E KEYS \([a-zA-Z,]*\) roomControl=false$/\1/p' "$log")
  bar2=$(sed -n 's/^E2E KEYS2 \([a-zA-Z,]*\)$/\1/p' "$log")
  [ "$bar1" = "$offers1" ] && [[ $bar1 =~ ^(previous,)?playPause,next$ ]]
  check "J on mpv's first track the stage bar offers the sharer exactly the keys mpv takes, with the room's control off" $? \
    "bar $bar1, mpv $offers1"
  [ "$bar2" = "$offers2" ] && [ "$bar2" = previous,playPause,next ]
  check "J on mpv's second track the stage bar offers Previous, Play/Pause and Next, as mpv takes" $? "bar $bar2, mpv $offers2"
  # Back on the first track, where mpv takes Previous only before mpv-mpris 1.2.
  local refocus
  refocus=$(sed -n 's/^E2E REFOCUS //p' "$log")
  grep -q '^E2E FOCUSED stage-previous$' "$log" &&
    if [[ $bar1 == previous,* ]]; then [ "${refocus%% *}" = gone=false ]; else [ "$refocus" = "gone=true focus=stage-playPause" ]; fi
  check "J when mpv takes Previous away from under the focus, the focus moves to Play/Pause" $? \
    "$(grep '^E2E FOCUSED' "$log"); $refocus"
  grep -q '^E2E PRESSED tick=true status=Next: done\.$' "$log"
  check "J the app's key shows its tick and says it is done" $? "$(grep '^E2E PRESSED' "$log")"
  grep -q '^E2E CONSENT before=false$' "$log" && grep -q '^E2E CONSENT on=true checked=true$' "$log"
  check "J Settings turns on Let the room control my player" $? "$(grep '^E2E CONSENT' "$log" | tr '\n' ' ')"
  grep -q '^playing on 0:0: "Second Wind"' "$OUT/j-join.err"
  check "J mosh join hears the second song" $?
}

# warp <x> <y>: puts the display's pointer there, and prints where it was.
warp() { env "${APP_ENV[@]}" python3 -I "$HERE/pointer.py" "$@"; }
# point <log> <name>: warps to where the page's last "POINT <name> <x> <y>" line says.
point() { local xy; read -r -a xy <<<"$(sed -n "s/^E2E POINT $2 //p" "$1" | tail -n1)"; warp "${xy[@]}"; }

# Run K: the app shows what macOS shows (MOSH_E2E_OS=macos): the Discord reminder, a hazard icon left
# of the audio bar whose toast opens under the pointer, the keyboard focus and a click. It closes the
# reminder by click and by keyboard, and turns it on again in Settings. A second launch with the same
# key, and so the same settings file, shows that a closed reminder stays closed. No peer and no ticket.
run_app_closes_reminder() {
  say "--- K: on macOS the Discord reminder is an icon in the top bar with a toast, and the app closes it, which holds across rooms and restarts"
  local log=$OUT/k-app.log log2=$OUT/k-restart.log; : >"$log"; : >"$log2"
  { cat "$E2E/lib.js"; echo "const RESTART = false;"; cat "$E2E/reminder.js"; } >"$OUT/k-script.js"
  { cat "$E2E/lib.js"; echo "const RESTART = true;"; cat "$E2E/reminder.js"; } >"$OUT/k-restart.js"
  rec_start k
  MOSH_E2E_OS=macos launch_app none "$OUT/k-script.js" "$SECRET/k-app.key" "$OUT/k-app.fifo" "$OUT/k-app.err"
  local app=$LAUNCHED
  local was=()
  wait_for 60 has_line "$log" REMINDER && shot k-reminder
  wait_for 30 has_line "$log" "POINT icon " && read -r -a was <<<"$(point "$log" icon)"
  wait_for 30 has_line "$log" TOAST && shot k-toast
  wait_for 30 has_line "$log" "POINT gap " && point "$log" gap >/dev/null
  wait_for 30 has_line "$log" "POINT toast " && point "$log" toast >/dev/null
  wait_for 30 has_line "$log" "POINT back" && [ ${#was[@]} -eq 2 ] && warp "${was[@]}" >/dev/null
  wait_for 30 has_line "$log" CLOSED && shot k-closed
  wait_for 30 has_line "$log" SETTINGS && shot k-settings
  wait "$app"; local rc=$?
  rec_stop
  check "K app exit 0" "$rc" "exit $rc"
  MOSH_E2E_OS=macos launch_app none "$OUT/k-restart.js" "$SECRET/k-app.key" "$OUT/k-restart.fifo" "$OUT/k-restart.err"
  wait "$LAUNCHED"; rc=$?
  check "K restarted app exit 0" "$rc" "exit $rc"
  local words="AudioMosh cannot tell on macOS whether Discord is sharing your screen with audio\. If it is, Discord also broadcasts AudioMosh's playback to the call\."
  grep -q "^E2E REMINDER os=macos role=status text=$words name=Discord warning says=true tab=0 toast=false icon=34x34 bar=34 gap=10 centers=0$" "$log"
  check "K a room on macOS says the Discord reminder to a screen reader and shows a hazard icon, a button 34 px high, directly left of the audio bar, with its toast closed" $? "$(grep '^E2E REMINDER' "$log")"
  grep -q '^E2E NARROW width=640 icon=34x34 bar=34 gap=10 centers=0 said=true$' "$log"
  check "K in a narrow window the icon is still directly left of the audio bar, and the line a screen reader heard is not said again" $? "$(grep '^E2E NARROW' "$log")"
  grep -q "^E2E TOAST hover=true text=$words close=BUTTON type=button label=Close the Discord reminder tab=0 disabled=false$" "$log"
  check "K the pointer on the icon opens the toast with the same words, and a close button in the tab order" $? "$(grep '^E2E TOAST' "$log")"
  grep -q '^E2E HOVER gap=true toast=true left=false$' "$log"
  check "K the toast stays open while the pointer crosses to it and rests on it, and closes when the pointer leaves" $? "$(grep '^E2E HOVER' "$log")"
  grep -q '^E2E KEYS focus=true toast=true escape=false$' "$log"
  check "K the keyboard focus on the icon opens the toast, and Escape closes it" $? "$(grep '^E2E KEYS' "$log")"
  grep -q '^E2E CLICKS icon=true,false,true outside=false$' "$log"
  check "K a click on the icon opens the toast, the next closes it, and a click elsewhere closes it" $? "$(grep '^E2E CLICKS' "$log")"
  grep -q '^E2E CLOSED warning=false said=false saved=false ' "$log"
  check "K a click on close takes the icon and the reminder away and saves it off" $? "$(grep '^E2E CLOSED' "$log")"
  grep -q '^E2E SETTINGS checked=false label=Show the Discord screen share reminder in rooms$' "$log"
  check "K Settings offers the reminder again, unticked" $? "$(grep '^E2E SETTINGS' "$log")"
  grep -q '^E2E TICKED checked=true saved=true$' "$log" && grep -q '^E2E BACK warning=true$' "$log"
  check "K ticking it saves it on, and the room shows the reminder again" $? "$(grep -E '^E2E (TICKED|BACK)' "$log" | tr '\n' ' ')"
  grep -q '^E2E KEYBOARD focused=true toast=true warning=false saved=false focus=stage-title$' "$log"
  check "K the focused close button shows its toast, and Enter or Space on it (a click(), as a script cannot send a trusted key) hides the reminder and moves the focus to the stage heading" $? "$(grep '^E2E KEYBOARD' "$log")"
  grep -q '^E2E AGAIN warning=false$' "$log"
  check "K the closed reminder stays closed in the next room" $? "$(grep '^E2E AGAIN' "$log")"
  grep -q '^E2E RESTART warning=false saved=false checked=false$' "$log2"
  check "K the closed reminder stays closed after a restart, and Settings still offers it" $? "$(grep '^E2E RESTART' "$log2")"
}

# cut_wav <wav> <out> <bytes>: the part of a recording after its first <bytes> bytes, which is where the
# file stood when something happened. A WAV is real time and its writer syncs every 100 ms.
cut_wav() {
  python3 - "$@" <<'PY'
import sys, wave
src, dst, size = sys.argv[1], sys.argv[2], int(sys.argv[3])
with wave.open(src, "rb") as r:
    p = r.getparams()
    r.setpos(min(max(0, size - 44) // (p.nchannels * p.sampwidth), r.getnframes()))
    rest = r.readframes(r.getnframes())
with wave.open(dst, "wb") as w:
    w.setparams(p); w.writeframes(rest)
PY
}

# Run M: the app hosts and shares tone:523, `mosh join --publish tone:330` joins and records it, and the app
# puts the guest's tone on stage. The host menu hands the room to the guest, and the app stays as a guest. Each
# side's recording is cut at the hand-over, so the tone checks cover only what it heard after.
run_app_hands_over() {
  say "--- M: the app hands the room to a mosh peer and stays in it as a guest"
  local log=$OUT/m-app.log peer_err=$OUT/m-join.err; : >"$log"
  cat "$E2E/lib.js" "$E2E/transfer.js" >"$OUT/m-script.js"
  rec_start m
  launch_app "wav:$OUT/m-app.wav" "$OUT/m-script.js" "$SECRET/m-app.key" "$OUT/m-app.fifo" "$OUT/m-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/m.ticket"; check "M app hosted (ticket issued)" $?
  [ -s "$SECRET/m.ticket" ] || { kill "$app" 2>/dev/null; return; }
  # The guest's stdout holds the invite it makes when it takes over, which `strip` files away.
  launch_mosh "wav:$OUT/m-join.wav" "$SECRET/m.ticket" "$OUT/m-join.fifo" "$peer_err" \
    join - --name guest --identity "$SECRET/m-guest.key" --listen solo:0:0 --publish tone:330 --relays disabled --duration 90
  local peer=$LAUNCHED
  wait_for 60 has_line "$log" GUEST_IS_MEMBER_1
  # bo or cy may take over as the room closes, and a new host prints its invite to stdout, so
  # theirs goes nowhere.
  launch_mosh "wav:$OUT/m-bo.wav" "$SECRET/m.ticket" /dev/null "$OUT/m-bo.err" \
    join - --name bo --identity "$SECRET/m-bo.key" --hold-ms 250 --relays disabled --duration 90
  local bo=$LAUNCHED
  launch_mosh "wav:$OUT/m-cy.wav" "$SECRET/m.ticket" /dev/null "$OUT/m-cy.err" \
    join - --name cy --identity "$SECRET/m-cy.key" --hold-ms 600 --relays disabled --duration 90
  local cy=$LAUNCHED
  if wait_for 60 has_line "$log" LATENCY; then
    shot m-latency
    cp "$OUT/m-latency.png" "$OUT/m-bars.png" && crop_card m-bars "$log" LATENCY &&
      convert "$OUT/m-bars.png" -filter point -resize 200% "$OUT/m-bars.png"
    cp "$OUT/m-latency.png" "$OUT/m-row.png" && crop_box m-row "$log" NAMES
  fi
  wait_for 60 has_line "$log" MENU && shot m-menu
  wait_for 30 has_line "$log" CONFIRM && shot m-confirm
  # Both sides now know the guest hosts. The bytes each WAV holds by then are where the measure starts.
  wait_for 60 has_line "$log" HANDED
  wait_for 30 grep -q 'handed the room to' "$peer_err"
  local app_at peer_at
  app_at=$(stat -c %s "$OUT/m-app.wav" 2>/dev/null || echo 0); peer_at=$(stat -c %s "$OUT/m-join.wav" 2>/dev/null || echo 0)
  shot m-after
  wait "$app"; local rc=$?
  rec_stop
  kill -INT "$peer" "$bo" "$cy" 2>/dev/null; wait "$peer"; local prc=$?
  wait "$bo"; local brc=$?; wait "$cy"; local crc=$?
  sleep 0.5
  check "M app exit 0" "$rc" "exit $rc"
  check "M mosh join exit 0" "$prc" "exit $prc"
  check "M mosh join bo and cy exit 0" $((brc | crc)) "bo exit $brc, cy exit $crc"
  grep -q '^E2E BEFORE host=ada me=0:ada share=live copyInvite=true modeChip=true why=none hostMenu=true next=1:"Hosts the room when you leave" stage="guest"$' "$log"
  check "M before the hand-over the app hosts: Copy invite link, the mode chip and the guest's host menu, the guest marked Next host, the guest's tone on stage" $? "$(grep '^E2E BEFORE' "$log")"
  local lat; lat=$(grep '^E2E LATENCY ' "$log")
  grep -qE '^E2E LATENCY guest=good:3:"[0-9]+ ms":"[0-9]+ ms to hear the host, good: [0-9]+ ms on the network and [0-9]+ ms in their buffer and speakers" bo=fair:2:"[0-9]+ ms":"[0-9]+ ms to hear the host, fair: [0-9]+ ms on the network and [0-9]+ ms in their buffer and speakers" cy=poor:1:"[0-9]+ ms":"[0-9]+ ms to hear the host, poor: [0-9]+ ms on the network and [0-9]+ ms in their buffer and speakers" host=none ' <<<"$lat"
  check "M Everyone here shows each guest's latency to the host: the guest good with 3 bars lit, bo (held 250 ms) fair with 2, cy (held 600 ms) poor with 1, each with its ms counter, and a name and title that say the figure, the level and its network and buffer parts, and none on the host's own row" $? "$lat"
  local gms bms cms
  read -r gms bms cms < <(grep -oE '(guest|bo|cy)=[a-z]+:[0-9]:"[0-9]+' <<<"$lat" | sed 's/.*"//' | tr '\n' ' ')
  [ -n "$cms" ] && [ $((bms - gms)) -ge 200 ] && [ $((bms - gms)) -le 300 ] && [ $((cms - bms)) -ge 300 ] && [ $((cms - bms)) -le 400 ]
  check "M the figures follow the real holds: bo hears 250 ms after the guest, and cy 350 ms after bo, each within 50 ms" $? "guest ${gms:-?} ms, bo ${bms:-?} ms, cy ${cms:-?} ms"
  grep -qE '^E2E NAMES guest=whole:[a-z]+ bo=whole:[a-z]+ cy=whole:[a-z]+ box=[0-9,]+$' "$log"
  check "M each guest's name shows whole beside its bars, the guest's too with its On stage and Next host chips: a short row drops the counter first" $? "$(grep '^E2E NAMES' "$log")"
  grep -q '^E2E MENU expanded=true label="Make host now" sub="guest hosts\. You stay in the room\." disabled=false next=false$' "$log"
  check "M the guest's host menu offers Make host now, and no Make next host, since the guest is the next host already" $? "$(grep '^E2E MENU' "$log")"
  grep -q '^E2E CONFIRM lines=\[.*"guest gets the host.s controls.*You stay in the room with your shares and songs\."\] go="Make guest host" focus=transfer-go-1$' "$log"
  check "M Make host now opens the confirm, and the focus moves to Make guest host" $? "$(grep '^E2E CONFIRM' "$log")"
  grep -q '^"ada" handed the room to "guest"\.$' "$peer_err"; check "M the guest prints that ada handed the room to it" $? "$(grep 'handed the room' "$peer_err")"
  [ -s "$SECRET/m-new.ticket" ]; check "M the new host makes an invite of its own" $?
  local want='host=guest me=0:ada share=live copyInvite=false modeChip=true why=none hostMenu=false next=0:"You host the room when guest leaves"'
  [ "$(sed -n 's/^E2E HANDED \(.*\) stage=.*/\1/p' "$log")" = "$want" ] && [ "$(sed -n 's/^E2E STILL \(.*\) stage=.*/\1/p' "$log")" = "$want" ]
  check "M the app's view names the guest as host, itself at index 0 and Next host, its 523 Hz share live, with no Copy invite link, no host menus, and a mode chip that still picks the mode, since the new host did not lock it" $? "$(grep -E '^E2E (HANDED|STILL)' "$log" | cut -c1-200)"
  grep -q '^E2E HANDED .* confirm=false toasts=\["guest is the host now\. You are still in the room\."\]$' "$log"
  check "M the toast reads: guest is the host now. You are still in the room." $? "$(grep '^E2E HANDED' "$log" | sed 's/.* toasts=/toasts=/')"
  grep -q '^E2E STILL .* rx=true tx=true$' "$log"; check "M the app still sent and received packets" $? "$(grep '^E2E STILL' "$log" | sed 's/.* rx=/rx=/')"
  grep -qE '^E2E YOU ada=good:3:"[0-9]+ ms":"[0-9]+ ms to hear the host, good: [0-9]+ ms on the network and [0-9]+ ms in your buffer and speakers"$' "$log"
  check "M now a guest, the app reads its own latency to the new host from the mosh host's table, with its own buffer in it" $? "$(grep '^E2E YOU' "$log")"
  cut_wav "$OUT/m-app.wav" "$OUT/m-heard.wav" "$app_at"
  cut_wav "$OUT/m-join.wav" "$OUT/m-join-after.wav" "$peer_at"
  tone "M the app heard the guest after the hand-over" "$OUT/m-heard.wav" 330
  tone "M the guest heard the app after the hand-over" "$OUT/m-join-after.wav" 523
}

# Run G: `mosh host --mode queue` plays a beat from its queue, and the app joins and records what it
# hears. The page samples its stage bars for 10 s, and beat.py lines them up with the recording:
# each bar must rise and fall with its band of the input, which a canned animation cannot. Then the
# page steps the stage card's look through the other three bar styles and the seven canvas visuals,
# and once more through all eleven looks with reduced motion. Each look gets 2.5 s with nothing
# reading it, and cpu.py reads what the app and its helpers use in it.
run_app_follows_beat() {
  say "--- G: mosh hosts a beat from its queue, the app joins and its stage bars and visuals follow it"
  local log=$OUT/g-app.log beat=$OUT/g-beat.wav; : >"$log"
  python3 "$HERE/beat.py" make "$beat" --hush 40:75; check "G beat fixture" $?
  [ -s "$beat" ] || return
  launch_mosh none /dev/null "$OUT/g-host.fifo" "$OUT/g-host.err" \
    host --name h --mode queue --queue "$beat" --relays disabled --identity "$SECRET/g-host.key" --duration 150
  local host=$LAUNCHED
  # bo joins once the room shows Quiet, so its ear hears the hush from the start and it says Loud
  # when the beat comes back, while the app's alien has spent its turn.
  local bo= quiet_at= loud_at= quiet_id= loud_id= quiet_shot= loud_shot=
  # When the host's queue started the beat, to within the 0.3 s poll: a late guest's line must show
  # how far it has played since.
  wait_for 30 grep -q '^progress h/255 ' "$OUT/g-host.err"; local started; started=$(now)
  wait_for 30 has_file "$SECRET/g.ticket"; check "G mosh host ready (ticket issued)" $?
  [ -s "$SECRET/g.ticket" ] || return
  local qstart; qstart=$(sed -n 's#^progress h/255 \([0-9]*\):\([0-9]*\) of 3:00 playing$#\1 \2#p' "$OUT/g-host.err" | head -n1 |
    awk -v s="${started:-0}" '{ printf "%.3f", s - $1 * 60 - $2 }')
  local t js; t=$(<"$SECRET/g.ticket"); js=$(cat "$E2E/lib.js" "$E2E/beat.js")
  printf '%s' "${js//__TICKET__/$t}" >"$SECRET/g-script.js"; t=
  # The app joins late, once the beat has played 6 s, so its line has somewhere to stand.
  sleep_until "$(awk -v s="${started:-0}" 'BEGIN { printf "%.3f", s + 6 }')"
  rec_start g
  MOSH_E2E_ROLL=0 APP_TIMEOUT=170 launch_app "wav:$OUT/g-app.wav" "$SECRET/g-script.js" "$SECRET/g-app.key" "$OUT/g-app.fifo" "$OUT/g-app.err"
  local app=$LAUNCHED
  # The id and speaker of the first `quip <cue>` bubble that the host's stderr printed.
  cue_line() { sed -n "s/^bubble \([0-9]*\) from \"\(.*\)\": quip $1 .*/\1 \2/p" "$OUT/g-host.err" | head -n1; }
  g_tick() {
    local l
    if [ -z "$quiet_id" ] && l=$(cue_line quiet) && [ -n "$l" ]; then
      quiet_id=${l%% *}; quiet_at=$(awk -v n="$(now)" -v q="$qstart" 'BEGIN { printf "%.1f", n - q }')
      launch_mosh "wav:$OUT/g-bo.wav" "$SECRET/g.ticket" /dev/null "$OUT/g-bo.err" \
        join - --name bo --identity "$SECRET/g-bo.key" --relays disabled --listen stage --duration 120 \
        --chatter lively --chatter-roll 0
      bo=$LAUNCHED
    fi
    if [ -z "$loud_id" ] && [ -n "$bo" ] && l=$(cue_line loud) && [ -n "$l" ]; then
      loud_id=${l%% *}; loud_at=$(awk -v n="$(now)" -v q="$qstart" 'BEGIN { printf "%.1f", n - q }')
    fi
    if [ -n "$quiet_id" ] && [ -z "$quiet_shot" ] && has_line "$log" "BUBBLE id=$quiet_id "; then quiet_shot=1; shot g-quiet; fi
    if [ -n "$loud_id" ] && [ -z "$loud_shot" ] && has_line "$log" "BUBBLE id=$loud_id "; then loud_shot=1; shot g-loud; fi
  }
  g_wait() { local end=$((SECONDS + $1)); shift; while [ $SECONDS -lt $end ]; do "$@" && return 0; g_tick; sleep 0.3; done; return 1; }
  # The CPU of the app and its helpers, in percent of one core, while the card shows each look and the
  # page reads nothing: the bars first, as the baseline, then the visuals, then reduced motion.
  local -A cpu=()
  g_wait 120 has_line "$log" "LOOK_START bars " && cpu[bars]=$(python3 "$HERE/cpu.py" "$app" 2)
  g_wait 90 has_line "$log" CARD && rec_card g-bars "$log" 11 CARD && shot g-room
  g_wait 60 has_line "$log" LATE_RUN && shot g-late && crop_card g-late "$log" CARD
  # The page presses the look button through the other three styles, 4 s each: a close-up of each.
  # Peaks starts a second before a rest of the beat, so its close-up shows the caps landing.
  local st v name
  for st in mirror peaks wave; do
    g_wait 90 has_line "$log" "STYLE_START $st" && rec_card "g-$st" "$log" 3.5
  done
  # Then the visuals, each close-up 5 s: the 2.5 s of quiet and the start of the page's readings.
  local visuals=(haloRibbons ribbons halo moons sparks aurora river)
  for v in "${visuals[@]}"; do
    name=g-$(sed 's/[A-Z]/-\L&/g' <<<"$v")
    if g_wait 60 has_line "$log" "LOOK_START $v "; then
      rec_card "$name" "$log" 5 "LOOK_START $v "
      cpu[$v]=$(python3 "$HERE/cpu.py" "$app" 2)
    fi
  done
  g_wait 90 has_line "$log" "REDUCED_START " && cpu[reduced]=$(python3 "$HERE/cpu.py" "$app" 2)
  while kill -0 "$app" 2>/dev/null; do g_tick; sleep 0.3; done
  wait "$app"; local rc=$?
  g_tick
  rec_stop
  kill "$host" ${bo:+"$bo"} 2>/dev/null; wait "$host" ${bo:+"$bo"} 2>/dev/null
  sleep 0.5
  check "G app exit 0" "$rc" "exit $rc"
  grep -q '^E2E MASKED type=password$' "$log"; check "G the ticket field masks the pasted ticket" $?
  grep -q '^E2E JOINED' "$log"; check "G app joined the room" $?
  local late drawn at want; late=$(grep '^E2E LATE ' "$log")
  grep -q '^E2E LATE seek=false seekable=false thumb=false length=3:00 ' <<<"$late"
  check "G a late guest's line shows the beat's length, 3:00, with no slider, which only the owner gets" $? "$late"
  drawn=$(grep -o ' drawn=[0-9]*' <<<"$late" | cut -d= -f2); at=$(grep -o ' at=[0-9]*' <<<"$late" | cut -d= -f2)
  # Where the host's queue stood when the app drew its line: the host's first progress line, plus
  # the time from when it was seen to the draw.
  want=$(sed -n 's#^progress h/255 \([0-9]*\):\([0-9]*\) of 3:00 playing$#\1 \2#p' "$OUT/g-host.err" | head -n1 |
    awk -v d="${drawn:-0}" -v s="${started:-0}" '{ printf "%d", d - (s - $1 * 60 - $2) * 1000 }')
  [ -n "$want" ] && [ -n "$at" ] && [ "$want" -ge 5000 ] && [ $((at - want)) -le 2000 ] && [ $((want - at)) -le 2000 ]
  check "G on its first draw a late guest's line stands where the host's queue has reached, within 2 s" $? "at ${at:-?} ms, the host at ${want:-?} ms"
  grep -q '^E2E LATE_RUN down=true ' "$log"; check "G a late guest's time left counts down as the beat plays" $? "$(grep '^E2E LATE_RUN' "$log")"
  grep -q '^E2E PLAYING state=playing on=true' "$log"; check "G the stage plays the beat and the bars are on" $? "$(grep '^E2E PLAYING' "$log")"
  grep -q '^E2E SAMPLED n=[0-9]* animated=false' "$log"; check "G the page sampled the bars, with no animation" $? "$(grep '^E2E SAMPLED' "$log")"
  local r; r=$(python3 "$HERE/beat.py" check "$OUT/g-app.wav" "$log" "$OUT/g-chart.png" 2>&1)
  check "G the bass and treble bars follow their bands of the beat, r >= 0.8" $? "$r"
  for st in mirror peaks wave; do
    grep -q "^E2E STYLE_START $st label=Stage visual: ${st^}\$" "$log"; check "G the look button names $st after a press" $? "$(grep "^E2E STYLE_START $st" "$log")"
    grep -q "^E2E STYLE $st rendered=true .*moved=true" "$log"; check "G the $st style drew itself and moved with the beat" $? "$(grep "^E2E STYLE $st " "$log")"
  done
  grep -q '^E2E STYLE peaks .*capsAbove=true' "$log"; check "G the peaks caps ride at or above their bars" $? "$(grep '^E2E STYLE peaks ' "$log")"
  grep -q '^E2E STYLE peaks .* landed=true' "$log"; check "G the peaks caps land on their bars in a rest of the beat" $? "$(grep -o 'rest=.*' <<<"$(grep '^E2E STYLE peaks ' "$log")")"
  # The visuals: each one has ink, changes picture and swells and falls with the music; keeps the
  # row's bottom margin clear (the Aurora lights the whole card) and draws in front of the cover only
  # inside its box; fades out before the card's edge and draws nothing under its text; and only the two with a Halo bump the cover, which means the engine's beat
  # counter reached the painter.
  for v in "${visuals[@]}"; do
    grep -q "^E2E LOOK $v rendered=true moved=true follows=true " "$log"
    check "G the $v visual drew itself, changed picture and followed the beat" $? "$(grep "^E2E LOOK $v " "$log")"
    if [ "$v" = aurora ]; then
      grep -q "^E2E LOOK $v .* outside=0\$" "$log"
      check "G the $v visual draws in front of the cover only inside its box" $? "$(grep -o 'below=.*' <<<"$(grep "^E2E LOOK $v " "$log")")"
    else
      grep -q "^E2E LOOK $v .* below=0 outside=0\$" "$log"
      check "G the $v visual draws nothing below the row's bottom margin, and in front of the cover only inside its box" $? "$(grep -o 'below=.*' <<<"$(grep "^E2E LOOK $v " "$log")")"
    fi
    edge=$(grep "^E2E LOOK $v " "$log" | grep -o 'edge=[0-9]*')
    [ -n "$edge" ] && [ "${edge#edge=}" -le 8 ]
    check "G the $v visual fades out before the card's edge" $? "${edge:-no reading}: the most opaque pixel of the back canvas's outermost ring, of 255"
    text=$(grep "^E2E LOOK $v " "$log" | grep -o 'text=[0-9]*')
    [ -n "$text" ] && [ "${text#text=}" -le 2 ]
    check "G the $v visual leaves the card's text on the bare ground" $? "${text:-no reading}: the most opaque pixel of the back canvas under any line of text, of 255"
    case $v in
      halo | haloRibbons)
        grep -q "^E2E LOOK $v .* thump=true " "$log"
        check "G the $v visual bumps the cover on a beat" $? "$(grep -o 'bump=.*' <<<"$(grep "^E2E LOOK $v " "$log")" | cut -d' ' -f1,2)" ;;
      *)
        grep -q "^E2E LOOK $v .* thump=false " "$log"
        check "G the $v visual leaves the cover still" $? "$(grep -o 'bump=.*' <<<"$(grep "^E2E LOOK $v " "$log")" | cut -d' ' -f1,2)" ;;
    esac
  done
  local still_bad=() l
  for l in bars mirror peaks wave "${visuals[@]}"; do
    grep -q "^E2E STILL $l held=true drawn=true frames=1\$" "$log" || still_bad+=("$l")
  done
  [ "${#still_bad[@]}" = 0 ]; check "G with reduced motion every look holds one still picture" $? "${still_bad[*]:+did not hold: ${still_bad[*]}}"
  # Cost: the mean JavaScript time of the page's animation frames, which beat.js times and which
  # holds within half a millisecond from run to run. The CPU of the app and its helpers moved by 15
  # points between two runs on Xvfb's software rendering, the bars' own reading included, so it
  # gates only reduced motion below and is in each detail for the PR to quote.
  local max_ms=8 c ms
  for v in "${visuals[@]}"; do
    ms=$(grep "^E2E LOOK $v " "$log" | grep -o 'ms=[^ ]* fps=[0-9]*')
    [ -n "$ms" ] && awk -v c="${ms#ms=}" -v m="$max_ms" 'BEGIN { exit !(c + 0 <= m) }'
    check "G the $v visual's frames take at most $max_ms ms of JavaScript on average" $? "${ms:-no reading} (mean/95th percentile), CPU ${cpu[$v]:-no reading}% of a core (the bars ${cpu[bars]:-no reading}%)"
  done
  c=${cpu[reduced]:-}
  [ -n "$c" ] && [ -n "${cpu[river]:-}" ] && awk -v a="$c" -v b="${cpu[river]}" 'BEGIN { exit !(a <= b + 5) }'
  check "G a still picture under reduced motion costs no more than the river flowing" $? "reduced ${c:-no reading}%, the river ${cpu[river]:-no reading}%"
  grep -q '^E2E LEFT' "$log"; check "G app left cleanly" $?
  local ql ll qn ln; ql=$(cue_line quiet); ll=$(cue_line loud); qn=${ql#* }; ln=${ll#* }
  [ -n "$ql" ] && awk -v t="${quiet_at:-0}" 'BEGIN { exit !(t >= 40 && t <= 75) }'
  check "G an alien says Quiet while the beat is hushed, 40 to 75 s in" $? "quip quiet ${ql:+from $qn }at ${quiet_at:-never} s"
  [ -n "$ql" ] && [ "$qn" = tester ]; check "G the Quiet came from the app's alien" $? "${qn:-nobody}"
  [ -n "$ll" ] && awk -v t="${loud_at:-0}" 'BEGIN { exit !(t >= 75) }'
  check "G an alien says Loud once the beat comes back, after 75 s" $? "quip loud ${ll:+from $ln }at ${loud_at:-never} s"
  [ -n "$ll" ] && [ "$ln" = bo ]; check "G the Loud came from bo's alien, not the one that said Quiet" $? "${ln:-nobody}"
  [ -n "$quiet_at" ] && [ -n "$loud_at" ] && awk -v q="$quiet_at" -v l="$loud_at" 'BEGIN { exit !(l - q >= 30) }'
  check "G the room keeps 30 s between the two lines" $? "Quiet at ${quiet_at:-never} s, Loud at ${loud_at:-never} s"
  [ -n "$quiet_shot" ]; check "G the app's page showed the Quiet bubble, and g-quiet caught it" $? "bubble ${quiet_id:-none}"
  [ -n "$loud_shot" ]; check "G the app's page showed the Loud bubble, and g-loud caught it" $? "bubble ${loud_id:-none}"
}

# Run I: the app hosts, and two `mosh join` guests bring their aliens. Every alien draws 400 for each
# choice, so each one wants to quip at every new song and to answer every quip, and keeps quiet on
# other cues: only the host's floor and each alien's own gaps keep the room quiet. The app queues a 5 s tone 16 times in Queue mode, so the song changes
# every 5 s. Its script logs each song change and each bubble and reaction the room shows,
# with its time. timeline.py checks them against the floor's limits and draws i-timeline.png.
run_app_chatters() {
  say "--- I: app hosts two mosh guests, and their aliens quip, answer, talk and react"
  local log=$OUT/i-app.log track=$OUT/i-tone.wav; : >"$log"
  python3 - "$track" <<'PY'
import sys, wave, numpy as np
t = np.arange(48000 * 5) / 48000
x = (0.4 * np.sin(2 * np.pi * 392 * t) * np.minimum(1, (5 - t) * 20) * 32767).astype("<i2")
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  local js; js=$(cat "$E2E/lib.js" "$E2E/chatter.js"); js=${js//__TRACK__/$track}
  printf '%s' "${js//__TRACKS__/16}" >"$OUT/i-script.js"
  rec_start i
  MOSH_E2E_ROLL=400 APP_TIMEOUT=180 launch_app none "$OUT/i-script.js" "$SECRET/i-app.key" "$OUT/i-app.fifo" "$OUT/i-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot i-lobby
  wait_for 30 has_line "$log" CHATTER && shot i-settings
  wait_for 60 has_file "$SECRET/i.ticket"; check "I app hosted (ticket issued)" $?
  [ -s "$SECRET/i.ticket" ] || { kill "$app" 2>/dev/null; return; }
  # The guests' aliens talk as eagerly as the app's. As it joins, cy pops one reaction and bo four
  # at once, one past the burst, so the host hushes at least one try whatever the timing.
  launch_mosh none "$SECRET/i.ticket" /dev/null "$OUT/i-bo.err" \
    join - --name bo --identity "$SECRET/i-bo.key" --relays disabled --duration 170 --chatter lively --chatter-roll 400 \
    --react ufo --react planet --react comet --react invader
  local bo=$LAUNCHED
  wait_for 30 grep -q '^joined as member' "$OUT/i-bo.err"
  launch_mosh none "$SECRET/i.ticket" /dev/null "$OUT/i-cy.err" \
    join - --name cy --identity "$SECRET/i-cy.key" --relays disabled --duration 170 --chatter lively --chatter-roll 400 --react flyby
  local cy=$LAUNCHED
  wait_for 90 has_line "$log" QUIP && shot i-room
  wait_for 30 has_line "$log" REPLY && shot i-reply
  wait_for 30 has_line "$log" WORDS && shot i-words
  wait_for 30 has_line "$log" PICKER && shot i-picker
  wait_for 30 has_line "$log" BEAM && shot i-beam
  wait "$app"; local rc=$?
  rec_stop
  kill -INT "$bo" "$cy" 2>/dev/null; wait "$bo" "$cy" 2>/dev/null
  sleep 0.5
  check "I app exit 0" "$rc" "exit $rc"
  grep -q '^E2E CHATTER level=lively bubbles=true chatty=4 slider=4$' "$log"; check "I the temperament sheet sets the app's alien to Chatty at Lively, with bubbles on" $? "$(grep '^E2E CHATTER' "$log")"
  grep -q '^E2E MEMBERS 0:ada,1:bo,2:cy$' "$log"; check "I both guests joined" $? "$(grep '^E2E MEMBERS' "$log")"
  grep -q '^E2E QUEUED failed=0$' "$log"; check "I the tone queued 16 times" $?
  grep -q '^E2E WORDS shown=true cleared=true bdi=true$' "$log"; check "I words typed in the say box show over the app's alien, in <bdi>" $? "$(grep '^E2E WORDS' "$log")"
  grep -q '^E2E PICKER first=react-alien focus=react-tractorBeam expanded=true$' "$log"
  check "I the picker opens on its first reaction, and End then Left reach the tractor beam" $? "$(grep '^E2E PICKER' "$log")"
  grep -q '^E2E BEAM react=tractorBeam picker=false focus=react-open$' "$log"
  check "I the app's saucer shines its tractor beam, and focus goes back to the React button" $? "$(grep '^E2E BEAM' "$log")"
  grep -q '^E2E POP .* from=1 reaction=ufo$' "$log" && grep -q '^E2E REACTED .* from=2 reaction=flyby$' "$log"
  check "I the guests' reactions show: bo's ufo pops over its alien, and cy's flyby plays on its saucer" $?
  local bo_pops
  bo_pops=$(grep '^E2E POP .* from=1 ' "$log" | sed 's/.*reaction=//' | paste -sd, -)
  [ "$bo_pops" = "ufo,planet,comet" ]
  check "I four reactions at once: three pop, and the host hushes the fourth" $? "bo popped ${bo_pops:-nothing}"
  grep -q '^E2E HUSHED [1-9]' "$log"; check "I the host hushed the tries it did not show" $? "$(grep '^E2E HUSHED' "$log" | cut -d' ' -f1-3)"
  local r
  r=$(python3 -I "$HERE/timeline.py" "$log" "$OUT/i-timeline.png" "$OUT/i-bo.err" "$OUT/i-cy.err" 2>&1)
  say "I timeline: $(tail -n1 <<<"$r")"
  grep -q '^quip=1 ' <<<"$r"; check "I a song change brings a quip within 3 s" $? "$(grep '^quip=' <<<"$r")"
  grep -q '^answer=1 ' <<<"$r"; check "I another alien answers it once, 7 to 10 s later" $? "$(grep '^answer=' <<<"$r")"
  grep -q '^apart=1 ' <<<"$r"; check "I no two automatic bubbles share the screen, and each alien keeps its 2 minutes" $? "$(grep '^apart=' <<<"$r")"
  grep -q '^same=1 ' <<<"$r"; check "I both guests saw the same words, quips and answers as the app" $? "$(grep '^same=' <<<"$r")"
}

# Run L: the app hosts in Open mode, and a `mosh join --publish app:mpv --show-playing` guest, dee, shares
# mpv, silent and into a null sink, and takes the empty stage. A second guest, eve, listens. A guest's
# share is not the app's own track, so the app's line must show how far mpv has played, and its time
# left, with no slider. verify.sh reads mpv's own position and length over its IPC socket and holds the
# app's line, and eve's `progress` lines, against them.
run_app_shows_friend_progress() {
  media_sink L || return
  local sink=$MEDIA_SINK
  say "--- L: a guest shares mpv, the app and mosh join show how far it has played"
  local log=$OUT/l-app.log; : >"$log"
  rm -r -f -- "$OUT/l-media" && mkdir -p "$OUT/l-media" &&
    ffmpeg -nostdin -loglevel error -f lavfi -i sine=frequency=330:duration=200 \
      -metadata title="Friend Song" -metadata artist="Mosh Test" -c:a flac "$OUT/l-media/track.flac"
  check "L media fixture" $?
  wait_for 10 null_sink "$sink"; check "L $sink is a null sink" $?
  [ -s "$OUT/l-media/track.flac" ] && null_sink "$sink" || return
  local ipc=$MPV_DIR/l-ipc
  launch_player "$sink" "$ipc" "$OUT/l-mpv.log" "$OUT/l-media/track.flac"
  local player=$LAUNCHED
  wait_for 20 test -S "$ipc"
  cat "$E2E/lib.js" "$E2E/friend.js" >"$OUT/l-script.js"
  rec_start l
  launch_app none "$OUT/l-script.js" "$SECRET/l-app.key" "$OUT/l-app.fifo" "$OUT/l-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot l-lobby
  wait_for 60 has_file "$SECRET/l.ticket"; check "L app hosted (ticket issued)" $?
  [ -s "$SECRET/l.ticket" ] || { kill "$app" "$player" 2>/dev/null; rec_stop; return; }
  launch_mosh none "$SECRET/l.ticket" /dev/null "$OUT/l-dee.err" \
    join - --name dee --identity "$SECRET/l-dee.key" --publish app:mpv --show-playing --relays disabled --duration 60
  local dee=$LAUNCHED
  launch_mosh none "$SECRET/l.ticket" /dev/null "$OUT/l-eve.err" \
    join - --name eve --identity "$SECRET/l-eve.key" --listen stage --relays disabled --duration 60
  local eve=$LAUNCHED
  # mpv's position and length when the app reports its line, and its position when eve prints dee's
  # progress, each to within the 0.2 s poll. The host sends a share's progress when it starts, then only
  # when it changes, so eve prints one line, a moment after it joins.
  local pos= dur= pos2= last= end=$((SECONDS + 60))
  local snap=
  while [ $SECONDS -lt $end ] && { [ -z "$pos" ] || [ -z "$last" ]; }; do
    if [ -z "$last" ] && grep -q '^progress dee/0 [0-9]' "$OUT/l-eve.err"; then
      pos2=$(mpv_get "$ipc" time-pos)
      last=$(grep '^progress dee/0 [0-9]' "$OUT/l-eve.err" | head -n1)
    fi
    if [ -z "$pos" ] && has_line "$log" FRIEND; then
      pos=$(mpv_get "$ipc" time-pos); dur=$(mpv_get "$ipc" duration); snap=1
    fi
    sleep 0.2
  done
  # The screenshot waits until both are read, as it takes a second.
  [ -n "$snap" ] && shot l-friend && crop_card l-friend "$log" FRIEND
  wait "$app"; local rc=$?
  rec_stop
  kill "$dee" "$eve" "$player" 2>/dev/null; wait "$dee" "$eve" "$player" 2>/dev/null
  check "L app exit 0" "$rc" "exit $rc"
  grep -q '^E2E GUESTS_JOINED' "$log"; check "L both guests joined the app's room" $?
  local friend; friend=$(grep '^E2E FRIEND ' "$log")
  grep -q '^E2E FRIEND line=true seek=false thumb=false ' <<<"$friend"
  check "L dee's share on stage shows the line, with no slider, which only a track's owner gets" $? "$friend"
  local left length
  left=$(sed -nE 's/.* left=([0-9]+) .*/\1/p' <<<"$friend"); length=$(sed -nE 's/.* length=([0-9]+) .*/\1/p' <<<"$friend")
  # The line's time left is the whole length less mpv's position, to the second the page rounds to and the 2 s allowed.
  awk -v l="${left:-x}" -v d="${dur:-x}" -v p="${pos:-x}" 'BEGIN { exit !(l ~ /^[0-9]+$/ && d + 0 > 150 && p + 0 > 0 && (d - p - l <= 2 && l - (d - p) <= 2)) }'
  check "L the app's line stands where mpv is, within 2 s" $? "time left ${left:-?} s, mpv ${dur:-?} s long at ${pos:-?} s"
  awk -v l="${length:-x}" -v d="${dur:-x}" 'BEGIN { exit !(l ~ /^[0-9]+$/ && d + 0 > 150 && (l - d <= 1 && d - l <= 1)) }'
  check "L the app's line has mpv's length, within 1 s" $? "line ${length:-?} s, mpv ${dur:-?} s"
  grep -q '^E2E FRIEND_RUN down=true ' "$log"; check "L the app's time left counts down as mpv plays" $? "$(grep '^E2E FRIEND_RUN' "$log")"
  local at len
  at=$(sed -nE 's#^progress dee/0 ([0-9]+):([0-9]{2}) of ([0-9]+):([0-9]{2}) playing$#\1 \2#p' <<<"$last" | awk '{ print $1 * 60 + $2 }')
  len=$(sed -nE 's#^progress dee/0 ([0-9]+):([0-9]{2}) of ([0-9]+):([0-9]{2}) playing$#\3 \4#p' <<<"$last" | awk '{ print $1 * 60 + $2 }')
  awk -v a="${at:-x}" -v p="${pos2:-x}" 'BEGIN { exit !(a ~ /^[0-9]+$/ && p + 0 > 0 && (a - p <= 2 && p - a <= 2)) }'
  check "L mosh join's progress line for dee stands where mpv is, within 2 s" $? "line '${last:-none}', mpv at ${pos2:-?} s"
  awk -v l="${len:-x}" -v d="${dur:-x}" 'BEGIN { exit !(l ~ /^[0-9]+$/ && d + 0 > 150 && (l - d <= 1 && d - l <= 1)) }'
  check "L mosh join's progress line has mpv's length, within 1 s" $? "line ${len:-?} s, mpv ${dur:-?} s"
}

# AudioMosh's last stable `mosh`, which old-mosh.sh builds once from the tag in downgrade/LAST_STABLE,
# for N's, O's and Q's 0.4.0 guests. CI's proof job takes a prebuilt one if build-app uploaded it.
OLD_TAG=$(tr -d '[:space:]' <"$ROOT/downgrade/LAST_STABLE")
MOSH_OLD=${VERIFY_MOSH_OLD:-$ROOT/target/last-stable/debug/mosh}
build_last_stable() {
  [ -x "$MOSH_OLD" ] && return 0
  [ -n "$CI_MODE" ] && return 1
  "$HERE/old-mosh.sh" "$OLD_TAG" "$MOSH_OLD" >"$OUT/last-stable.log" 2>&1
}

# Run O: the temperament sheet from Settings and from the status bar, a preset and a slider, the
# bubble tint, the Everyone tab, a feeling bubble from a guest of this build, the app's own words in
# the feeling the say box guesses, and reduced motion. cy is the last stable release's `mosh`, on
# `audiomosh/20`: it must see bo's and the app's words as plain words and stay in the room.
run_app_tempers() {
  say "--- O: app's temperament, a guest's feeling bubble, the tint, reduced motion, and a 0.4.0 guest"
  local log=$OUT/o-app.log; : >"$log"
  local old=1; build_last_stable && old=0
  if [ -z "$CI_MODE" ]; then
    check "O the last stable release's mosh is built" "$old" "$MOSH_OLD (build log: $OUT/last-stable.log)"
  elif [ "$old" != 0 ]; then
    say "O CI has no last stable mosh: cy runs this build, and the 0.4.0 checks are skipped"
  fi
  cat "$E2E/lib.js" "$E2E/temper.js" >"$OUT/o-script.js"
  rec_start o
  APP_TIMEOUT=150 launch_app none "$OUT/o-script.js" "$SECRET/o-app.key" "$OUT/o-app.fifo" "$OUT/o-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY
  wait_for 30 has_line "$log" ROW && shot o-settings
  wait_for 30 has_line "$log" PRESET && shot o-sheet
  wait_for 60 has_file "$SECRET/o.ticket"; check "O app hosted (ticket issued)" $?
  [ -s "$SECRET/o.ticket" ] || { kill "$app" 2>/dev/null; return; }
  # cy, on 0.4.0, joins first and only listens; then bo says one line in a feeling as it joins, so
  # cy is in the room to see it.
  local cy=
  if [ "$old" = 0 ]; then
    "$MOSH_OLD" join - --name cy --identity "$SECRET/o-cy.key" --relays disabled --duration 120 --output none \
      <"$SECRET/o.ticket" >/dev/null 2>"$OUT/o-cy.err" &
    cy=$!; PIDS+=("$cy")
  else
    launch_mosh none "$SECRET/o.ticket" /dev/null "$OUT/o-cy.err" \
      join - --name cy --identity "$SECRET/o-cy.key" --relays disabled --duration 120
    cy=$LAUNCHED
  fi
  wait_for 30 grep -q '^joined as member' "$OUT/o-cy.err"
  launch_mosh none "$SECRET/o.ticket" /dev/null "$OUT/o-bo.err" \
    join - --name bo --identity "$SECRET/o-bo.key" --relays disabled --duration 120 "--say=no way, which planet is this from?" --feel=confused
  local bo=$LAUNCHED
  wait_for 60 has_line "$log" THEIRS && shot o-feeling
  wait_for 30 has_line "$log" TINT && shot o-tint
  wait_for 30 has_line "$log" EVERYONE && shot o-everyone
  wait_for 30 has_line "$log" MINE && shot o-mine
  wait_for 60 has_line "$log" STILL && shot o-still
  wait "$app"; local rc=$?
  rec_stop
  local cy_alive=1; kill -0 "$cy" 2>/dev/null && cy_alive=0
  kill -INT "$bo" "$cy" 2>/dev/null; wait "$bo" "$cy" 2>/dev/null
  sleep 0.5
  check "O app exit 0" "$rc" "exit $rc"
  grep -q '^E2E ROW button=true$' "$log"; check "O Settings, Profile shows the temperament with its Tweak button" $? "$(grep '^E2E ROW' "$log")"
  grep -q '^E2E PRESET traits=4,4,4,4,2 chatter=lively$' "$log"
  check "O the Hype preset sets the five traits and saves chatter as lively for older builds" $? "$(grep '^E2E PRESET' "$log")"
  grep -q '^E2E SLIDER party=3 text=Dancer, 4 of 5$' "$log"; check "O the Party slider saves its step and names it" $? "$(grep '^E2E SLIDER' "$log")"
  grep -q '^E2E FOCUS settings-temper-open$' "$log"; check "O closing the sheet gives focus back to Tweak temperament" $? "$(grep '^E2E FOCUS' "$log")"
  grep -q '^E2E MEMBERS 0:ada,1:cy,2:bo$' "$log"; check "O both guests joined" $? "$(grep '^E2E MEMBERS' "$log")"
  grep -q '^E2E THEIRS feeling=confused kind=words$' "$log"; check "O bo's words show in the feeling bo gave them" $? "$(grep '^E2E THEIRS' "$log")"
  grep -q '^E2E TINT finish=glow color=pink$' "$log"; check "O the sheet saves the bubble tint" $? "$(grep '^E2E TINT' "$log")"
  local shared=3; [ "$old" = 0 ] && shared=2
  grep -q "^E2E EVERYONE rows=3 shared=$shared\$" "$log"
  check "O the Everyone tab lists the three members, and a 0.4.0 one as sharing no temperament" $? "$(grep '^E2E EVERYONE' "$log")"
  grep -q '^E2E CLOSED focus=temper-open$' "$log"; check "O closing the sheet gives focus back to the status bar's button" $? "$(grep '^E2E CLOSED' "$log")"
  grep -q '^E2E CHIP excited auto=true$' "$log"; check "O the say box guesses Excited for the app's words" $? "$(grep '^E2E CHIP' "$log")"
  grep -q '^E2E MINE feeling=excited finish=glow tint=pink$' "$log"
  check "O the app's words show excited, inside its pink glow" $? "$(grep '^E2E MINE' "$log")"
  grep -q '^E2E STILL feeling=confused motion=reduce animations=0$' "$log"
  check "O with reduced motion the bubble holds its still look and runs no animation" $? "$(grep '^E2E STILL' "$log")"
  grep -qE '^bubble [0-9]+ from "ada": words \([0-9]+ graphemes\) feeling=excited$' "$OUT/o-bo.err"
  check "O bo, on this build, sees the app's words as excited" $? "$(grep -E 'from "ada": words' "$OUT/o-bo.err" | head -n1)"
  if [ "$old" = 0 ]; then
    grep -qE '^bubble [0-9]+ from "ada": words \([0-9]+ graphemes\)$' "$OUT/o-cy.err" &&
      grep -qE '^bubble [0-9]+ from "bo": words \([0-9]+ graphemes\)$' "$OUT/o-cy.err"
    check "O cy, on 0.4.0, sees bo's and the app's words as plain words" $? "$(grep -cE ': words ' "$OUT/o-cy.err") words"
    [ "$cy_alive" = 0 ] && ! grep -qiE 'protocol|refused|error' "$OUT/o-cy.err"
    check "O cy, on 0.4.0, stays in the room to the end" $? "$(grep -iE 'protocol|refused|error|left' "$OUT/o-cy.err" | head -n1)"
  fi
}

# Run N: on-stage marks. The app picks Party hat in Settings, then hosts. A `mosh join --mark moon`
# guest shares a tone, and once the app puts it on stage the room draws the moon around its alien, in
# Ready to play, on the stage card and in Everyone here, and holds it still under reduced motion. The last stable release's `mosh`, on audiomosh/20, then
# takes the stage: it stays in the room and wears the ring. Where CI has no last stable `mosh`, this
# build's stands in without `--mark`, and the 0.4.0 check is skipped.
run_app_shows_marks() {
  say "--- N: the app picks Party hat and sees it at three sizes, draws a guest's moon on stage and on the turn line and holds it still under reduced motion, and a 0.4.0 guest wears the ring"
  local log=$OUT/n-app.log; : >"$log"
  local old_built=1; build_last_stable && old_built=0
  if [ -z "$CI_MODE" ]; then
    check "N the last stable release's mosh is built" "$old_built" "$MOSH_OLD (build log: $OUT/last-stable.log)"
  elif [ "$old_built" != 0 ]; then
    say "N CI has no last stable mosh: the last guest runs this build, and the 0.4.0 check is skipped"
  fi
  cat "$E2E/lib.js" "$E2E/marks.js" >"$OUT/n-script.js"
  rec_start n
  APP_TIMEOUT=180 launch_app "wav:$OUT/n-app.wav" "$OUT/n-script.js" "$SECRET/n-app.key" "$OUT/n-app.fifo" "$OUT/n-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" PICKER && shot n-picker
  wait_for 30 has_line "$log" SEEN && shot n-seen
  grep -q '"stageMark": "partyHat"' "$SECRET/n-app.key.settings.json" 2>/dev/null
  check "N settings.json holds the pick" $? "$(grep -o '"stageMark": "[A-Za-z]*"' "$SECRET/n-app.key.settings.json" 2>/dev/null)"
  wait_for 60 has_file "$SECRET/n.ticket"; check "N app hosted (ticket issued)" $?
  [ -s "$SECRET/n.ticket" ] || { kill "$app" 2>/dev/null; rec_stop; return; }
  launch_mosh none "$SECRET/n.ticket" /dev/null "$OUT/n-moon.err" \
    join - --name moon --identity "$SECRET/n-moon.key" --relays disabled --duration 130 --mark moon --publish tone:330
  local moon=$LAUNCHED
  wait_for 60 has_line "$log" ROOM && shot n-room
  wait_for 30 has_line "$log" CREW && shot n-crew
  wait_for 30 has_line "$log" TURN && shot n-turn
  wait_for 30 has_line "$log" TURN_LINE && shot n-turn-line && crop_card n-turn-line "$log" TURN_LINE
  wait_for 30 has_line "$log" STILL && shot n-still
  wait_for 30 has_line "$log" READY_OLD
  local old=
  if [ "$old_built" = 0 ]; then
    "$MOSH_OLD" join - --name old --identity "$SECRET/n-old.key" --relays disabled --duration 60 --output none \
      --publish tone:392 <"$SECRET/n.ticket" >/dev/null 2>"$OUT/n-old.err" &
    old=$!; PIDS+=("$old")
  else
    launch_mosh none "$SECRET/n.ticket" /dev/null "$OUT/n-old.err" \
      join - --name old --identity "$SECRET/n-old.key" --relays disabled --duration 60 --publish tone:392
    old=$LAUNCHED
  fi
  wait_for 60 has_line "$log" OLD && shot n-old
  wait "$app"; local rc=$?
  rec_stop
  local old_alive=1; kill -0 "$old" 2>/dev/null && old_alive=0
  kill -INT "$moon" "$old" 2>/dev/null; wait "$moon" "$old" 2>/dev/null
  sleep 0.5
  check "N app exit 0" "$rc" "exit $rc"
  grep -q '^E2E PICKER first=ring cards=15 checked=partyHat focus=mark-partyHat said=Saved: Party hat\. saved=partyHat described=[1-9][0-9]* framed=true dialogScroll=0 errors=0$' "$log"
  check "N from the checked ring, card by card as the arrow keys go, Party hat is picked, keeps the focus, is said once and saved, only the pane scrolls, and the page throws nothing" $? "$(grep '^E2E PICKER' "$log")"
  grep -q '^E2E SEEN mark=partyHat sizes=26:partyHat:26,20:partyHat:20,16:partyHat:16,sky:partyHat:96 where=Ready to play|Turn line|Owner line|In the sky hidden=true framed=true dialogScroll=0$' "$log"
  check "N above the cards, Party hat shows at 26, 20 and 16 px, as Ready to play, the turn line and the owner line draw it, and on the rider of your saucer in the sky, hidden from screen readers" $? "$(grep '^E2E SEEN' "$log")"
  # The guests stay on after the app closes, so their last lines name the room without it: show the line that matched.
  grep -q '^marks: .*"ada"=partyHat' "$OUT/n-moon.err"
  check "N mosh join prints the app's mark, partyHat" $? "$(grep -m1 '^marks: .*"ada"=' "$OUT/n-moon.err")"
  grep -q '^E2E ROOM stage=1:0 state=playing row=moon owner=moon layers=2 moons=2 orbit=0\.[3-9][0-9] hidden=true still=false loop=true crew=false crewMarks=0$' "$log"
  check "N the guest's share on stage, every popover closed: its row in Ready to play and the owner line draw its moon on its orbit, hidden from screen readers, and the beat loop runs" $? "$(grep '^E2E ROOM' "$log")"
  grep -q '^E2E CREW row=moon orbit=0\.[3-9][0-9] still=false me=none owner=moon$' "$log"
  check "N Everyone here draws the guest's moon on its card, and nothing on the app's own alien off stage" $? "$(grep '^E2E CREW' "$log")"
  grep -q '^E2E TURN mode=roundRobin stage=1:0 who=moon turn=moon size=20 orbit=0\.[3-9][0-9] still=false next=none row=moon owner=moon$' "$log"
  check "N in round robin the turn line's Now pill draws the moon of the guest whose turn is on stage, at 20 px on its orbit, and no Next pill wears a mark" $? "$(grep '^E2E TURN' "$log")"
  grep -q '^E2E SKY hidden=true,true$' "$log"
  check "N hides the sky and its bubbles in the room, so no saucer covers a mark its shots prove" $? "$(grep '^E2E SKY' "$log")"
  grep -q '^E2E RING turn=ring row=ring owner=ring saved=ring back=moon$' "$log"
  check "N Appearance's Just the ring turns the guest's moon into the ring on the turn line, its row and the owner line, and Each member's pick brings it back" $? "$(grep '^E2E RING' "$log")"
  grep -q '^E2E STILL motion=reduce row=moon still=true running=0 owner=0 turn=0 turnStill=true mc=0\.732 orbit=0\.[3-9][0-9] held=true$' "$log"
  check "N with Motion set to Reduced the moon holds its still pose on the row, the owner line and the turn line, and runs no animation" $? "$(grep '^E2E STILL' "$log")"
  grep -q '^E2E OLD stage=2:0 here=true row=ring owner=ring moon=none still=false errors=0$' "$log"
  check "N the last guest stays in the room, takes the stage and wears the ring, and the page threw nothing all along" $? "$(grep '^E2E OLD' "$log")"
  if [ "$old_built" = 0 ]; then
    [ "$old_alive" = 0 ] && ! grep -qiE 'protocol|refused|error' "$OUT/n-old.err"
    check "N the guest on 0.4.0 stays in the room to the end" $? "$(grep -iE 'protocol|refused|error|left' "$OUT/n-old.err" | head -n1)"
  fi
}

run_app_meets_old() {
  say "--- Q: app hosts in a look with new parts, and a mosh join from $OLD_TAG sees its nearest $OLD_TAG alien"
  local log=$OUT/q-app.log; : >"$log"
  build_last_stable; check "Q the last stable release's mosh is built" $? "$MOSH_OLD (build log: $OUT/last-stable.log)"
  [ -x "$MOSH_OLD" ] || return
  cat "$E2E/lib.js" "$E2E/old.js" >"$OUT/q-script.js"
  rec_start q
  launch_app none "$OUT/q-script.js" "$SECRET/q-app.key" "$OUT/q-app.fifo" "$OUT/q-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot q-lobby
  wait_for 30 has_line "$log" MAKER && shot q-maker
  wait_for 60 has_file "$SECRET/q.ticket"; check "Q app hosted (ticket issued)" $?
  [ -s "$SECRET/q.ticket" ] || { kill "$app" 2>/dev/null; return; }
  MOSH_BIN=$MOSH_OLD launch_mosh none "$SECRET/q.ticket" /dev/null "$OUT/q-old.err" \
    join - --name old --identity "$SECRET/q-old.key" --relays disabled --duration 20
  local peer=$LAUNCHED
  wait_for 60 has_line "$log" READY && shot q-room
  wait "$app"; local rc=$?
  rec_stop
  wait "$peer"; local prc=$?
  check "Q app exit 0" "$rc" "exit $rc"
  check "Q mosh $OLD_TAG exit 0" "$prc" "exit $prc"
  grep -q '^joined as member' "$OUT/q-old.err"; check "Q mosh $OLD_TAG joins the app's room" $? "$(grep -m1 '^joined' "$OUT/q-old.err")"
  grep -q '^E2E MAKER saved=true$' "$log" && grep -q '^E2E LOOK 9,\([0-9]*,\)\{6\}3,2,1,2,' "$log"
  check "Q the app wears a head, hat, glasses, neck piece and sky that 0.4.0 lacks" $? "$(grep '^E2E LOOK' "$log")"
  local alien; alien=$(sed -n 's/^E2E ALIEN //p' "$log" | tail -n1)
  [ -n "$alien" ] && grep -qF "\"ada\"=$alien" "$OUT/q-old.err"; check "Q mosh $OLD_TAG sees the app's nearest $OLD_TAG alien" $? "$alien"
  grep -q '^E2E ROOM mine=true old=false guest=#a3e635/#1e1b4b guestLook=0,1,1,0,1,0,0,0,0,0,0,200,' "$log"
  check "Q the app draws its own whole look, and the $OLD_TAG guest's alien from its avatar" $? "$(grep '^E2E ROOM' "$log")"
}

# Run R: the app hosts and records what it hears, then picks Multi. Two `mosh join` peers, bo sharing
# 440 Hz and cy sharing 660 Hz, join after that, each holds a seat and records the stage. The app, as
# host, drags bo's seat level to 25%, then drags Your level to 50%, each held for 5 s or more.
# multi.py cuts the three recordings at the times the app reports and checks each tone's level.
# After that bo, a guest, sets cy's seat level from its keys.
run_multi_stage() {
  say "--- R: the app hosts a Multi room, two mosh peers take seats, a seat level moves for everyone and Your level for the app only, a guest sets another member's seat level, a seat leaves, two queues join with hearts and bars on each seat, and Everyone here badges the stage"
  local log=$OUT/r-app.log; : >"$log"
  mkdir -p "$OUT/r-songs"
  python3 - "$OUT/r-songs" <<'PY'
import sys, wave, numpy as np
for name, hz in [("Low tide", 150), ("High wire", 3000)]:
    t = np.arange(48000 * 70) / 48000
    x = (0.4 * np.sin(2 * np.pi * hz * t) * 32767).astype("<i2")
    with wave.open(f"{sys.argv[1]}/{name}.wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  local cpu_s=3
  local js; js=$(cat "$E2E/lib.js" "$E2E/multi.js"); js=${js//__CPU_WINDOW_S__/$cpu_s}; printf '%s' "${js//__HIGH__/$OUT/r-songs/High wire.wav}" >"$OUT/r-script.js"
  rec_start r
  APP_TIMEOUT=220 launch_app "wav:$OUT/r-app.wav" "$OUT/r-script.js" "$SECRET/r-app.key" "$OUT/r-app.fifo" "$OUT/r-app.err"
  local app=$LAUNCHED
  wait_for 90 has_line "$log" MODE && shot r-mode
  wait_for 60 has_file "$SECRET/r.ticket"; check "R app hosted (ticket issued)" $?
  [ -s "$SECRET/r.ticket" ] || { kill "$app" 2>/dev/null; return; }
  # Opened read-write, so neither side waits.
  local keys
  mkfifo "$SECRET/r-bo-keys"
  exec {keys}<>"$SECRET/r-bo-keys"
  launch_mosh "wav:$OUT/r-bo.wav" "$SECRET/r-bo-keys" /dev/null "$OUT/r-bo.err" \
    join - --name bo --identity "$SECRET/r-bo.key" --publish tone:440 --listen stage --keys-from-stdin --relays disabled --duration 220
  local bo=$LAUNCHED cy= dee= eve= clipping=
  printf '%s\n' "$(<"$SECRET/r.ticket")" >&"$keys"
  local -A cpu=()
  wait_for 90 has_line "$log" "CPU_ONE " && cpu[one]=$(python3 "$HERE/cpu.py" "$app" "$cpu_s")
  wait_for 30 has_line "$log" "CPU_ONE_STILL " && cpu[one_still]=$(python3 "$HERE/cpu.py" "$app" "$cpu_s")
  wait_for 60 has_line "$log" BO_SEAT
  launch_mosh "wav:$OUT/r-cy.wav" "$SECRET/r.ticket" /dev/null "$OUT/r-cy.err" \
    join - --name cy --identity "$SECRET/r-cy.key" --publish tone:660 --listen stage --relays disabled --duration 220
  cy=$LAUNCHED
  wait_for 60 has_line "$log" "SEATS " && shot r-seats
  wait_for 30 has_line "$log" "LEVEL " && shot r-level
  wait_for 30 has_line "$log" "YOURS " && shot r-yours
  wait_for 30 has_line "$log" "BO seat-level" && sed -n 's/^E2E BO \(seat-level .*\)$/\1/p' "$log" >&"$keys"
  wait_for 30 has_line "$log" "GUEST_LEVEL " && shot r-guest-level
  if wait_for 30 has_line "$log" LEAVE_START; then clip r-leave 4 & clipping=$!; fi
  wait_for 30 has_line "$log" "LEFT "
  launch_mosh none "$SECRET/r.ticket" /dev/null "$OUT/r-dee.err" \
    join - --name dee --identity "$SECRET/r-dee.key" --listen stage --relays disabled --duration 220 \
    --queue "$OUT/r-songs/Low tide.wav" --play-queue
  dee=$LAUNCHED
  if wait_for 60 has_line "$log" "THREE "; then
    clip r-bars 4 &
    shot r-three
    wait $! 2>/dev/null
  fi
  wait_for 30 has_line "$log" "BADGES " && shot r-badges
  launch_mosh none "$SECRET/r.ticket" /dev/null "$OUT/r-eve.err" \
    join - --name eve --identity "$SECRET/r-eve.key" --publish tone:1400 --listen stage --relays disabled --duration 220
  eve=$LAUNCHED
  wait_for 60 has_line "$log" "CPU_FOUR " && cpu[four]=$(python3 "$HERE/cpu.py" "$app" "$cpu_s")
  wait_for 30 has_line "$log" "CPU_FOUR_STILL " && cpu[four_still]=$(python3 "$HERE/cpu.py" "$app" "$cpu_s")
  wait "$app"; local rc=$?
  rec_stop
  [ -n "$clipping" ] && wait "$clipping" 2>/dev/null
  kill -INT "$bo" "$cy" "$dee" "$eve" 2>/dev/null; wait "$bo" "$cy" "$dee" "$eve" 2>/dev/null
  exec {keys}>&-
  sleep 0.5
  check "R app exit 0" "$rc" "exit $rc"
  grep -q '^E2E MODE mode=multi chip=Multi · 0 of 4 empty=Multi: up to 4 play at once\. Join with your audio\. seats=0$' "$log"
  check "R the host picks Multi from the mode chip, and the stage card is empty" $? "$(grep '^E2E MODE' "$log")"
  grep -q '^E2E BO_SEAT chip=Multi · 1 of 4 seats=1 ' "$log"
  check "R bo's share takes the first seat on its own" $? "$(grep '^E2E BO_SEAT' "$log")"
  grep -q '^E2E SEATS chip=Multi · 2 of 4 seats=2 layout=c2 .* owners=bo,cy levels=100%,100% yours=100% compact=false seatsEnd=[0-9][0-9]* freeEnd=[0-9][0-9]* edge=[0-9][0-9]* whole=true sets=none$' "$log"
  check "R two seats play, bo's and cy's, each at 100%, side by side and whole inside the 720 px window" $? "$(grep '^E2E SEATS' "$log")"
  grep -q '^E2E LEVEL seats=1:25:0,2:100:null by=Set by ada pct=25% cy=100%$' "$log"
  check "R the host's slider sets bo's seat to 25% for the room, Set by ada, and cy's stays at 100%" $? "$(grep '^E2E LEVEL' "$log")"
  grep -q '^E2E YOURS saved=50 shows=50% seats=25,100 by=Set by ada$' "$log"
  check "R Your level at 50% is saved on this device and leaves the room's seat levels alone" $? "$(grep '^E2E YOURS' "$log")"
  grep -q '^E2E GUEST_LEVEL seats=1:25:0,2:40:1 by=Set by bo pct=40%$' "$log"
  check "R bo, a guest, sets cy's seat to 40% for the room, and the app shows 40% and Set by bo" $? "$(grep '^E2E GUEST_LEVEL' "$log")"
  grep -q '^E2E CPU_ONE seats=1 on=true$' "$log" && grep -q '^E2E CPU_FOUR seats=4 on=true,true,true,true$' "$log"
  check "R the bars move on one seat, then on each of four" $? "$(grep -E '^E2E CPU_(ONE|FOUR) ' "$log" | paste -sd '|' -)"
  local c; for c in one one_still four four_still; do [[ ${cpu[$c]:-} =~ ^[0-9.]+$ ]] || cpu[$c]=; done
  [ -n "${cpu[one]}" ] && [ -n "${cpu[one_still]}" ] && [ -n "${cpu[four]}" ] && [ -n "${cpu[four_still]}" ]
  check "R the app's CPU, percent of one core over $cpu_s s" $? "one seat: ${cpu[one]:-?} with bars, ${cpu[one_still]:-?} under reduced motion; four seats: ${cpu[four]:-?} with bars, ${cpu[four_still]:-?} under reduced motion"
  grep -q '^E2E LEFT gone=true seats=1 shrank=true outro=true said=cy left the stage\. ' "$log"
  check "R the host takes cy off the stage, cy's tile shrinks and fades out before it goes, and a screen reader hears that cy left" $? "$(grep '^E2E LEFT' "$log" | cut -c1-400)"
  grep -q '^E2E THREE chip=Multi · 3 of 4 seats=3 layout=c3 .* owners=bo,dee,ada (you) on=true,true,true bars=[0-9:]*:3:[0-9.]*,[0-9:]*:1:[0-9.]*,[0-9:]*:5:[0-9.]* hearts=[0-9:]*:none,[0-9:]*:true:Favorite Low tide,[0-9:]*:false:Favorite High wire said=You joined the stage\.$' "$log"
  check "R three seats, bo's tone, dee's queue and the app's queue: each seat's bars stand at its own band, 3, 1 and 5, each seat with a song has a heart, dee's pressed, and a screen reader hears the app join" $? "$(grep '^E2E THREE' "$log")"
  grep -q '^fans: "ada"$' "$OUT/r-dee.err"
  check "R dee sees the app love its song on the second seat" $? "$(grep '^fans:' "$OUT/r-dee.err" | head -3 | paste -sd '|' -)"
  grep -q '^E2E BADGES on=0,1,3 read=On stage members=0:ada,1:bo,2:cy,3:dee$' "$log"
  check "R Everyone here badges ada, bo and dee, on stage, and not cy, whose seat left" $? "$(grep '^E2E BADGES' "$log")"
  grep -q '^E2E FOUR chip=Multi · 4 of 4 seats=4 .* bars=[0-9:]*:3:[0-9.]*,[0-9:]*:1:[0-9.]*,[0-9:]*:5:[0-9.]*,[0-9:]*:4:[0-9.]*$' "$log"
  check "R eve's 1400 Hz takes the last seat, and its bars stand at band 4" $? "$(grep '^E2E FOUR' "$log")"
  grep -q '^E2E WAVE look=wave,wave,wave,wave own=true dupIds=$' "$log"
  check "R in the wave look each seat draws with a gradient of its own, and no id shows twice on the page" $? "$(grep '^E2E WAVE' "$log")"
  local r line
  r=$(python3 -I "$HERE/multi.py" "$log" "$OUT/r-app.wav" "$OUT/r-bo.wav" "$OUT/r-cy.wav" "$OUT/r-chart.png" 2>&1)
  while IFS= read -r line; do say "R $line"; done < <(grep '^level ' <<<"$r")
  grep -q '^check ' <<<"$r" || check "R the three recordings give levels" 1 "$r"
  while IFS= read -r line; do
    line=${line#check }
    case $line in
      ok\ *) line=${line#ok }; check "R ${line%%: *}" 0 "${line#*: }" ;;
      *) line=${line#FAIL }; check "R ${line%%: *}" 1 "${line#*: }" ;;
    esac
  done < <(grep '^check ' <<<"$r")
}

# Run S: round robin turns follow the song. The app hosts as ada, bo and cy join with queues of short
# tones, and the app builds a custom sequence, "A A BBB C", while ada's long song plays. Round 2 plays
# it: the songs end on their own, the app presses Skip on one and Pass on another. dee joins mid-round
# and leaves before its block. Nothing is recorded: the proof is the bar, the rows and the host's log.
run_turns() {
  say "--- S: round robin follows the song: a custom sequence, a skip and a pass, a member who joins and leaves, a sequence that empties"
  local log=$OUT/s-app.log began=$SECONDS; : >"$log"
  python3 - "$OUT" <<'PY'
import sys, wave, numpy as np
# name, seconds, Hz: ada's first song holds the stage while the app builds the sequence.
for name, secs, hz in [("s-long", 10, 440), ("s-short", 3, 523), ("s-bo", 3, 392), ("s-cy", 3, 330), ("s-cy-long", 40, 294), ("s-dee", 3, 262)]:
    t = np.arange(48000 * secs) / 48000
    x = (0.4 * np.sin(2 * np.pi * hz * t) * np.minimum(1, (secs - t) * 20) * 32767).astype("<i2")
    with wave.open(f"{sys.argv[1]}/{name}.wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  local js; js=$(cat "$E2E/lib.js" "$E2E/turns.js"); js=${js//__LONG__/$OUT/s-long.wav}; js=${js//__SHORT__/$OUT/s-short.wav}
  printf '%s' "$js" >"$OUT/s-script.js"
  rec_start s
  APP_TIMEOUT=150 launch_app none "$OUT/s-script.js" "$SECRET/s-app.key" "$OUT/s-app.fifo" "$OUT/s-app.err"
  local app=$LAUNCHED
  wait_for 60 has_file "$SECRET/s.ticket"; check "S app hosted (ticket issued)" $?
  [ -s "$SECRET/s.ticket" ] || { kill "$app" 2>/dev/null; return; }
  # bo is member 1 and cy member 2, so the letters read A ada, B bo, C cy.
  launch_mosh none "$SECRET/s.ticket" /dev/null "$OUT/s-bo.err" \
    join - --name bo --identity "$SECRET/s-bo.key" --listen stage --relays disabled --duration 150 \
    --queue "$OUT/s-bo.wav" --queue "$OUT/s-bo.wav" --queue "$OUT/s-bo.wav" --publish tone:392
  local bo=$LAUNCHED
  wait_for 30 grep -q '^joined as member 1' "$OUT/s-bo.err"
  launch_mosh none "$SECRET/s.ticket" /dev/null "$OUT/s-cy.err" \
    join - --name cy --identity "$SECRET/s-cy.key" --listen stage --relays disabled --duration 120 \
    --queue "$OUT/s-cy.wav" --queue "$OUT/s-cy-long.wav" --publish tone:330
  local cy=$LAUNCHED dee=
  wait_for 60 has_line "$log" SEQ_BUILT && shot s-sequence
  wait_for 30 has_line "$log" SAVED && shot s-ready
  wait_for 60 has_line "$log" PASSED && shot s-marks
  launch_mosh none "$SECRET/s.ticket" /dev/null "$OUT/s-dee.err" \
    join - --name dee --identity "$SECRET/s-dee.key" --listen stage --relays disabled --duration 120 \
    --queue "$OUT/s-dee.wav"
  dee=$LAUNCHED
  wait_for 60 has_line "$log" JOINED && shot s-join
  kill -INT "$dee" 2>/dev/null
  wait_for 60 has_line "$log" LEFT && shot s-leave
  wait_for 30 has_line "$log" ALONE && kill -INT "$cy" 2>/dev/null
  wait_for 30 has_line "$log" RESET && shot s-reset
  # Killed, bo says no Bye: its connection drops, and the host keeps it away for 20 s.
  wait_for 60 has_line "$log" SHARE && shot s-share && kill -KILL "$bo" 2>/dev/null
  wait_for 40 has_line "$log" AWAY && shot s-away
  wait "$app"; local rc=$?
  rec_stop
  wait "$dee"; local drc=$?
  wait "$cy"; local crc=$?
  wait "$bo" 2>/dev/null
  sleep 0.5
  check "S app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/s-app.err"
  check "S mosh join dee left cleanly" "$drc" "exit $drc"
  check "S mosh join cy left cleanly" "$crc" "exit $crc"
  grep -q '^E2E MEMBERS 0:ada,1:bo,2:cy queues=5,3,2$' "$log"; check "S ada, bo and cy joined with their queues" $? "$(grep '^E2E MEMBERS' "$log")"
  grep -q '^E2E ROUND1 round=1 slots=ada:now bo:plan cy:plan chip=Round robin · ABAB · 1 song status=Round 1\. ada.s turn, song 1 of 1\. Next: bo\. turns=0=Turn 1 1=Turn 2 2=Turn 3 3=-$' "$log"
  check "S Round robin starts in turn: three slots, the chip reads ABAB, and each row shows its turn" $? "$(grep '^E2E ROUND1' "$log")"
  grep -q '^E2E SEQ_BUILT added=A B C A moved=A A B C letters=A A BBB C kind=Custom count=6 of 64 slots save=true$' "$log"
  check "S the sequencer adds a block, the keyboard moves it, + raises bo's, and the letters read A A BBB C, 6 of 64 slots, Custom" $? "$(grep '^E2E SEQ_BUILT' "$log")"
  grep -qE '^E2E SEQ_BOX body=([3-9][0-9]{2}|[0-9]{4,}) dialog=[0-9]+ row=true window=720$' "$log"
  check "S the sequencer's body keeps its height at the 720 px window, so the letters, tray and row all show" $? "$(grep '^E2E SEQ_BOX' "$log")"
  grep -q '^E2E SEQ_HEARD Added ada, 1 song, place 4 of 4\. | Picked up ada, 1 song, place 4 of 4\. | ada, place 3 of 4\. | ada, place 2 of 4\. | Dropped ada at place 2 of 4\. | bo, 2 songs\. | bo, 3 songs\.$' "$log"
  check "S each step of the sequencer is announced: add, pick up, move, drop and +" $? "$(grep '^E2E SEQ_HEARD' "$log")"
  grep -q '^E2E SAVED round=1 chip=Round robin · A A BBB C · 1 song note=The saved sequence plays from the next round\. .* slots=ada:now bo:plan cy:plan ' "$log"
  check "S Save keeps round 1 as it was, the chip reads the saved sequence, and the status line says it plays from the next round" $? "$(grep '^E2E SAVED' "$log")"
  grep -q 'focus=seq-open ' "$log"; check "S closing the sequencer gives focus back to Sequence" $? "$(grep '^E2E SAVED' "$log" | grep -o 'focus=[^ ]*')"
  grep -q '^at work: .*"ada" in sequencer' "$OUT/s-bo.err"
  check "S bo sees ada at work in the Sequencer while it is open" $? "$(grep '^at work' "$OUT/s-bo.err" | paste -sd '|' -)"
  grep -q '^shot from "ada": turns:sequence$' "$OUT/s-bo.err"
  check "S Save shoots ada's laser at the turns on bo's screen" $? "$(grep '^shot from' "$OUT/s-bo.err" | paste -sd '|' -)"
  grep -q '^E2E ROUND2 slots=ada:now ada:plan bo:plan bo:plan bo:plan cy:plan chip=.*A A BBB C · 1 song note=none turns=0=Turns 1, 2 1=Turn 3 2=Turn 4 3=-' "$log"
  check "S round 2 plays the saved sequence: six slots, and the rows show Turns 1, 2 for ada, 3 for bo and 4 for cy" $? "$(grep '^E2E ROUND2' "$log")"
  grep -q '^E2E SKIPPED slots=ada:ended ada:skipped bo:now bo:plan bo:plan cy:plan skip=true$' "$log"
  check "S a song that ends takes the check, and Skip on the next takes the skip mark" $? "$(grep '^E2E SKIPPED' "$log")"
  grep -q '^E2E PASSED slots=ada:ended ada:skipped bo:ended bo:passed bo:passed cy:now dee:plan' "$log" ||
    grep -q '^E2E PASSED slots=ada:ended ada:skipped bo:ended bo:passed bo:passed cy:now status=' "$log"
  check "S Pass on bo's second song gives its slot and the rest of its block the pass mark, and cy's turn starts" $? "$(grep '^E2E PASSED' "$log")"
  grep -q '^shot from "ada": turns:pass$' "$OUT/s-bo.err"
  check "S Pass shoots ada's laser at the turns" $? "$(grep '^shot from' "$OUT/s-bo.err" | paste -sd '|' -)"
  grep -q '^E2E JOINED slots=ada:ended ada:skipped bo:ended bo:passed bo:passed cy:now dee:plan turns=0=Turns 1, 2 1=Turn 3 2=Turn 4 3=Turn 5 ' "$log"
  check "S dee joins mid-round: a block at the end of the round, and its row reads Turn 5" $? "$(grep '^E2E JOINED' "$log")"
  grep -q '^E2E LEFT slots=ada:ended ada:skipped bo:ended bo:passed bo:passed cy:now gone:left turns=0=Turns 1, 2 1=Turn 3 2=Turn 4 3=- cy=cy:now stage=2:255 round=2 cyShare=After their queue$' "$log"
  check "S dee leaves before its block: its slot goes grey with the eject mark, its row is gone, cy's turn goes on, and cy's share plays after its queue" $? "$(grep '^E2E LEFT' "$log")"
  grep -q '^E2E ALONE letters=C chip=Round robin · C · 1 song resets=0 round=2 stage=2:255$' "$log"
  check "S while cy's song plays the round's last turn, the host removes every block but cy's and saves C for the next round" $? "$(grep '^E2E ALONE' "$log")"
  grep -q '^E2E RESET toast=info:Everyone in the sequence left, so it is In turn again\. chip=Round robin · ABAB · 1 song round=3$' "$log"
  check "S cy leaves mid-song, so the saved sequence empties and the round rolls in one step: it goes back to In turn, and the host gets one toast that says so" $? "$(grep '^E2E RESET' "$log")"
  grep -q '^E2E SHARE stage=1:[0-9]* counts=No song shown: counts a song every 4 min line=bo.s turn · song 1 of 1$' "$log"
  check "S once bo's queue is empty its share plays its turn, and the stage card says a share with no song counts one every 4 min" $? "$(grep '^E2E SHARE' "$log")"
  grep -q '^E2E AWAY tag=Away idle=The first member in the sequence to share or queue starts a turn\. chip=Round robin · ABAB · 1 song$' "$log"
  check "S bo's connection drops: its row says Away, and with nobody ready the stage card says who starts a turn" $? "$(grep '^E2E AWAY' "$log")"
  # The stage moved when each song ended, not on a timer: ada's 10 s song held it for about 10 s, then
  # bo, cy, ada, bo and cy took it in order. The guests' logs name the stage too.
  sed -n 's/^E2E STAGES //p' "$log" >"$OUT/s-stages.json"
  jq -e '[.[:6][] | .[1]] == ["0:255","1:255","2:255","0:255","1:255","2:255"] and (.[1][0] > 8500 and .[1][0] < 11000) and (.[2][0] - .[1][0] > 2500 and .[2][0] - .[1][0] < 4500) and (.[3][0] - .[2][0] > 2500 and .[3][0] - .[2][0] < 4500)' "$OUT/s-stages.json" >/dev/null
  check "S the stage went ada, bo, cy, ada, bo, cy, each turn as long as its songs: ada's 10 s song held it for 10 s, bo's and cy's 3 s songs for 3 s each" $? "$(cat "$OUT/s-stages.json")"
  local order
  order=$(grep -o 'stage [a-z]*:255' "$OUT/s-bo.err" | awk '{print $2}' | uniq | head -n 6 | paste -sd, -)
  [ "$order" = "ada:255,bo:255,cy:255,ada:255,bo:255,cy:255" ]
  check "S the guests saw the same order in their logs" $? "$order"
  say "S ran in $((SECONDS - began)) s"
}

# T: the saucers. The app picks its saucer on the maker's Saucer tab in Settings, hosts, and 15 `mosh
# join` guests make a room of 16: dj, in a party hat, puts a beat on stage from its queue, 12 more of this build, each
# in a different full saucer look that `saucer-looks.mjs` makes, and old, the last stable release's
# `mosh` on audiomosh/20, which sends none, love it and dance, and rex pops a headbang last. The page
# checks the room holds and draws every look, then draws them as a dev.124 build does, forces the mosh
# pit and a showpiece through its debug-only e2e events, and parks the saucers under Motion: Reduced.
# In flight, during the showpiece and parked, seat.py finds where dj's alien is drawn and its seat.
run_app_flies_saucers() {
  say "--- T: the app picks its saucer, then, with Keep aliens off the controls off, 16 different saucers swarm over the whole room to a beat, drawn from their looks and as dev.124 draws them, with a guest's headbang, the mosh pit, a showpiece, reduced motion and a 0.4.0 guest"
  local log=$OUT/t-app.log; : >"$log"
  local old_built=1; build_last_stable && old_built=0
  if [ -z "$CI_MODE" ]; then
    check "T the last stable release's mosh is built" "$old_built" "$MOSH_OLD (build log: $OUT/last-stable.log)"
  elif [ "$old_built" != 0 ]; then
    say "T CI has no last stable mosh: old runs this build, and the 0.4.0 check is skipped"
  fi
  local beat=$OUT/t-beat.wav
  python3 "$HERE/beat.py" make "$beat"; check "T beat fixture" $?
  # Each guest's saucer look and its nearest #153 saucer, from the app's own saucer.ts.
  local looks; looks=$(node --experimental-strip-types "$HERE/saucer-looks.mjs" lines); check "T the guests' saucer looks are valid, all different and wear every option" $? "$(wc -l <<<"$looks") looks"
  local js; js=$(cat "$E2E/lib.js" "$E2E/saucers.js"); js=${js//__LOOKS__/$(node --experimental-strip-types "$HERE/saucer-looks.mjs" json)}
  printf '%s' "$js" >"$OUT/t-script.js"
  printf '{"aliensOffControls":false}\n' >"$SECRET/t-app.key.settings.json"
  rec_start t
  APP_TIMEOUT=240 launch_app "wav:$OUT/t-app.wav" "$OUT/t-script.js" "$SECRET/t-app.key" "$OUT/t-app.fifo" "$OUT/t-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" MAKER && shot t-maker
  # The maker saves the nearest #153 saucer and the saucer look together: ringed, cherry paint (206) and rainbow lights (205).
  jq -e '.saucer.hull == "ringed" and .saucer.paint == "cherry" and .saucer.lights == "rainbow"
    and (.saucerLook | length == 13 and .[0] == 2 and .[7] == 206 and .[9] == 205)' "$SECRET/t-app.key.settings.json" >/dev/null 2>&1
  check "T settings.json holds the saucer and the saucer look" $? "$(tr -d '\n ' <"$SECRET/t-app.key.settings.json" 2>/dev/null | grep -o '"saucer":{[^}]*}\|"saucerLook":\[[^]]*\]' | paste -sd ' ' -)"
  wait_for 60 has_file "$SECRET/t.ticket"; check "T app hosted (ticket issued)" $?
  [ -s "$SECRET/t.ticket" ] || { kill "$app" 2>/dev/null; rec_stop; return; }
  local guests=() g
  # The saucer a guest flies: its look in bytes 25 to 37, and its nearest #153 saucer in bytes 1 to 5.
  saucer_of() { awk -v n="$1" '$1 == n { printf "--saucer-look=%s --saucer=%s", $2, $3 }' <<<"$looks"; }
  # shellcheck disable=SC2046 # saucer_of prints two words
  launch_mosh none "$SECRET/t.ticket" /dev/null "$OUT/t-dj.err" \
    join - --name dj --identity "$SECRET/t-dj.key" --relays disabled --duration 200 --listen solo:0:0 --love --queue "$beat" --play-queue --mark partyHat $(saucer_of dj)
  guests+=("$LAUNCHED")
  for g in bo cy di ed fe gu hu io ju ko lu; do
    # shellcheck disable=SC2046
    launch_mosh none "$SECRET/t.ticket" /dev/null "$OUT/t-$g.err" \
      join - --name "$g" --identity "$SECRET/t-$g.key" --relays disabled --duration 200 --listen solo:0:0 --love $(saucer_of "$g")
    guests+=("$LAUNCHED")
  done
  # mo works in Settings the whole time, so a member's alien is out of its saucer at every step.
  # shellcheck disable=SC2046
  launch_mosh none "$SECRET/t.ticket" /dev/null "$OUT/t-mo.err" \
    join - --name mo --identity "$SECRET/t-mo.key" --relays disabled --duration 200 --listen solo:0:0 --love --menu settings $(saucer_of mo)
  guests+=("$LAUNCHED")
  local old=
  if [ "$old_built" = 0 ]; then
    "$MOSH_OLD" join - --name old --identity "$SECRET/t-old.key" --relays disabled --duration 200 --output none \
      --listen solo:0:0 --love <"$SECRET/t.ticket" >/dev/null 2>"$OUT/t-old.err" &
    old=$!; PIDS+=("$old")
  else
    launch_mosh none "$SECRET/t.ticket" /dev/null "$OUT/t-old.err" \
      join - --name old --identity "$SECRET/t-old.key" --relays disabled --duration 200 --listen solo:0:0 --love
    old=$LAUNCHED
  fi
  wait_for 120 has_line "$log" SWARM && rec_window t-dance
  wait_for 30 has_line "$log" READY_REX
  rec_window_stop; rec_window t-react
  # shellcheck disable=SC2046
  launch_mosh none "$SECRET/t.ticket" /dev/null "$OUT/t-rex.err" \
    join - --name rex --identity "$SECRET/t-rex.key" --relays disabled --duration 200 --listen solo:0:0 --love --react headbang $(saucer_of rex)
  guests+=("$LAUNCHED")
  wait_for 60 has_line "$log" REACT && shot t-react
  sleep 3; rec_window_stop
  # The settle waits up to 60 s and the count up to 20 s of real time on a slow runner (e2e/saucers.js).
  wait_for 100 has_line "$log" CROWD && shot t-swarm
  wait_for 30 has_line "$log" ROOM16 && shot t-room-16
  wait_for 30 has_line "$log" MARKED && { shot t-marked; crop_box t-marked "$log" MARKED; }
  wait_for 30 has_line "$log" "OLDVIEW " && shot t-old-view
  wait_for 30 has_line "$log" MOSHING && rec_window t-mosh
  wait_for 30 has_line "$log" "MOSH " && { rec_window_stop; shot t-mosh; }
  wait_for 40 has_line "$log" "SEATSHOT phase=flight" && shot t-seat-flight
  wait_for 40 has_line "$log" "SEATSHOT phase=out" && shot t-seat-out
  wait_for 30 has_line "$log" MOVE && shot t-move
  wait_for 40 has_line "$log" "SEATSHOT phase=move" && shot t-seat-move
  wait_for 30 has_line "$log" STILL && shot t-still
  wait_for 30 has_line "$log" FOCUS && shot t-still-focus
  wait_for 40 has_line "$log" "SEATSHOT phase=rest" && shot t-seat-rest
  wait "$app"; local rc=$?
  rec_stop
  local old_alive=1; kill -0 "$old" 2>/dev/null && old_alive=0
  kill -INT "${guests[@]}" "$old" 2>/dev/null; wait "${guests[@]}" "$old" 2>/dev/null
  sleep 0.5
  check "T app exit 0" "$rc" "exit $rc"
  grep -qE '^E2E MAKER saved=ringed/cherry/rainbow bytes=([0-9]+,){12}[0-9]+ focus=true said=[^ ]+ preview=true randomize=true errors=0$' "$log"
  check "T the maker's Saucer tab saves each pick at once, keeps the focus on it and says it, the preview and Randomize follow, and the page throws nothing" $? "$(grep '^E2E MAKER' "$log")"
  grep -q '^E2E SWARM saucers=15 dancing=1[0-9] pattern=[a-z]* hidden=true pointer=none mine=true errors=0$' "$log"
  check "T 15 saucers fly, the guests' aliens dance, the sky takes no pointer and is hidden from screen readers" $? "$(grep '^E2E SWARM' "$log")"
  grep -qE '^E2E LOOKS members=16 guests=14 exact=14 nearest=14 ada=true old=true distinct=16 errors=0$' "$log"
  check "T the app holds every look byte for byte: the 14 guests' saucer looks and nearest #153 saucers, ada's as the maker saved them, old's plain, 16 different" $? "$(grep '^E2E LOOKS' "$log")"
  # The guests print each member's saucer look on a `saucers:` line: ada's bytes as the maker saved them, and every guest's as it sent them.
  local ada_bytes; ada_bytes=$(sed -n 's/^E2E MAKER .* bytes=\([0-9,]*\) focus=.*/\1/p' "$log")
  local line; line=$(grep '^saucers:' "$OUT/t-lu.err" 2>/dev/null | grep -F '"ada"=' | grep -F '"rex"=' | tail -n1)
  local missing=() name bytes
  [ -n "$ada_bytes" ] && grep -qF "\"ada\"=$ada_bytes" <<<"$line" || missing+=(ada)
  while read -r name bytes _; do grep -qF "\"$name\"=$bytes" <<<"$line" || missing+=("$name"); done <<<"$looks"
  [ -n "$line" ] && [ ${#missing[@]} = 0 ]
  check "T a guest's saucers: line shows ada's bytes as the maker saved them and each other guest's as it sent them" $? "${missing[*]:+missing: ${missing[*]}}${line:+ ($(grep -o '"[a-z]*"=' <<<"$line" | wc -l) members)}"
  grep -qE '^E2E DRAWN saucers=16 hulls=16 distinct=10 trails=16 worn=1[0-9] errors=0$' "$log"
  check "T each of the 16 saucers draws the hull its look names (all 10 hulls), and a trail where its look has one" $? "$(grep '^E2E DRAWN' "$log")"
  grep -qE '^E2E TRAILS worn=(1[0-9]) svgIsArt=true size=120x100 outside=\1 crowded=[0-9.]+% withTrails=[0-9.]+% running=[1-9][0-9]* errors=0$' "$log"
  check "T a trail is not crowding: each saucer's art is its 120 by 100 box, and the trails lie outside it and run" $? "$(grep '^E2E TRAILS' "$log")"
  grep -qE '^E2E MARKED member=dj mark=partyHat seen=true hull=jelly trail=true ' "$log"
  check "T dj, on stage in a jelly saucer with the cage dome, a pattern, a decal and a trail, wears its party hat on its rider" $? "$(grep '^E2E MARKED' "$log" | sed 's/ box=.*//')"
  # A script reads boxes, and WebKit can paint a marked rider (a `foreignObject`) apart from its saucer while its box
  # sits in the dome: the known bug. So the shot shows it, and this line points at it. It is reported, not failed.
  say "T note: dj's marked rider: box at $(grep -o 'dx=[-0-9.]* dy=[-0-9.]*' <<<"$(grep '^E2E MARKED' "$log")") of the saucer's art; where it is painted is in t-marked.png"
  grep -q '^E2E ROOM16 saucers=16 tags=16 pattern=wave$' "$log"
  check "T the 16 different saucers fly in the wave, each with its name tag" $? "$(grep '^E2E ROOM16' "$log")"
  grep -q '^E2E OLDVIEW saucers=16 trails=0 hulls=16 four=true errors=0$' "$log" && grep -qE '^E2E OLDVIEW_OFF trails=1[0-9] hulls=16 errors=0$' "$log"
  check "T with mosh-e2e:old-saucers on, every saucer draws from bytes 1 to 5 as dev.124 does: no trail and one of #153's four hulls, and the trails and hulls come back when it is off" $? "$(grep '^E2E OLDVIEW' "$log" | paste -sd '|' -)"
  grep -qE '^E2E MENU member=[0-9]+ out=true opacity=0 presence=true others-out=0$' "$log"
  check "T mo, at work in Settings, flies out: its saucer's dome is empty and its alien hovers by Settings" $? "$(grep '^E2E MENU' "$log")"
  grep -q '^E2E REACT member=rex react=headbang seen=true saucers=16 errors=0$' "$log"
  check "T rex, the 16th, pops a headbang and its saucer plays it" $? "$(grep '^E2E REACT' "$log")"
  # A pair that passes by crowds for a moment; one parked on another crowds for the whole 3 s of
  # sky time. So the wave fails on one pair crowded for 2 s of sky time, or on two pairs at all.
  grep -qE '^E2E CROWD saucers=16 pattern=wave settled=true sky=[0-9.]+s real=[0-9.]+s fps=[0-9.]+ pairs=[01] brushes=[0-9]+ longest=[01]\.[0-9]s samples=[1-9][0-9]+( crowding=[^ ]+)?$' "$log"
  check "T with 16 saucers settled in the wave in 10 s of the sky's own time, no pair covers another's art by a tenth for 2 s of it in a row, and at most one pair does for 0.2 s in a row" $? "$(grep '^E2E CROWD' "$log")"
  grep -qE '^E2E MOSH pattern=mosh rushed=[1-9][0-9]* crashed=[0-9]+ errors=0$' "$log"
  check "T in the mosh pit saucers rush" $? "$(grep '^E2E MOSH ' "$log")"
  grep -q '^E2E MOVE member=dj move=cow seen=true errors=0$' "$log"
  check "T dj's saucer plays Cow Lift" $? "$(grep '^E2E MOVE' "$log")"
  grep -qE '^E2E STILL motion=reduce still=true saucers=16 steady=1[2-6] held=true running=0 trails=1[0-9] trailRunning=0 crowded=0\.0% errors=0$' "$log"
  check "T with Motion set to Reduced all 16 saucers park apart, their trails stay and run no animation, and at least 12 with no showpiece or reaction hold still" $? "$(grep '^E2E STILL' "$log")"
  grep -qE '^E2E FOCUS member=[0-9]+ focused=true clear=true opacity=0\.12 middle=false errors=0$' "$log" && grep -qE '^E2E UNFOCUS member=[0-9]+ clear=false$' "$log"
  check "T parked under reduced motion, a saucer dims to 0.12 while a focused control lies under its name tag alone, and clears once it goes" $? "$(grep -E '^E2E (UN)?FOCUS' "$log" | tr '\n' ' ')"
  # The page pinned dj's alien and its seat in each shot (e2e/saucers.js); seat.py finds both. Out
  # at work in a menu, the rider's alien hides with its mark: no dot shows in the whole window, and
  # the blue square drawn over the seat outside the rider shows the dome is in the shot.
  local p pinned px seated=0 says=()
  for p in flight out move rest; do
    pinned=$(grep -m1 "^E2E SEATSHOT phase=$p " "$log")
    px=$(python3 -I "$HERE/seat.py" "$OUT/t-seat-$p.png" "$(grep -o 'view=[^ ]*' <<<"$pinned" | cut -d= -f2)" \
      "$(grep -o 'near=[^ ]*' <<<"$pinned" | cut -d= -f2)" 2>&1)
    says+=("$p: $(grep -o 'marked=.* rider=[0-9.]*' <<<"$pinned") $px")
    grep -q 'marked=true posed=true ' <<<"$pinned" || seated=1
    case $p in
      out) grep -q ' rider=0 ' <<<"$pinned" && grep -qE '^alien=none seat=none ref=[0-9.]+,[0-9.]+ ' <<<"$px" || seated=1 ;;
      *) grep -q ' rider=1 ' <<<"$pinned" && grep -qE ' off=[0-2]\.[0-9]$' <<<"$px" || seated=1 ;;
    esac
    case $p in
      flight) grep -qE 'move=- react=- tilt=([6-9]|[1-9][0-9]+) ' <<<"$pinned" || seated=1 ;;
      out | rest) grep -q 'move=- react=- ' <<<"$pinned" || seated=1 ;;
      move) grep -q 'move=cow ' <<<"$pinned" || seated=1 ;;
    esac
  done
  check "T dj's alien, in its party hat, is drawn in its dome, within 3 px, tilted in flight, during Cow Lift and parked, and hides when it is out at work in a menu" "$seated" "${says[*]}"
  grep -qE '^E2E OLD here=true saucer=true hull=[a-z]+ errors=0$' "$log"
  check "T old is still in the room, in a saucer drawn from its alien" $? "$(grep '^E2E OLD here' "$log")"
  if [ "$old_built" = 0 ]; then
    [ "$old_alive" = 0 ] && ! grep -qiE 'protocol|refused|error' "$OUT/t-old.err"
    check "T the guest on 0.4.0 stays in the room through the headbang it is never sent" $? "$(grep -iE 'protocol|refused|error|left' "$OUT/t-old.err" | head -n1)"
  fi
}

# U: the maker's Saucer tab. The app opens it in Settings, under Profile, shows each of the seven parts
# (`u-part-<slot>`, stitched into `u-parts`, the wall of parts), picks an option on every part and a hue
# and a tone on one, keeps the hull on Randomize through six Randomizes, unlocks all, reads the contrast
# badges and the help line, saves the look in use as saved look 1, randomizes and wears it back, and
# renames it to 13 emoji. Then it hosts, a `mosh join` guest of this build joins and sees the saucer
# travel, and the app shows the saved look worn. The checks of the files the app wrote come last.
run_app_makes_saucer() {
  say "--- U: the app makes a saucer on the maker's Saucer tab, keeps a part on Randomize, saves the look and wears it back, and a guest sees it fly"
  local log=$OUT/u-app.log; : >"$log"
  local looks; looks=$(node --experimental-strip-types "$HERE/saucer-looks.mjs" lines)
  local js; js=$(cat "$E2E/lib.js" "$E2E/saucer-maker.js"); js=${js//__LOOKS__/$(node --experimental-strip-types "$HERE/saucer-looks.mjs" json)}
  printf '%s' "$js" >"$OUT/u-script.js"
  local slots=(hull dome rim lights trail pattern decal) slot
  rec_start u
  APP_TIMEOUT=240 launch_app none "$OUT/u-script.js" "$SECRET/u-app.key" "$OUT/u-app.fifo" "$OUT/u-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" TAB && shot u-saucer-tab
  for slot in "${slots[@]}"; do wait_for 30 has_line "$log" "PART $slot " && shot "u-part-$slot"; done
  # The wall of parts: each part's tabs and panel, cut from its shot by the box the page reported, side by side.
  local crops=() box x y w h
  for slot in "${slots[@]}"; do
    box=$(sed -n "s/^E2E PART $slot .* box=\([0-9,]*\)\$/\1/p" "$log")
    [ -n "$box" ] || continue
    IFS=, read -r x y w h <<<"$box"
    convert "$OUT/u-part-$slot.png" -crop "$((w + 8))x$((h + 8))+$((x > 4 ? x - 4 : 0))+$((y > 4 ? y - 4 : 0))" +repage "$OUT/u-part-$slot.crop.png" && crops+=("$OUT/u-part-$slot.crop.png")
  done
  [ ${#crops[@]} = 7 ] && montage "${crops[@]}" -tile 4x2 -geometry +8+8 -background '#0b0d12' "$OUT/u-parts.png"
  check "U the wall of parts: seven parts' tiles stitched into u-parts" $? "$(identify -format '%wx%h %k colors' "$OUT/u-parts.png" 2>/dev/null)"
  rm -f "$OUT"/u-part-*.crop.png
  wait_for 120 has_file "$SECRET/u.ticket"; check "U app hosted (ticket issued)" $?
  [ -s "$SECRET/u.ticket" ] || { kill "$app" 2>/dev/null; rec_stop; return; }
  # dj plays a beat from its queue, so it is on stage, in a mark and its own full saucer look.
  local beat=$OUT/u-beat.wav
  python3 "$HERE/beat.py" make "$beat"; check "U beat fixture" $?
  # shellcheck disable=SC2046
  launch_mosh none "$SECRET/u.ticket" /dev/null "$OUT/u-dj.err" \
    join - --name dj --identity "$SECRET/u-dj.key" --relays disabled --duration 150 --listen solo:0:0 --love --queue "$beat" --play-queue --mark moon \
    $(awk '$1 == "dj" { printf "--saucer-look=%s --saucer=%s", $2, $3 }' <<<"$looks")
  local dj=$LAUNCHED
  wait_for 60 has_line "$log" ROOM && shot u-room
  wait_for 90 has_line "$log" MARKED && { shot u-marked; crop_box u-marked "$log" MARKED; }
  wait_for 90 has_line "$log" WORN && shot u-saved-look
  wait "$app"; local rc=$?
  rec_stop
  kill -INT "$dj" 2>/dev/null; wait "$dj" 2>/dev/null
  sleep 0.5
  check "U app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/u-app.err"
  grep -qE '^E2E TAB selected=true parts=7 preview=13 randomize="Randomize saucer" alien-tab=true errors=0$' "$log"
  check "U the maker has an Alien tab and a Saucer tab, the Saucer tab open with its seven parts, the preview's 13 bytes and Randomize saucer" $? "$(grep '^E2E TAB' "$log")"
  local bad=()
  for slot in "${slots[@]}"; do grep -qE "^E2E PART $slot tiles=([0-9]+)/\1 swatches=true box=" "$log" || bad+=("$slot"); done
  [ ${#bad[@]} = 0 ]; check "U each part shows a tile for every option (10, 6, 6, 6, 10, 7 and 8) and its colors' classics and greys" $? "${bad[*]:+bad: ${bad[*]}}$(grep -c '^E2E PART' "$log") parts"
  grep -qE '^E2E PICKS parts=7 saved=7 focus=true said=true hue=true hueQuiet=true tintName="[^"]+" swatch=true bytes=([0-9]+,){12}[0-9]+ errors=0$' "$log"
  check "U an option on every part, a hue and a tone on the hull's paint and a classic on the lights: each saves at once and keeps the focus, a tile or swatch is announced, and a slider step speaks only through its value text" $? "$(grep '^E2E PICKS' "$log")"
  grep -q '^E2E KEEP pressed=true said=true tab=true unlock="Unlock all (1)" randomized=6 held=6 changed=6 alien=6 announced=6 errors=0$' "$log"
  check "U with the hull kept, six Randomizes keep its shape and paint, change other parts, leave the alien alone and say the new saucer" $? "$(grep '^E2E KEEP' "$log")"
  grep -q '^E2E UNLOCK pressed=false button=false tab=false said="Every saucer part changes on Randomize again" errors=0$' "$log"
  check "U Unlock all frees the hull and says so" $? "$(grep '^E2E UNLOCK' "$log")"
  grep -qE '^E2E BADGES n=2 marked=true ratioed=true list=.* output=0 settingsOutput=0 errors=0$' "$log"
  check "U the paint picker shows its two contrast badges, each with a check or a cross and a ratio, and the maker has no <output> element" $? "$(grep '^E2E BADGES' "$log")"
  grep -q '^E2E HELP seconds=true bytes=true errors=0$' "$log"
  check "U the help line says a change reaches the room within a few seconds and that only 32 bytes travel" $? "$(grep '^E2E HELP' "$log")"
  grep -q '^E2E SAVE name="Look 1" same=true bytes=.* said="Saved as Look 1" label="Wear saved look 1, Look 1, wearing now" errors=0$' "$log"
  check "U the look in use is saved to saved look 1 with its saucer's 13 bytes" $? "$(grep '^E2E SAVE' "$log")"
  grep -q '^E2E WEAR randomized=true bytes=.* same=true saucer=.* said="Wearing Look 1" wearing=true errors=0$' "$log"
  check "U after a Randomize, wearing saved look 1 brings the saucer's bytes back" $? "$(grep '^E2E WEAR' "$log")"
  local emoji=🛸👽🚀🌙🪐🌟🔥💫🎧🎵🌈🍕🐙
  grep -q '^E2E RENAME same=true graphemes=13 points=13 units=26 capped=24 said="Renamed to .*" focus=true errors=0$' "$log"
  check "U saved look 1 renamed to 13 emoji keeps all 13 (26 UTF-16 units), and a longer name stops at 24" $? "$(grep '^E2E RENAME' "$log")"
  grep -qE '^E2E ROOM saucers=2 ada=true dj=true adaHull=teacup/teacup djHull=jelly/jelly errors=0$' "$log"
  check "U hosted, the room holds both saucer looks and the sky draws the app's worn teacup and dj's jelly" $? "$(grep '^E2E ROOM' "$log")"
  grep -qE '^E2E MARKED member=dj mark=moon seen=true hull=jelly trail=true ' "$log"
  check "U dj, on stage in its jelly saucer, wears its moon on its rider" $? "$(grep '^E2E MARKED' "$log" | sed 's/ box=.*//')"
  # A script reads boxes, and WebKit can paint a marked rider (a `foreignObject`) apart from its saucer while its box
  # sits in the dome: the known bug. So the shot shows it, and this line points at it. It is reported, not failed.
  say "U note: dj's marked rider: box at $(grep -o 'dx=[-0-9.]* dy=[-0-9.]*' <<<"$(grep '^E2E MARKED' "$log")") of the saucer's art; where it is painted is in u-marked.png"
  grep -qE '^E2E TRAVEL bytes=([0-9]+,){12}[0-9]+ errors=0$' "$log" && grep -qE '^E2E WORN bytes=([0-9]+,){12}[0-9]+ preview=true wearing=true errors=0$' "$log"
  check "U back in Settings, a Randomize and then wearing saved look 1 again show the saucer worn in the preview" $? "$(grep -E '^E2E (TRAVEL|WORN)' "$log" | paste -sd '|' -)"
  # What the files and the guest hold. The app's settings file keeps the worn look and its name; the
  # guest's `saucers:` lines show ada's bytes at join, after the Randomize and after wearing it back.
  local f=$SECRET/u-app.key.settings.json worn away at_join after_random after_wear nearest
  worn=$(jq -r '.saucerLook | join(",")' "$f" 2>/dev/null)
  nearest=$(node --experimental-strip-types "$HERE/saucer-looks.mjs" nearest "$worn" 2>&1)
  jq -e --arg n "$emoji" '.savedLooks[0].name == $n and (.savedLooks[0].name | length) == 13 and (.savedLooks[0].saucerLook == .saucerLook)
    and ([.saucer.hull, .saucer.paint, .saucer.lights, .saucer.dome, .saucer.trim] | join(",")) == $s' --arg s "$nearest" "$f" >/dev/null 2>&1
  check "U settings.json keeps saved look 1's 13 emoji and its saucer, the saucer look worn, and its nearest #153 saucer" $? "$nearest (worn $worn)"
  away=$(sed -n 's/^E2E TRAVEL bytes=\([0-9,]*\) .*/\1/p' "$log")
  at_join=$(grep -n "\"ada\"=$worn" "$OUT/u-dj.err" | head -n1 | cut -d: -f1)
  after_random=$(grep -n "\"ada\"=$away" "$OUT/u-dj.err" | head -n1 | cut -d: -f1)
  after_wear=$(grep -n "\"ada\"=$worn" "$OUT/u-dj.err" | tail -n1 | cut -d: -f1)
  [ -n "$worn" ] && [ -n "$at_join" ] && [ -n "$after_random" ] && [ -n "$after_wear" ] && [ "$at_join" -lt "$after_random" ] && [ "$after_random" -lt "$after_wear" ]
  check "U the guest's saucers: lines show ada's worn saucer at join, the randomized one, then the worn one again" $? "lines ${at_join:-none}, ${after_random:-none}, ${after_wear:-none}"
}

mode=${1:-run}
case $mode in doctor | run) ;; *) echo "usage: verify.sh [doctor|run]" >&2; exit 2 ;; esac
# Sourced, it stops here, before any journey runs.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
mkdir -p "$OUT"; chmod 700 "$OUT"
if [ "$mode" = run ]; then
  # Clear the last run's own files, nothing else. Doctor never does.
  rm -r -f -- "$SECRET" "$OUT/xdg" "$OUT/tools" "$OUT/d-media" "$OUT/fx" "$REPORT"
  rm -f -- "$OUT"/*.png "$OUT"/*.wav "$OUT"/*.log "$OUT"/*.err "$OUT"/*.js "$OUT"/*.fifo "$OUT"/*.mkv "$OUT"/*.sock "$OUT"/*.args
  umask 077; mkdir -p -m 700 "$SECRET" "$OUT/xdg"
  : >"$OUT/journeys.tsv"
else
  REPORT=$OUT/doctor.txt; : >"$REPORT"
fi

say "verify $mode $(date -u +%FT%TZ) commit $(git -C "$ROOT" rev-parse --short HEAD) root $ROOT"
doctor
[ "$FAILS" = 0 ] || { say "RESULT FAIL ($FAILS failed checks, nothing was run)"; exit 1; }
[ "$mode" = doctor ] && { say "RESULT OK (doctor only)"; exit 0; }

build
[ "$FAILS" = 0 ] || { say "RESULT FAIL (build)"; exit 1; }

# Child stdout goes through `strip`, which files the ticket away from the log.
for r in a-app b-app b-host c-app d-app e-host f-host g-app g-host h-app i-app j-app k-app k-restart l-app m-app m-join n-app o-app p-app q-app r-app s-app t-app u-app; do mkfifo "$OUT/$r.fifo"; done
strip "$SECRET/a.ticket" "$OUT/a-app.log" <"$OUT/a-app.fifo" & PIDS+=($!)
strip "$SECRET/b.ticket" "$OUT/b-app.log" <"$OUT/b-app.fifo" & PIDS+=($!)
strip "$SECRET/b.ticket" "$OUT/b-host.log" <"$OUT/b-host.fifo" & PIDS+=($!)
strip "$SECRET/c.ticket" "$OUT/c-app.log" <"$OUT/c-app.fifo" & PIDS+=($!)
strip "$SECRET/d.ticket" "$OUT/d-app.log" <"$OUT/d-app.fifo" & PIDS+=($!)
strip "$SECRET/e.ticket" "$OUT/e-host.log" <"$OUT/e-host.fifo" & PIDS+=($!)
strip "$SECRET/f.ticket" "$OUT/f-host.log" <"$OUT/f-host.fifo" & PIDS+=($!)
strip "$SECRET/g.ticket" "$OUT/g-app.log" <"$OUT/g-app.fifo" & PIDS+=($!)
strip "$SECRET/g.ticket" "$OUT/g-host.log" <"$OUT/g-host.fifo" & PIDS+=($!)
strip "$SECRET/h.ticket" "$OUT/h-app.log" <"$OUT/h-app.fifo" & PIDS+=($!)
strip "$SECRET/i.ticket" "$OUT/i-app.log" <"$OUT/i-app.fifo" & PIDS+=($!)
strip "$SECRET/j.ticket" "$OUT/j-app.log" <"$OUT/j-app.fifo" & PIDS+=($!)
strip "$SECRET/k.ticket" "$OUT/k-app.log" <"$OUT/k-app.fifo" & PIDS+=($!)
strip "$SECRET/k.ticket" "$OUT/k-restart.log" <"$OUT/k-restart.fifo" & PIDS+=($!)
strip "$SECRET/l.ticket" "$OUT/l-app.log" <"$OUT/l-app.fifo" & PIDS+=($!)
strip "$SECRET/m.ticket" "$OUT/m-app.log" <"$OUT/m-app.fifo" & PIDS+=($!)
strip "$SECRET/m-new.ticket" "$OUT/m-join.log" <"$OUT/m-join.fifo" & PIDS+=($!)
strip "$SECRET/n.ticket" "$OUT/n-app.log" <"$OUT/n-app.fifo" & PIDS+=($!)
strip "$SECRET/o.ticket" "$OUT/o-app.log" <"$OUT/o-app.fifo" & PIDS+=($!)
strip "$SECRET/p.ticket" "$OUT/p-app.log" <"$OUT/p-app.fifo" & PIDS+=($!)
strip "$SECRET/q.ticket" "$OUT/q-app.log" <"$OUT/q-app.fifo" & PIDS+=($!)
strip "$SECRET/r.ticket" "$OUT/r-app.log" <"$OUT/r-app.fifo" & PIDS+=($!)
strip "$SECRET/s.ticket" "$OUT/s-app.log" <"$OUT/s-app.fifo" & PIDS+=($!)
strip "$SECRET/t.ticket" "$OUT/t-app.log" <"$OUT/t-app.fifo" & PIDS+=($!)
strip "$SECRET/u.ticket" "$OUT/u-app.log" <"$OUT/u-app.fifo" & PIDS+=($!)

run_app_hosts
run_app_joins
run_app_queues
run_app_shows_playing
run_app_volume
run_cli_presses_next
run_app_follows_beat
run_personal_queue
run_app_chatters
run_app_offers_keys
run_app_closes_reminder
run_app_shows_friend_progress
run_app_hands_over
run_app_tempers
run_app_shows_marks
run_elected_queue
run_app_meets_old
run_multi_stage
run_turns
run_app_flies_saucers
run_app_makes_saucer
rec_stop
run_journeys

cleanup
rm -f -- "$OUT"/*.fifo "$OUT"/*.shot.err
# -a: a NUL byte must not hide a ticket in a stderr file. Audio, images and recordings cannot hold the
# text; ci.sh reads those with OCR before anything is published.
if leaked=$(grep -raEil --exclude='*.wav' --exclude='*.png' --exclude='*.mkv' 'mosh[0-9][a-z0-9]{30,}' "$OUT" 2>/dev/null) && [ -n "$leaked" ]; then
  check "no ticket in outputs" 1 "$leaked"
else
  check "no ticket in outputs" 0
fi
if [ "$FAILS" = 0 ]; then say "RESULT OK"; else say "RESULT FAIL ($FAILS failed checks)"; fi
[ "$FAILS" = 0 ]
