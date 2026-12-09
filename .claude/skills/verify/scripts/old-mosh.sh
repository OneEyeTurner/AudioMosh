#!/usr/bin/env bash
# old-mosh.sh <tag> <dest>: builds the `mosh` CLI of release <tag> and copies it to <dest>.
# Journeys L and N join the app's room with it, to prove a friend on that release still sees the app's
# alien. A tag never changes, so a <dest> that exists is kept. Fetches the tag when the clone lacks
# it. Builds in its own target dir, target/mosh-<tag>, never shared with this checkout's: Cargo
# would reuse its workspace crates (downgrade/check.sh says the same).
set -euo pipefail

tag=${1:?usage: old-mosh.sh <tag> <dest>}
dest=${2:?usage: old-mosh.sh <tag> <dest>}
[ -x "$dest" ] && exit 0
root=$(git rev-parse --show-toplevel)
# A shallow clone, as CI checks out, fetches only the tag's commit. A full one fetches its history,
# since --depth would make the clone shallow and cut its log at the tag.
if ! git -C "$root" rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  depth=()
  [ "$(git -C "$root" rev-parse --is-shallow-repository)" = true ] && depth=(--depth=1)
  git -C "$root" fetch --no-tags "${depth[@]}" origin "+refs/tags/$tag:refs/tags/$tag"
fi
parent=$(mktemp -d)
work=$parent/$tag
trap 'git -C "$root" worktree remove --force "$work" 2>/dev/null || true; rm -rf "$parent"' EXIT
git -C "$root" worktree add -q --detach "$work" "$tag"
target=$root/target/mosh-$tag
CARGO_TARGET_DIR=$target cargo build --manifest-path "$work/Cargo.toml" --locked -p mosh-cli
mkdir -p "$(dirname "$dest")"
cp "$target/debug/mosh" "$dest"
