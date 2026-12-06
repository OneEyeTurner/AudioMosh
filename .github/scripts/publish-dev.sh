#!/usr/bin/env bash
# Points the rolling `dev` prerelease at this build. AudioMosh Dev fetches
# https://github.com/<repo>/releases/download/dev/latest.json. The order keeps that manifest
# pointing at files that exist: this build's files go up first, then its latest.json, and only
# then do the last build's files go.
# A prerelease is never the repo's latest release, so AudioMosh itself never sees a dev build.
# Needs gh with GH_TOKEN, and GITHUB_REPOSITORY, GITHUB_SHA and GITHUB_REF from Actions.
# Usage: publish-dev.sh <folder>
set -euo pipefail
shopt -s inherit_errexit

dir=$1
repo=$GITHUB_REPOSITORY

fail() {
  echo "::error::$1" >&2
  exit 1
}

[ "${GITHUB_REF:-}" = refs/heads/main ] || fail "only main publishes AudioMosh Dev, not ${GITHUB_REF:-an unknown ref}"
[ -f "$dir/latest.json" ] || fail "no latest.json in $dir"
version=$(jq -re .version "$dir/latest.json")
mapfile -t files < <(find "$dir" -maxdepth 1 -type f ! -name latest.json | sort)
[ "${#files[@]}" -gt 0 ] || fail "no release files in $dir"

# A re-run of an older run must not put an older build back in front of new testers. The same
# version again is fine: that retries a publish that failed partway.
live=$(curl -fsSL "https://github.com/$repo/releases/download/dev/latest.json" | jq -r .version) || live=""
if [ -n "$live" ] && [ "$live" != "$version" ] &&
  [ "$(printf '%s\n' "$live" "$version" | sort -V | tail -n 1)" = "$live" ]; then
  fail "the dev channel already serves $live, newer than this run's $version. Run the newest build instead."
fi

# Move the dev tag to this commit, or create it the first time.
if gh api "repos/$repo/git/ref/tags/dev" > /dev/null 2>&1; then
  gh api -X PATCH "repos/$repo/git/refs/tags/dev" -f sha="$GITHUB_SHA" -F force=true > /dev/null
else
  gh api -X POST "repos/$repo/git/refs" -f ref=refs/tags/dev -f sha="$GITHUB_SHA" > /dev/null
fi

notes="AudioMosh Dev $version, built from $GITHUB_SHA on main. Testers install AudioMosh Dev from this page. It installs beside AudioMosh, updates itself from here, and only joins rooms with other dev builds. Each push to main replaces these files."
if id=$(gh api "repos/$repo/releases/tags/dev" --jq .id 2>/dev/null); then
  gh api -X PATCH "repos/$repo/releases/$id" -F draft=false -F prerelease=true -f make_latest=false \
    -f name="AudioMosh Dev" -f body="$notes" > /dev/null
else
  id=$(gh api -X POST "repos/$repo/releases" -f tag_name=dev -f name="AudioMosh Dev" -F prerelease=true \
    -f make_latest=false -f body="$notes" --jq .id)
fi

gh release upload dev "${files[@]}" --repo "$repo" --clobber
gh release upload dev "$dir/latest.json" --repo "$repo" --clobber

keep=$(printf '%s\n' "${files[@]##*/}" latest.json)
gh api "repos/$repo/releases/$id/assets?per_page=100" --jq '.[] | "\(.id) \(.name)"' |
  while read -r asset name; do
    if ! grep -qxF "$name" <<< "$keep"; then
      echo "removing $name from the last build"
      gh api -X DELETE "repos/$repo/releases/assets/$asset"
    fi
  done

# Check what testers and friends now get.
[ "$(gh api "repos/$repo/releases/$id" --jq .prerelease)" = true ] || fail "the dev release is not a prerelease"
latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name 2>/dev/null || true)
[ "$latest" != dev ] || fail "the dev prerelease became the latest release. Mark the newest vX.Y.Z release as the latest."
# GitHub's download redirect can lag, so a stale answer only warns: the upload itself succeeded.
served=""
for _ in $(seq 12); do
  served=$(curl -fsSL "https://github.com/$repo/releases/download/dev/latest.json" | jq -r .version) || served=""
  [ "$served" = "$version" ] && break
  sleep 10
done
if [ "$served" = "$version" ]; then
  echo "AudioMosh Dev $version is live. The latest release is ${latest:-none}."
else
  echo "::warning::releases/download/dev/latest.json still serves ${served:-nothing}, not $version. It should catch up within minutes."
fi
