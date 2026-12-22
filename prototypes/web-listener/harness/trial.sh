#!/usr/bin/env bash
# trial.sh <out dir> <seconds> <relay url>: one measured trial. A host shares the tone app; a web
# listener (headless Chromium) and a native `mosh join` listener, both forced through <relay url>,
# start together; a recorder takes the tone app's output and both listeners' outputs on one
# PipeWire clock; analyze.py measures the recording.
#
# Needs, in the caller's environment: the private PipeWire of pw-up.sh; the page served at $PAGE;
# $TONE, a WAV from make-tone.py longer than the trial; $MOSH, a `mosh` built with
# mosh-spike-relay.patch; $CA, the DER of the CA that signed the relay's certificate.
# Every sink is a null sink. The ticket stays in <out dir>/ticket.secret and in no log.
set -uo pipefail
OUT=$1 SECONDS_=$2 RELAY=$3
HERE=$(cd "$(dirname "$0")" && pwd)
PAGE=${PAGE:-http://localhost:8080/}
mkdir -p "$OUT"
now() { local t=$EPOCHREALTIME; echo "${t/[^0-9]/.}"; }
local_env=(NO_PROXY=localhost,127.0.0.1 no_proxy=localhost,127.0.0.1 "MOSH_SPIKE_RELAY=$RELAY" "MOSH_SPIKE_RELAY_CA=$CA")
cpu_s() { awk '{ print ($14 + $15) / 100 }' "/proc/$1/stat" 2>/dev/null; }

for s in mosh-null mosh-native mosh-web; do
  pw-dump | jq -e --arg n "$s" '.[] | select(.info.props["node.name"]? == $n and .info.props["factory.name"]? == "support.null-audio-sink")' >/dev/null ||
    { echo "refusing: $s is not a null sink" >&2; exit 2; }
done

# The tone app, into the source null sink.
pw-play --target mosh-null -P '{ application.name = "spike-tone" node.dont-reconnect = true }' "$TONE" 2>"$OUT/tone.log" &
TONE_PID=$!
for _ in $(seq 50); do pw-link -o | grep -q '^pw-play' && break; sleep 0.1; done

# The host, sharing the tone app.
HD=$(mktemp -d "$OUT/host-XXXX")
env XDG_CONFIG_HOME="$HD" HOME="$HD" "${local_env[@]}" \
  "$MOSH" host --name host --output none --publish app:spike-tone >"$OUT/ticket.secret" 2>"$OUT/host.log" &
HOST=$!
for _ in $(seq 150); do grep -q '^ticket: mosh2' "$OUT/ticket.secret" && break; sleep 0.2; done
grep -q '^ticket: mosh2' "$OUT/ticket.secret" || { echo "no ticket" >&2; kill $HOST; exit 1; }
sleep 2

# The recorder: channel 0 the source, 1 the web listener, 2 the native listener.
pw-record --target 0 -P '{ node.name = spike-rec node.autoconnect = false }' \
  --rate 48000 --channels 3 --channel-map FL,FR,FC --format f32 "$OUT/rec.wav" 2>"$OUT/rec.log" &
REC=$!
for _ in $(seq 50); do pw-link -i | grep -q spike-rec:input_FC && break; sleep 0.1; done
pw-link mosh-null:monitor_FL spike-rec:input_FL
pw-link mosh-web:monitor_FL spike-rec:input_FR
pw-link mosh-native:monitor_FL spike-rec:input_FC
REC_LINKED=$(now)
sleep 1

# Both listeners at once, so they share the relay's conditions.
NATIVE_LAUNCHED=$(now)
ND=$(mktemp -d "$OUT/native-XXXX")
sed -n 's/^ticket: //p' "$OUT/ticket.secret" |
  env XDG_CONFIG_HOME="$ND" HOME="$ND" MOSH_SPIKE_RELAY_ONLY=1 "${local_env[@]}" \
    "$MOSH" join - --name native --output device --duration "$SECONDS_" 2>"$OUT/native.log" &
NATIVE=$!
WEB_LAUNCHED=$(now)
env PULSE_SINK=mosh-web NO_PROXY=localhost,127.0.0.1 no_proxy=localhost,127.0.0.1 \
  node "$HERE/listen.cjs" --page "$PAGE" --ticket-file "$OUT/ticket.secret" --relay "$RELAY" \
  --seconds "$SECONDS_" --out "$OUT/web.json" --shot "$OUT/web.png" >"$OUT/web.log" 2>&1 &
WEB=$!
sleep $((SECONDS_ - 2))
NATIVE_CPU=$(cpu_s $NATIVE)
wait $NATIVE $WEB
sleep 1
kill -INT $REC; wait $REC 2>/dev/null
kill -INT $HOST; wait $HOST 2>/dev/null
kill $TONE_PID; wait $TONE_PID 2>/dev/null

cat >"$OUT/meta.json" <<EOF
{"rec_linked": $REC_LINKED, "native_launched": $NATIVE_LAUNCHED, "web_launched": $WEB_LAUNCHED,
 "seconds": $SECONDS_, "relay": "$RELAY", "native_cpu_s": ${NATIVE_CPU:-null}}
EOF
python3 "$HERE/analyze.py" "$OUT"
