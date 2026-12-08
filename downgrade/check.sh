#!/usr/bin/env bash
# Loads the files this build writes, downgrade/fixtures, with the last stable release's own code.
# A dev build can go back to stable (untick Get dev builds), so everything it leaves in the app's
# folders must load there without loss or a crash. Persisted formats only add fields
# (ARCHITECTURE.md, Persisted files). Each module's tests check that the fixtures are what this
# build writes; MOSH_WRITE_FIXTURES=1 cargo test writes them again.
#
# It checks out the tag in downgrade/LAST_STABLE into a temporary worktree, adds each module in
# downgrade/last-stable/ to the loader it tests as a child test module, and runs those tests.
# After a release, follow step 9 of docs/releasing.md: the tag goes in LAST_STABLE, last-stable/
# follows any loader the release renamed or changed, and each file it reads for the first time
# gets a fixture, a module and a line in loaders below.
# Needs the tag in this clone. Builds in that worktree's target/, unless CARGO_TARGET_DIR is set:
# never share one with another checkout, because Cargo would reuse its workspace crates.
# Usage: downgrade/check.sh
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
trap 'git -C "$root" worktree remove --force "$work" 2> /dev/null || true; rm -rf "$parent"' EXIT
git -C "$root" worktree add -q --detach "$work" "$tag"

# Each loader, its module in last-stable/, and the test that module runs.
loaders=(
  "app/src-tauri/src/settings.rs settings.rs audiomosh-app settings::downgrade::last_stable_reads_settings_json"
  "app/src-tauri/src/recent.rs recent.rs audiomosh-app recent::downgrade::last_stable_reads_rooms_json_and_resume_json"
  "app/src-tauri/src/invites.rs invites.rs audiomosh-app invites::downgrade::last_stable_reads_known_json"
  "app/src-tauri/src/favorites.rs favorites.rs audiomosh-app favorites::downgrade::last_stable_reads_favorites_json"
  "app/src-tauri/src/library.rs library.rs audiomosh-app library::downgrade::last_stable_reads_library_json"
  "crates/mosh-engine/src/handoff/journal.rs journal.rs mosh-engine handoff::journal::downgrade::last_stable_reads_handoff_json"
  "crates/mosh-engine/src/tools/mod.rs tools.rs mosh-engine tools::downgrade::last_stable_reads_tools_json"
  "crates/mosh-engine/src/net.rs identity.rs mosh-engine net::downgrade::last_stable_reads_identity_key"
)
for entry in "${loaders[@]}"; do
  read -r file module _ _ <<< "$entry"
  [ -f "$work/$file" ] || fail "$tag has no $file. Update downgrade/check.sh for it."
  printf '\n#[cfg(test)]\n#[path = "%s"]\nmod downgrade;\n' "$here/last-stable/$module" >> "$work/$file"
done

# The app embeds its page when it builds. These tests need none of it.
if [ ! -e "$work/app/dist/index.html" ]; then
  mkdir -p "$work/app/dist"
  echo '<!doctype html>' > "$work/app/dist/index.html"
fi

export MOSH_DOWNGRADE_DIR=$here
log=$parent/test.log
# Both crates run, so one report names every file that fails.
status=0
cargo test --manifest-path "$work/Cargo.toml" --locked -p audiomosh-app downgrade:: 2>&1 | tee -a "$log" || status=1
cargo test --manifest-path "$work/Cargo.toml" --locked -p mosh-engine --lib downgrade:: 2>&1 | tee -a "$log" || status=1

# A filter that matches nothing passes, so check that each test ran.
missing=$status
for entry in "${loaders[@]}"; do
  read -r _ _ _ test <<< "$entry"
  if ! grep -qxF "test $test ... ok" "$log"; then
    echo "::error::$test did not run and pass" >&2
    missing=1
  fi
done
[ "$missing" = 0 ] || exit 1
echo "$tag loads every file this build writes."
