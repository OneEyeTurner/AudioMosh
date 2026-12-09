#!/usr/bin/env bash
# Joins the last stable release's own `mosh` to a room that runs Multi on this build, and checks
# that the old member stays connected and is shown an Open room with one stage: the room as
# AudioMosh 0.4.0 lays it out on `audiomosh/20` (crates/mosh-core/src/wire/v20.rs).
#
# It checks out the tag in downgrade/LAST_STABLE into a temporary worktree and builds that tag's
# `mosh-cli` there, then builds this tree's. The host (this build) runs Multi with a tone, a
# second new member shares another tone, and the old member shares a third, so Multi holds three
# seats while the old member must see one. All of them output to `none`, so nothing is audible.
# Needs the tag in this clone. The old build goes in MOSH_OLD_TARGET, by default inside the
# temporary directory: never share a target dir between two checkouts. This build goes in
# CARGO_TARGET_DIR, or target/.
# Usage: downgrade/wire-interop.sh
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/.." && pwd)
tag=$(tr -d '[:space:]' < "$here/LAST_STABLE")

fail() {
  echo "::error::$1" >&2
  exit 1
}

git -C "$root" rev-parse -q --verify "refs/tags/$tag" > /dev/null ||
  fail "no tag $tag in this clone: git fetch origin tag $tag"
parent=$(mktemp -d)
work=$parent/$tag
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2> /dev/null || true; done
  git -C "$root" worktree remove --force "$work" 2> /dev/null || true
  rm -rf "$parent"
}
trap cleanup EXIT
git -C "$root" worktree add -q --detach "$work" "$tag"

old_target=${MOSH_OLD_TARGET:-$parent/old-target}
new_target=${CARGO_TARGET_DIR:-$root/target}
(cd "$work" && CARGO_TARGET_DIR=$old_target cargo build --locked -q -p mosh-cli)
(cd "$root" && CARGO_TARGET_DIR=$new_target cargo build --locked -q -p mosh-cli)
old=$old_target/debug/mosh
new=$new_target/debug/mosh

# Waits up to 20 s for $2 (an extended regex) to show in the file $1.
wait_for() {
  for _ in $(seq 200); do
    grep -Eq -- "$2" "$1" 2> /dev/null && return 0
    sleep 0.1
  done
  fail "no line matching '$2' in $1:
$(cat "$1")"
}

common=(--output none --relays disabled)
"$new" host --name host --mode multi --publish tone:440 "${common[@]}" \
  --identity "$parent/host.key" --duration 60 > "$parent/host.out" 2> "$parent/host.err" &
pids+=($!)
wait_for "$parent/host.out" '^ticket: '
wait_for "$parent/host.err" 'mode Multi, stage host:0@100%'
ticket=$(sed -n 's/^ticket: //p' "$parent/host.out")

printf '%s\n' "$ticket" | "$new" join - --name bo --publish tone:660 "${common[@]}" \
  --identity "$parent/bo.key" --duration 60 2> "$parent/bo.err" &
pids+=($!)
wait_for "$parent/host.err" 'stage host:0@100%,bo:0@100%'

# The old member shares too, so it takes the third seat.
status=0
printf '%s\n' "$ticket" | "$old" join - --name old --publish tone:880 "${common[@]}" \
  --identity "$parent/old.key" --duration 6 2> "$parent/old.err" || status=$?
[ "$status" = 0 ] || fail "the old member exited with $status:
$(cat "$parent/old.err")"

grep -q '^joined as member' "$parent/old.err" || fail "the old member never joined"
grep -q '^leaving:' "$parent/old.err" || fail "the old member did not stay to its end"
grep -q 'disconnected' "$parent/old.err" && fail "the old member was disconnected"
# Every room it was shown is Open with at most one stage, and at the end its own.
rooms=$(grep -E ', mode ' "$parent/old.err")
echo "$rooms" | grep -q 'mode Multi' && fail "the old member was shown Multi:
$rooms"
echo "$rooms" | grep -Eq 'stage [^,]*,' && fail "the old member was shown two stages:
$rooms"
echo "$rooms" | tail -n 1 | grep -q 'mode Open, stage old:0$' ||
  fail "the old member's last room is not Open with its own seat:
$rooms"
# And the new host really did hold three seats at once while it was there.
wait_for "$parent/host.err" 'mode Multi, stage host:0@100%,bo:0@100%,old:0@100%'
echo "$tag stayed connected and saw Open with one stage while Multi held three seats."
echo "$rooms" | tail -n 1
