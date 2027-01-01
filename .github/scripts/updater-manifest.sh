#!/usr/bin/env bash
# Verifies each updater file in a release folder against the public key in tauri.conf.json, then
# writes the channel's manifest beside them, with download URLs under the release tag: latest.json
# for a release, which the stable channel fetches from releases/latest/download/latest.json, or
# update.json for a dev build, which Get dev builds fetches from releases/download/dev/update.json.
# The app picks its platform's URL and installs the download only if its signature checks out
# against the same key.
# PLATFORMS lists the platforms the folder must hold, of windows, linux and macos: all three by
# default. Each needs its updater file, and the folder may hold no other updater file, so nothing
# unverified leaves with the rest. update.json names those platforms, and publish-dev.sh joins the
# halves of a dev build. latest.json must name all three, so a partial run verifies and writes none.
# Needs jq and minisign.
# Usage: updater-manifest.sh <folder> <owner/repo> <version> <tag> <latest.json|update.json>
set -euo pipefail
shopt -s inherit_errexit

dir=$1
repo=$2
version=$3
tag=$4
manifest=${5:-}
conf=${CONF:-app/src-tauri/tauri.conf.json}
case $manifest in
  latest.json | update.json) ;;
  *)
    echo "::error::the manifest must be latest.json or update.json, not '$manifest'" >&2
    exit 1
    ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
jq -re '.plugins.updater.pubkey' "$conf" | base64 -d > "$work/updater.pub"

fail() {
  echo "::error::$1" >&2
  exit 1
}

# The one file in the folder that matches a pattern.
one() {
  local matches=("$dir"/$1)
  [ "${#matches[@]}" = 1 ] && [ -f "${matches[0]}" ] || fail "expected one $1 in $dir, found: ${matches[*]}"
  printf '%s' "${matches[0]}"
}

# Checks a file's signature and that the signature names this version. Apps set
# requireSignedVersion, so they refuse a file signed for any other version.
verify() {
  local file=$1 name comment field signed=""
  name=$(basename "$file")
  [[ $name =~ ^[A-Za-z0-9._-]+$ ]] || fail "$name would need escaping in its download URL"
  [ -f "$file.sig" ] || fail "$name has no .sig, so nothing signed it"
  base64 -d < "$file.sig" > "$work/$name.minisig"
  comment=$(minisign -V -Q -p "$work/updater.pub" -m "$file" -x "$work/$name.minisig") ||
    fail "$name does not verify against plugins.updater.pubkey: another key signed it, or it changed after signing"
  IFS=$'\t' read -ra fields <<< "$comment"
  for field in "${fields[@]}"; do
    [ "$field" = "version:$version" ] && signed=yes
  done
  [ -n "$signed" ] || fail "$name is signed without version:$version in its trusted comment ($comment)"
  echo "verified $name ($comment)" >&2
}

entry() {
  verify "$1"
  jq -n --arg url "https://github.com/$repo/releases/download/$tag/$(basename "$1")" \
    --arg signature "$(tr -d '[:space:]' < "$1.sig")" '{signature: $signature, url: $url}'
}

declare -A key=([windows]=windows-x86_64 [linux]=linux-x86_64 [macos]=darwin-aarch64)
declare -A pattern=(
  [windows]="*_${version}_x64-setup.exe" [linux]="*_${version}_amd64.AppImage" [macos]="*_${version}_aarch64.app.tar.gz"
)
read -ra platforms <<< "${PLATFORMS:-windows linux macos}"
[ "${#platforms[@]}" -gt 0 ] || fail "PLATFORMS names no platform"

# Each step is its own assignment, so the first failed check stops the script.
entries='{}'
verified=()
for platform in "${platforms[@]}"; do
  [ -n "${key[$platform]:-}" ] || fail "PLATFORMS names '$platform', not windows, linux or macos"
  file=$(one "${pattern[$platform]}")
  made=$(entry "$file")
  entries=$(jq -c --arg key "${key[$platform]}" --argjson entry "$made" '. + {($key): $entry}' <<< "$entries")
  verified+=("$file")
done

shopt -s nullglob
for file in "$dir"/*.AppImage "$dir"/*-setup.exe "$dir"/*.app.tar.gz; do
  [[ " ${verified[*]} " == *" $file "* ]] || fail "$(basename "$file") is an updater file this run did not verify (PLATFORMS: ${platforms[*]})"
done

if [ "$manifest" = latest.json ] && [ "${#platforms[@]}" -lt 3 ]; then
  echo "latest.json must name all three platforms, so a partial run writes none." >&2
  exit 0
fi

jq -n \
  --arg version "$version" \
  --arg notes "https://github.com/$repo/releases/tag/$tag" \
  --arg date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --argjson platforms "$entries" \
  '{version: $version, notes: $notes, pub_date: $date, platforms: $platforms}' \
  > "$dir/$manifest"
cat "$dir/$manifest"
