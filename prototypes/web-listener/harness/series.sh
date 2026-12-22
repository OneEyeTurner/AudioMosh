#!/usr/bin/env bash
# series.sh <out dir> <trials> <seconds>: alternates clean and rough trials, so warm-up and drift
# favor neither. Clean dials the local relay directly (:3443). Rough dials it through
# relay-link.py on :3444, started fresh for each trial so its counts are that trial's.
# Takes trial.sh's environment.
set -uo pipefail
OUT=$1 N=$2 SECS=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROUGH=(20 5 0.5 150 0.05 600) # delay ms, jitter ms, stall %, stall ms, long %, long ms per hop
mkdir -p "$OUT"
echo "rough link per hop: ${ROUGH[*]}" >"$OUT/conditions.txt"
for i in $(seq "$N"); do
  for cond in clean rough; do
    dir="$OUT/$cond-$i"
    if [ "$cond" = rough ]; then
      python3 "$HERE/relay-link.py" 3444 3443 "${ROUGH[@]}" >"$OUT/link-$i.log" 2>&1 &
      LINK=$!
      sleep 0.5
      "$HERE/trial.sh" "$dir" "$SECS" https://localhost:3444/ >"$dir.log" 2>&1
      kill -INT $LINK; wait $LINK 2>/dev/null
      cp "$OUT/link-$i.log" "$dir/link.log"
    else
      "$HERE/trial.sh" "$dir" "$SECS" https://localhost:3443/ >"$dir.log" 2>&1
    fi
    echo "$(date +%T) $cond-$i $(uptime | sed 's/.*load/load/')"
  done
done
