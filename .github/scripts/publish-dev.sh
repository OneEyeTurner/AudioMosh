#!/usr/bin/env bash
# Points the rolling `dev` prerelease at this build. AudioMosh with Get dev builds on fetches
# https://github.com/<repo>/releases/download/dev/update.json. The order keeps that manifest
# pointing at files that exist: this build's files go up first, then its update.json, and only
# then do the last build's files go.
# The release also keeps AudioMosh Dev's last build: latest.json and the AudioMosh_Dev_ files it
# names. An AudioMosh Dev install older than that build fetches dev/latest.json and takes it; that
# build shows the move notice and loads no updater. Nothing here writes latest.json, so an
# AudioMosh Dev install never gets an AudioMosh build (ARCHITECTURE.md, Channels).
# A prerelease is never the repo's latest release, so the stable channel never sees a dev build.
# Needs gh with GH_TOKEN, and GITHUB_REPOSITORY, GITHUB_SHA and GITHUB_REF from Actions.
# Usage: publish-dev.sh <folder>. Sourced, it only defines its functions, for test-channels.sh.
set -euo pipefail
shopt -s inherit_errexit

MANIFEST=update.json
FROZEN=latest.json
# AudioMosh Dev's first build with the move notice. dev/latest.json must serve it or a later one
# before AudioMosh's dev builds go up, or an AudioMosh Dev install would wait for an update that
# never comes and never hear where dev builds went.
FROZEN_MIN=${FROZEN_MIN:-0.3.1-dev.44}

fail() {
  echo "::error::$1" >&2
  exit 1
}

# Whether version $1 sorts above version $2. Both are dev versions, X.Y.Z-dev.N.
newer() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n' "$1" "$2" | sort -V | tail -n 1)" = "$1" ]
}

