#!/usr/bin/env bash
# verify.sh [doctor|run]
#   doctor  read-only: tools, display, Discord share. Exit 1 if the run would refuse.
#   run     doctor, build, then both directions against a `mosh` peer. Default.
# Outputs go to <worktree>/target/verify/. Exit 0 only if every check passed.
# Sound never plays: the app output is `none` or `wav:`, the CLI output is `none` or `wav:`.
# The room secret never reaches a log: `strip` moves every ticket line into $SECRET.
set -uo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git -C "$HERE" rev-parse --show-toplevel)
OUT=$ROOT/target/verify
SECRET=$OUT/.secret
MOSH=$ROOT/target/debug/mosh
APP=$ROOT/target/debug/audiomosh-app
E2E=$HERE/e2e
DISP=${VERIFY_DISPLAY:-:1}
APP_ENV=(GDK_BACKEND=x11 "DISPLAY=$DISP" WEBKIT_DISABLE_DMABUF_RENDERER=1)
PIDS=()
FAILS=0

say() { printf '%s\n' "$*" | tee -a "$OUT/report.txt"; }
check() { # check <name> <0|1 pass> [detail]
  if [ "$2" = 0 ]; then say "PASS $1${3:+: $3}"; else say "FAIL $1${3:+: $3}"; FAILS=$((FAILS + 1)); fi
}

