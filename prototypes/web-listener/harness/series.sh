#!/usr/bin/env bash
# series.sh <out dir> <trials> <seconds>, in trial.sh's environment.
set -uo pipefail
OUT=$1 N=$2 SECS=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROUGH=(--delay-ms 20 --jitter-ms 5 --stall-pct 0.5 --stall-ms 150 --long-pct 0.05 --long-ms 600)
mkdir -p "$OUT"
echo "rough link: ${ROUGH[*]}" >"$OUT/conditions.txt"
for i in $(seq "$N"); do
  for cond in clean rough; do
    dir="$OUT/$cond-$i"
    if [ "$cond" = rough ]; then
      python3 "$HERE/relay-link.py" --listen 3444 --relay 3443 "${ROUGH[@]}" >"$OUT/link-$i.log" 2>&1 &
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