# Reads AudioMosh Dev's frozen latest.json on stdin and prints the file names it points at, one
# per line. Fails unless it serves FROZEN_MIN or later and every URL is an AudioMosh_Dev_ file of
# the dev release, so the cleanup below can never delete what an AudioMosh Dev install fetches.
frozen_files() { # frozen_files <owner/repo>
  local repo=$1 json version urls url name
  json=$(cat)
  version=$(jq -re .version <<< "$json") || fail "$FROZEN has no version"
  if newer "$FROZEN_MIN" "$version"; then
    fail "$FROZEN serves AudioMosh Dev $version, older than $FROZEN_MIN, the first build with the move notice. Publish that build first."
  fi
  urls=$(jq -re '.platforms | to_entries | .[].value.url' <<< "$json") || fail "$FROZEN names no files"
  while read -r url; do
    name=${url#"https://github.com/$repo/releases/download/dev/"}
    if [ "$name" = "$url" ] || [[ ! $name =~ ^AudioMosh_Dev_[A-Za-z0-9._-]+$ ]]; then
      fail "$FROZEN points at $url, not an AudioMosh_Dev_ file of the dev release"
    fi
    echo "$name"
  done <<< "$urls"
}

# Checks this build's folder and prints its release files, one per line, the manifest last.
build_files() { # build_files <folder>
  local dir=$1 names name
  [ -f "$dir/$MANIFEST" ] || fail "no $MANIFEST in $dir"
  [ ! -e "$dir/$FROZEN" ] || fail "$dir holds a $FROZEN. Dev builds write $MANIFEST: $FROZEN stays AudioMosh Dev's"
  names=$(find "$dir" -maxdepth 1 -type f ! -name "$MANIFEST" -printf '%f\n' | sort)
  [ -n "$names" ] || fail "no release files in $dir"
  while read -r name; do
    [[ $name != AudioMosh_Dev_* ]] || fail "$name would replace a file of AudioMosh Dev's last build"
    echo "$name"
  done <<< "$names"
  echo "$MANIFEST"
}

# Reads the release's assets on stdin, "<id> <name>" per line, and prints those the last build
# left: everything but this build's files ($1, one name per line), its manifest and AudioMosh Dev's
# whole last build (latest.json and every AudioMosh_Dev_ file, signatures and dmg included).
stale_assets() { # stale_assets <names>
  local keep asset name
  keep=$(printf '%s\n' "$1" "$MANIFEST" "$FROZEN")
  while read -r asset name; do
    [[ $name == AudioMosh_Dev_* ]] && continue
    grep -qxF "$name" <<< "$keep" || echo "$asset $name"
  done
}

main() {
  local dir=$1 repo=$GITHUB_REPOSITORY version names frozen live id keep latest served
  [ "${GITHUB_REF:-}" = refs/heads/main ] || fail "only main publishes dev builds, not ${GITHUB_REF:-an unknown ref}"
  names=$(build_files "$dir")
  version=$(jq -re .version "$dir/$MANIFEST")
  newer "$version" "$FROZEN_MIN" || fail "this build, $version, is not newer than AudioMosh Dev's last build"

  # What AudioMosh Dev installs fetch. It must exist, serve a notice build and name only
  # AudioMosh_Dev_ files, which the cleanup below keeps.
  gh release download dev --repo "$repo" --pattern "$FROZEN" --output - | frozen_files "$repo" > /dev/null

  # A re-run of an older run must not put an older build back in front of testers. The same
  # version again is fine: that retries a publish that failed partway.
  live=$(gh release download dev --repo "$repo" --pattern "$MANIFEST" --output - 2>/dev/null | jq -r .version) || live=""
  if [ -n "$live" ] && newer "$live" "$version"; then
    fail "the dev channel already serves $live, newer than this run's $version. Run the newest build instead."
  fi

  # Move the dev tag to this commit.
  gh api -X PATCH "repos/$repo/git/refs/tags/dev" -f sha="$GITHUB_SHA" -F force=true > /dev/null

  local notes="AudioMosh $version, a dev build of $GITHUB_SHA on main. To get dev builds, turn on Get dev builds (from main) in AudioMosh's Settings, About, Updates. Dev builds may not join rooms of friends on stable. Each push to main replaces these files. The AudioMosh_Dev_ files are the last build of AudioMosh Dev, which tells its testers to move."
  id=$(gh api "repos/$repo/releases/tags/dev" --jq .id)
  gh api -X PATCH "repos/$repo/releases/$id" -F draft=false -F prerelease=true -f make_latest=false \
    -f name="AudioMosh dev builds" -f body="$notes" > /dev/null

  local files=()
  mapfile -t files < <(grep -vxF "$MANIFEST" <<< "$names" | sed "s|^|$dir/|")
  gh release upload dev "${files[@]}" --repo "$repo" --clobber
  gh release upload dev "$dir/$MANIFEST" --repo "$repo" --clobber

  gh api "repos/$repo/releases/$id/assets?per_page=100" --jq '.[] | "\(.id) \(.name)"' |
    stale_assets "$names" |
    while read -r asset name; do
      echo "removing $name from the last build"
      gh api -X DELETE "repos/$repo/releases/assets/$asset"
    done

  # Check what testers now get.
  [ "$(gh api "repos/$repo/releases/$id" --jq .prerelease)" = true ] || fail "the dev release is not a prerelease"
  latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name 2>/dev/null || true)
  [ "$latest" != dev ] || fail "the dev prerelease became the latest release. Mark the newest vX.Y.Z release as the latest."
  gh release download dev --repo "$repo" --pattern "$FROZEN" --output - | frozen_files "$repo" > /dev/null
  # GitHub's download redirect can lag, so a stale answer only warns: the upload itself succeeded.
  served=""
  for _ in $(seq 12); do
    served=$(curl -fsSL "https://github.com/$repo/releases/download/dev/$MANIFEST" | jq -r .version) || served=""
    [ "$served" = "$version" ] && break
    sleep 10
  done
  if [ "$served" = "$version" ]; then
    echo "AudioMosh $version is live on the dev channel. The latest release is ${latest:-none}."
  else
    echo "::warning::releases/download/dev/$MANIFEST still serves ${served:-nothing}, not $version. It should catch up within minutes."
  fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
