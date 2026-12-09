#!/usr/bin/env bash
# The Multi stage in the real app: the app hosts in Multi and two `mosh` peers each share a tone and
# take a seat. Screenshots of the stage card with two seats and after the host sets a seat level
# land in $OUT. Both programs play to no device (`--output none`). It needs the debug app and `mosh`
# built (`npm --prefix app run tauri build -- --debug --no-bundle`, `cargo build -p mosh-cli`), an X
# display (VERIFY_DISPLAY, :1 by default, started as 1100x720 Xvfb when absent) and ImageMagick.
# Usage: multi.sh [out dir]
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git rev-parse --show-toplevel) || exit 1
TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
APP=$TARGET/debug/audiomosh-app
MOSH=$TARGET/debug/mosh
OUT=${1:-$ROOT/target/verify-multi}
DISP=${VERIFY_DISPLAY:-:1}
PIDS=()
cleanup() { local p; for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done; rm -r -f -- "$OUT/.secret"; }
trap cleanup EXIT
mkdir -p "$OUT/.secret" "$OUT/xdg"; chmod 700 "$OUT" "$OUT/.secret"
rm -f -- "$OUT"/*.png "$OUT"/*.log "$OUT"/*.err "$OUT"/*.fifo
if [ ! -S "/tmp/.X11-unix/X${DISP#:}" ]; then Xvfb "$DISP" -screen 0 1100x720x24 >/dev/null 2>&1 & PIDS+=($!); sleep 2; fi

cat "$HERE/e2e/lib.js" "$HERE/e2e/multi.js" >"$OUT/script.js"
mkfifo "$OUT/app.fifo"
# The app prints the ticket on stdout: file it away from the log.
( while IFS= read -r line; do
    case $line in
      "E2E TICKET "*) printf '%s\n' "${line#E2E TICKET }" >"$OUT/.secret/ticket.tmp" && mv "$OUT/.secret/ticket.tmp" "$OUT/.secret/ticket"; echo "E2E TICKET <redacted>" >>"$OUT/app.log" ;;
      *) echo "$line" >>"$OUT/app.log" ;;
    esac
  done <"$OUT/app.fifo" ) & PIDS+=($!)
has_line() { grep -q "^E2E $1" "$OUT/app.log" 2>/dev/null; }
wait_for() { local end=$((SECONDS + $1)); shift; while [ $SECONDS -lt $end ]; do "$@" && return 0; sleep 0.3; done; return 1; }
shot() { import -display "$DISP" -window root "$OUT/$1.png"; echo "shot $1"; }

env GDK_BACKEND=x11 "DISPLAY=$DISP" WEBKIT_DISABLE_DMABUF_RENDERER=1 "XDG_DATA_HOME=$OUT/xdg" \
  MOSH_IDENTITY="$OUT/.secret/app.key" MOSH_E2E_SCRIPT="$OUT/script.js" MOSH_E2E_OUTPUT=none \
  timeout 150 "$APP" >"$OUT/app.fifo" 2>"$OUT/app.err" & APP_PID=$!; PIDS+=($APP_PID)
wait_for 90 test -s "$OUT/.secret/ticket" || { echo "no ticket: see $OUT/app.err"; exit 1; }
for peer in "p1 330" "p2 440"; do
  set -- $peer
  "$MOSH" join - --name "$1" --identity "$OUT/.secret/$1.key" --publish "tone:$2" --relays disabled --duration 60 --output none \
    <"$OUT/.secret/ticket" >"$OUT/$1.log" 2>"$OUT/$1.err" & PIDS+=($!)
done
wait_for 60 has_line "SEATS " && shot multi-two-seats
wait_for 30 has_line "HOST_LEVEL " && shot multi-seat-level
wait "$APP_PID"; rc=$?
echo "app exit $rc"
grep -E "^E2E (MULTI|SEATS|HOST_LEVEL|YOUR_LEVEL|TAKEN_OFF|FAIL)" "$OUT/app.log"
[ "$rc" = 0 ]
