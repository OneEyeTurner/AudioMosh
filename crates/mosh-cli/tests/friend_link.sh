#!/usr/bin/env bash
# Two friends and a stranger in the lobby, then a host in a room, over the friend link on loopback.
set -u
M=${MOSH:-$(cd "$(dirname "$0")/../../.." && pwd)/target/debug/mosh}
D=$(mktemp -d); cd "$D"
ADA=111; BIX=222; CY=333
common="--pass-service $D/service.key --relays disabled"
wait_line() { for _ in $(seq 100); do grep -m1 "$2" "$1" 2>/dev/null && return; sleep 0.1; done; echo "no '$2' in $1" >&2; return 1; }
addr() { wait_line "$1" '^friend-link: ' | sed 's/^friend-link: //'; }

# Bix sits in the lobby and counts Ada as a friend. Cy is nobody's friend.
$M friends $common --identity bix.key --discord $BIX --friend $ADA --duration 25 > bix.out 2>&1 &
P1=$!
BIX_AT=$(addr bix.out)
# Ada asks Bix. Cy, with a valid pass, asks Bix too.
$M friends $common --identity ada.key --discord $ADA --friend $BIX:$BIX_AT --duration 6 > ada.out 2>&1 &
P2=$!
$M friends $common --identity cy.key --discord $CY --friend $BIX:$BIX_AT --duration 6 > cy.out 2>&1 &
wait $P2 $!
echo "== Ada, Bix's friend, sees:";  grep -v '^friend-link' ada.out | sed "s/${BIX_AT%@*}/<bix>/g"
echo "== Cy, a stranger, sees:";     grep -v '^friend-link' cy.out
kill $P1 2>/dev/null; wait $P1 2>/dev/null

# Bix hosts a room. Ada's lobby shows it.
$M host $common --identity bix.key --discord $BIX --friend $ADA --output none --duration 12 > host.out 2>&1 &
P4=$!
HOST_AT=$(addr host.out)
$M friends $common --identity ada.key --discord $ADA --friend $BIX:$HOST_AT --duration 5 > ada2.out 2>&1 &
P5=$!
$M friends $common --identity cy.key --discord $CY --friend $BIX:$HOST_AT --duration 5 > cy2.out 2>&1 &
wait $P5 $!
echo "== Ada sees Bix hosting:";     grep -v '^friend-link' ada2.out | sed "s/${HOST_AT%@*}/<bix>/g"
echo "== Cy sees:";                  grep -v '^friend-link' cy2.out
kill $P4 2>/dev/null; wait 2>/dev/null
grep -il 'error' *.out | sed 's/^/errors in /'
