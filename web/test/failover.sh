#!/usr/bin/env bash
# failover.sh <host mosh> <listener mosh> <ann mosh>
#
# A host is killed with SIGKILL while lou, who only listens and joined first, and ann are in its
# room, on loopback with no relay. Succeeds when ann ends up hosting and lou stays in the room.
# For a `/30` ann, build ann's `mosh` from 48d86c1 (main before `audiomosh/31`). No sound: every
# output is `none`. The ticket passes through pipes, so it is never printed or written to disk.
set -uo pipefail
HOST_MOSH=$1 LOU_MOSH=$2 ANN_MOSH=$3
D=$(mktemp -d)
mkfifo "$D/host.out" "$D/lou.in" "$D/ann.in"
exec 3<>"$D/host.out"

run() { # <name> <mosh> <args...>
  local name=$1 mosh=$2
  shift 2
  mkdir "$D/$name"
  exec env -i PATH="$PATH" HOME="$D/$name" XDG_CONFIG_HOME="$D/$name" XDG_RUNTIME_DIR="$D/$name" \
    "$mosh" "$@" --name "$name" --output none --relays disabled
}
says() { grep -qF -- "$2" "$D/$1.log"; }
await() { # <seconds> <name> <text>
  for _ in $(seq $(($1 * 10))); do
    says "$2" "$3" && return 0
    sleep 0.1
  done
  return 1
}

(run host "$HOST_MOSH" host >&3 2>"$D/host.log") &
HOST=$!
read -r -t 10 -u 3 _ TICKET || { echo "no ticket"; kill $HOST; exit 2; }
(run lou "$LOU_MOSH" join - --listen-only <"$D/lou.in" >"$D/lou.log" 2>&1) &
LOU=$!
echo "$TICKET" >"$D/lou.in"
await 20 lou 'joined as' || { echo "lou did not join"; kill $HOST $LOU; exit 2; }
(run ann "$ANN_MOSH" join - <"$D/ann.in" >"$D/ann.log" 2>&1) &
ANN=$!
echo "$TICKET" >"$D/ann.in"
await 20 ann 'joined as' || { echo "ann did not join"; kill $HOST $LOU $ANN; exit 2; }
sleep 2

kill -9 $HOST
wait $HOST 2>/dev/null
KILLED=$(date +%s)
for _ in $(seq 700); do
  says ann 'is hosting now' && says lou 'is hosting now' && break
  ! kill -0 $LOU 2>/dev/null && ! kill -0 $ANN 2>/dev/null && break
  sleep 0.1
done
echo "after $(($(date +%s) - KILLED)) s"
sleep 1
for name in lou ann; do
  grep -hE 'joined as|Reconnect|hosting|Lost|Error|disconnected' "$D/$name.log" | sed "s/mosh2[a-z0-9]*/mosh2…/g; s/^/  $name: /"
done
status=1
if says ann '"ann" is hosting now' && says lou '"ann" is hosting now' && kill -0 $LOU 2>/dev/null; then
  echo "PASS: ann hosts, lou is in the room"
  status=0
else
  echo "FAIL: the room is lost"
fi
kill -INT $ANN $LOU 2>/dev/null
wait
exit $status