cleanup() {
  local p
  for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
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

# True when a Discord share with audio is live, or when PipeWire cannot be read (fail closed).
# Same test as mosh_audio::capture::discord_share_active: a node named discord_capture.
discord_live() {
  local n
  n=$(pw-dump 2>/dev/null | python3 -c '
import json, sys
d = json.load(sys.stdin)
print(sum(1 for o in d if o.get("type") == "PipeWire:Interface:Node"
          and o.get("info", {}).get("props", {}).get("node.name") == "discord_capture"))') || return 0
  [ "$n" != 0 ]
}

doctor() {
  local t
  for t in cargo npm python3 pw-dump import identify; do
    command -v "$t" >/dev/null; check "tool $t" $?
  done
  python3 -c 'import numpy' 2>/dev/null; check "python numpy" $?
  [ -S "/tmp/.X11-unix/X${DISP#:}" ]; check "display $DISP" $?
  if discord_live; then
    check "no Discord share live" 1 "a discord_capture node exists, or PipeWire is unreadable; refusing to run"
  else
    check "no Discord share live" 0
  fi
}

build() {
  say "build: frontend, mosh, app (log: target/verify/build.log)"
  {
    [ -d "$ROOT/app/node_modules" ] || npm --prefix "$ROOT/app" ci
    npm --prefix "$ROOT/app" run build &&
      cargo build --manifest-path "$ROOT/Cargo.toml" -p mosh-cli &&
      cargo build --manifest-path "$ROOT/Cargo.toml" -p audiomosh-app --features tauri/custom-protocol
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

shot() { # shot <name>: screenshot the app window
  local f=$OUT/$1.png colors
  env "${APP_ENV[@]}" import -window AudioMosh "$f" 2>"$OUT/$1.shot.err"
  colors=$(identify -format %k "$f" 2>/dev/null || echo 0)
  [ "$colors" -ge 10 ]; check "screenshot $1" $? "target/verify/$1.png, $colors colors"
}

tone() { # tone <name> <wav> <hz>
  local r
  r=$(python3 "$HERE/tone.py" "$2" "$3" 2>&1); check "$1: tone $3 Hz within 1 Hz" $? "$r"
}

# Run A: the app hosts and shares tone:440, `mosh join` records it.
run_app_hosts() {
  say "--- A: app hosts and shares, mosh joins and records"
  local log=$OUT/a-app.log; : >"$log"
  cat "$E2E/lib.js" "$E2E/host.js" >"$OUT/a-script.js"
  env "${APP_ENV[@]}" MOSH_IDENTITY="$SECRET/a-app.key" MOSH_E2E_SCRIPT="$OUT/a-script.js" MOSH_E2E_OUTPUT=none \
    timeout 120 "$APP" >"$OUT/a-app.fifo" 2>"$OUT/a-app.err" &
  local app=$!; PIDS+=("$app")
  wait_for 60 has_line "$log" LOBBY && shot a-lobby
  wait_for 60 has_file "$SECRET/a.ticket"; check "A app hosted (ticket issued)" $?
  [ -s "$SECRET/a.ticket" ] || { kill "$app" 2>/dev/null; return; }
  "$MOSH" join - --name guest --identity "$SECRET/a-guest.key" --output "wav:$OUT/a-join.wav" \
    --listen solo:0:0 --relays disabled --duration 12 <"$SECRET/a.ticket" >/dev/null 2>"$OUT/a-join.err" &
  local peer=$!; PIDS+=("$peer")
  wait_for 60 has_line "$log" READY && shot a-room
  wait "$app"; local rc=$?
  wait "$peer"; local prc=$?
  sleep 0.5
  check "A app exit 0" "$rc" "exit $rc"
  check "A mosh join exit 0" "$prc" "exit $prc"
  grep -q '^E2E SHARED state=live' "$log"; check "A share is live in the UI" $?
  grep -q '^E2E GUEST_JOINED' "$log"; check "A guest appears in the room" $?
  grep '^E2E STATS' "$log" | grep -q '"tx":[1-9]'; check "A app sent packets" $? "$(grep '^E2E STATS' "$log")"
  tone "A mosh join heard the app" "$OUT/a-join.wav" 440
}

# Run B: `mosh host --publish tone:440`, the app joins and records what it plays.
run_app_joins() {
  say "--- B: mosh hosts and publishes, app joins and records"
  local log=$OUT/b-app.log; : >"$log"
  "$MOSH" host --name h --publish tone:440 --output none --relays disabled --identity "$SECRET/b-host.key" \
    --duration 60 >"$OUT/b-host.fifo" 2>"$OUT/b-host.err" &
  local host=$!; PIDS+=("$host")
  wait_for 30 has_file "$SECRET/b.ticket"; check "B mosh host ready (ticket issued)" $?
  [ -s "$SECRET/b.ticket" ] || return
  local t js; t=$(<"$SECRET/b.ticket"); js=$(cat "$E2E/lib.js" "$E2E/join.js")
  printf '%s' "${js//__TICKET__/$t}" >"$SECRET/b-script.js"; t=
  env "${APP_ENV[@]}" MOSH_IDENTITY="$SECRET/b-app.key" MOSH_E2E_SCRIPT="$SECRET/b-script.js" MOSH_E2E_OUTPUT="wav:$OUT/b-app.wav" \
    timeout 120 "$APP" >"$OUT/b-app.fifo" 2>"$OUT/b-app.err" &
  local app=$!; PIDS+=("$app")
  wait_for 60 has_line "$log" LOBBY && shot b-lobby
  wait_for 90 has_line "$log" READY && shot b-room
  wait "$app"; local rc=$?
  kill "$host" 2>/dev/null; wait "$host" 2>/dev/null
  sleep 0.5
  check "B app exit 0" "$rc" "exit $rc"
  grep -q '^E2E JOINED' "$log"; check "B app joined the room" $?
  local st; st=$(grep '^E2E STATS' "$log")
  grep -q '"rx":[1-9]' <<<"$st" && grep -q '"underruns":0' <<<"$st" && grep -q '"streams":1' <<<"$st"
  check "B app received packets, no underruns, one stream" $? "$st"
  grep -q '^E2E UI .*stage=playing' "$log"; check "B stage shows playing" $?
  grep -q '^E2E LEFT' "$log"; check "B app left cleanly" $?
  tone "B app heard mosh host" "$OUT/b-app.wav" 440
}

mode=${1:-run}
mkdir -p "$OUT"; chmod 700 "$OUT"
# Clear the last run's own files, nothing else.
rm -r -f -- "$SECRET" "$OUT/report.txt"
rm -f -- "$OUT"/*.png "$OUT"/*.wav "$OUT"/*.log "$OUT"/*.err "$OUT"/*.js "$OUT"/*.fifo
mkdir -p -m 700 "$SECRET"; umask 077

say "verify $(date -u +%FT%TZ) commit $(git -C "$ROOT" rev-parse --short HEAD)"
doctor
[ "$FAILS" = 0 ] || { say "RESULT FAIL ($FAILS failed checks, nothing was run)"; exit 1; }
[ "$mode" = doctor ] && { say "RESULT OK (doctor only)"; exit 0; }

build
[ "$FAILS" = 0 ] || { say "RESULT FAIL (build)"; exit 1; }

# Child stdout goes through `strip`, which files the ticket away from the log.
for r in a-app b-app b-host; do mkfifo "$OUT/$r.fifo"; done
strip "$SECRET/a.ticket" "$OUT/a-app.log" <"$OUT/a-app.fifo" & PIDS+=($!)
strip "$SECRET/b.ticket" "$OUT/b-app.log" <"$OUT/b-app.fifo" & PIDS+=($!)
strip "$SECRET/b.ticket" "$OUT/b-host.log" <"$OUT/b-host.fifo" & PIDS+=($!)

run_app_hosts
run_app_joins

cleanup
rm -f -- "$OUT"/*.fifo "$OUT"/*.shot.err
if leaked=$(grep -rIlE 'mosh1[a-z0-9]{30,}' "$OUT" 2>/dev/null) && [ -n "$leaked" ]; then
  check "no ticket in outputs" 1 "$leaked"
else
  check "no ticket in outputs" 0
fi
if [ "$FAILS" = 0 ]; then say "RESULT OK"; else say "RESULT FAIL ($FAILS failed checks)"; fi
[ "$FAILS" = 0 ]
