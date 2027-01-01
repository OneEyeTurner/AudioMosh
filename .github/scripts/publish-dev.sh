#!/usr/bin/env bash
# Puts a dev build, or one half of it, on the rolling `dev` prerelease. AudioMosh with Get dev
# builds on fetches its platform's manifest from https://github.com/<repo>/releases/download/dev/,
# and update.json there when that is missing.
#
# A dev build comes in two halves, so a macOS runner that never arrives holds nothing up: Linux and
# Windows, which move the channel to a new version, and the Mac build, which comes when it can.
#
# Each platform has a manifest of its own, update-<platform>.json (update-darwin-aarch64.json),
# which the app reads first. It moves when that platform's build arrives and never waits on
# another: a Mac whose build is not here yet reads its last build's manifest and is up to date.
#
# update.json is for the builds installed before those manifests existed, which read only it. It
# has one version for every platform, and an app refuses a file signed for another version, so it
# names a platform only when that platform's file is of its version. Without the Mac build it has
# no darwin entry: such an older Mac build's check fails, finds no update, and it stays as it is
# until a Mac build joins update.json's version. A Mac build older than that version goes into
# its own manifest only. The release notes say which build the Mac files are from.
#
# The order keeps the manifest pointing at files that exist: new files go up first, then
# update.json, and only then do the older files of the same platforms go.
# The release also keeps AudioMosh Dev's last build: latest.json and the AudioMosh_Dev_ files it
# names. An AudioMosh Dev install older than that build fetches dev/latest.json and takes it; that
# build shows the move notice and loads no updater. Nothing here writes latest.json, so an
# AudioMosh Dev install never gets an AudioMosh build (ARCHITECTURE.md, Channels).
# A prerelease is never the repo's latest release, so the stable channel never sees a dev build.
# Needs gh with GH_TOKEN, and GITHUB_REPOSITORY, GITHUB_SHA and GITHUB_REF from Actions.
# Usage: publish-dev.sh <folder>... Each folder is the signed and verified artifact of one
# bundle.yml call of the same run. Sourced, it only defines its functions, for test-channels.sh.
set -euo pipefail
shopt -s inherit_errexit

MANIFEST=update.json
FROZEN=latest.json
# The platforms a new dev version must bring. The Mac build may join later.
CORE="windows-x86_64 linux-x86_64"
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

# The updater platform a release file belongs to, by its name. Nothing for any other file.
platform_of() { # platform_of <file name>
  case ${1%.sig} in
    *_x64-setup.exe) echo windows-x86_64 ;;
    *_amd64.AppImage) echo linux-x86_64 ;;
    *_aarch64.app.tar.gz | *_aarch64.dmg) echo darwin-aarch64 ;;
  esac
}

# Checks one folder of this build and prints its manifest on one line. The manifest must name
# only files of the folder, each the right kind for its platform, of the manifest's version and
# beside the signature the manifest carries. The folder may hold no file of any other platform or
# version, so everything uploaded is something bundle.yml's sign job verified.
build_manifest() { # build_manifest <owner/repo> <folder>
  local repo=$1 dir=$2 json version entries key url signature name
  [ -f "$dir/$MANIFEST" ] || fail "no $MANIFEST in $dir"
  [ ! -e "$dir/$FROZEN" ] || fail "$dir holds a $FROZEN. Dev builds write $MANIFEST: $FROZEN stays AudioMosh Dev's"
  json=$(jq -ce '{version, notes, pub_date, platforms}' "$dir/$MANIFEST") || fail "$dir/$MANIFEST is not a manifest"
  version=$(jq -re '.version | strings' <<< "$json") || fail "$dir/$MANIFEST has no version"
  [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+-dev\.[0-9]+$ ]] || fail "$dir/$MANIFEST announces $version, not a dev version"
  entries=$(jq -re '.platforms | to_entries | .[] | [.key, .value.url, .value.signature] | @tsv' <<< "$json") ||
    fail "$dir/$MANIFEST names no platform"
  while IFS=$'\t' read -r key url signature; do
    name=${url#"https://github.com/$repo/releases/download/dev/"}
    if [ "$name" = "$url" ] || [[ ! $name =~ ^AudioMosh_[A-Za-z0-9._-]+$ ]]; then
      fail "$MANIFEST points at $url, not an AudioMosh_ file of the dev release"
    fi
    [ "$(platform_of "$name")" = "$key" ] || fail "$MANIFEST gives $key the file $name"
    [ -f "$dir/$name" ] && [ -f "$dir/$name.sig" ] || fail "$dir lacks $name or its .sig, which $MANIFEST names"
    [ "$(tr -d '[:space:]' < "$dir/$name.sig")" = "$signature" ] || fail "$MANIFEST carries another signature than $name.sig"
  done <<< "$entries"
  while read -r name; do
    [[ $name != AudioMosh_Dev_* ]] || fail "$name would replace a file of AudioMosh Dev's last build"
    key=$(platform_of "$name")
    [ -n "$key" ] && jq -e --arg key "$key" '.platforms | has($key)' <<< "$json" > /dev/null ||
      fail "$name is of a platform that $dir/$MANIFEST does not name"
    [[ $name == *"_${version}_"* ]] || fail "$name is not a file of $version"
  done < <(find "$dir" -maxdepth 1 -type f ! -name "$MANIFEST" -printf '%f\n' | sort)
  echo "$json"
}

# What update.json becomes, on one line, from what the channel serves ($1, empty when nothing) and
# this build ($2). A newer build replaces the manifest and must bring Windows and Linux, so a Mac
# build never moves the channel alone. A build of the served version joins it: that is the Mac
# build arriving late, or a publish tried again. Prints nothing for a Mac build older than the
# served version, which has nothing to join. Fails for any other older build.
next_manifest() { # next_manifest <live json> <build json>
  local live=$1 build=$2 served version key
  version=$(jq -r .version <<< "$build")
  served=""
  [ -z "$live" ] || served=$(jq -r '.version // ""' <<< "$live")
  if [ -z "$served" ] || newer "$version" "$served"; then
    for key in $CORE; do
      jq -e --arg key "$key" '.platforms | has($key)' <<< "$build" > /dev/null ||
        fail "this build, $version, has no $key file. A new dev version needs Windows and Linux; only the Mac build may come later."
    done
    echo "$build"
  elif [ "$version" = "$served" ]; then
    jq -c --argjson build "$build" '.platforms += $build.platforms' <<< "$live"
  elif [ "$(jq -c '.platforms | keys' <<< "$build")" = '["darwin-aarch64"]' ]; then
    return 0
  else
    fail "the dev channel already serves $served, newer than this run's $version. Run the newest build instead."
  fi
}

# This build's files of the platforms in $1, a JSON list, one path per line.
files_of() { # files_of <platforms> <folder>...
  local keys=$1 dir name
  shift
  for dir in "$@"; do
    while read -r name; do
      jq -e --arg key "$(platform_of "$name")" 'index($key)' <<< "$keys" > /dev/null && echo "$dir/$name"
    done < <(find "$dir" -maxdepth 1 -type f ! -name "$MANIFEST" -printf '%f\n' | sort)
  done
  return 0
}

# Reads the release's assets on stdin, "<id> <name>" per line, and prints those to delete: older
# files of the platforms this build brings ($2, its manifest). It keeps this build's files ($1,
# one name per line), every manifest, the files of a platform this build lacks, which are the last
# Mac build's until a newer one comes, and AudioMosh Dev's whole last build (latest.json and
# every AudioMosh_Dev_ file, signatures and dmg included).
stale_assets() { # stale_assets <names> <build json>
  local keep build=$2 asset name key
  keep=$(printf '%s\n' "$1" "$MANIFEST" "$FROZEN")
  while read -r asset name; do
    [[ $name == AudioMosh_Dev_* || $name =~ ^update-[a-z0-9_-]+\.json$ ]] && continue
    grep -qxF "$name" <<< "$keep" && continue
    key=$(platform_of "$name")
    if [ -n "$key" ] && ! jq -e --arg key "$key" '.platforms | has($key)' <<< "$build" > /dev/null; then
      continue
    fi
    echo "$asset $name"
  done
}

# The release's notes. They say which build each platform's files are from: all from the served
# version, or the Mac files from an older build, or no Mac files at all.
notes() { # notes <manifest json> <asset names> <sha>
  local version mac text
  version=$(jq -r .version <<< "$1")
  text="AudioMosh $version, a dev build of $3 on main. To get dev builds, turn on Get dev builds (from main) in AudioMosh's Settings, About, Updates. Dev builds may not join rooms of friends on stable. Each push to main replaces these files."
  if jq -e '.platforms | has("darwin-aarch64")' <<< "$1" > /dev/null; then
    text+=" The Windows, Linux and Mac files are all $version."
  else
    mac=$(sed -n '/^AudioMosh_Dev_/d; s/^AudioMosh_\(.*\)_aarch64\.app\.tar\.gz$/\1/p' <<< "$2" | sort -V | tail -n 1)
    text+=" The Windows and Linux files are $version."
    if [ -n "$mac" ]; then
      text+=" The Mac files are from an older build, $mac: the Mac build of $version is not here yet. AudioMosh on a Mac gets $mac until then."
    else
      text+=" There is no Mac build yet."
    fi
  fi
  echo "$text The AudioMosh_Dev_ files are the last build of AudioMosh Dev, which tells its testers to move."
}

release_assets() { # release_assets <owner/repo> <release id>: "<id> <name>" per line
  gh api "repos/$1/releases/$2/assets?per_page=100" --jq '.[] | "\(.id) \(.name)"'
}

main() {
  local repo=$GITHUB_REPOSITORY dir json build="" version live next id assets names name latest served work floor
  [ "${GITHUB_REF:-}" = refs/heads/main ] || fail "only main publishes dev builds, not ${GITHUB_REF:-an unknown ref}"
  [ $# -gt 0 ] || fail "no build folder"
  for dir in "$@"; do
    json=$(build_manifest "$repo" "$dir")
    if [ -z "$build" ]; then
      build=$json
    else
      [ "$(jq -r .version <<< "$json")" = "$(jq -r .version <<< "$build")" ] || fail "the folders hold builds of different versions"
      build=$(jq -c --argjson more "$json" '.platforms += $more.platforms' <<< "$build")
    fi
  done
  version=$(jq -r .version <<< "$build")
  newer "$version" "$FROZEN_MIN" || fail "this build, $version, is not newer than AudioMosh Dev's last build"

  # What AudioMosh Dev installs fetch. It must exist, serve a notice build and name only
  # AudioMosh_Dev_ files, which the cleanup below keeps.
  gh release download dev --repo "$repo" --pattern "$FROZEN" --output - | frozen_files "$repo" > /dev/null

  # A re-run of an older run must not put an older build back in front of testers. The same
  # version again is fine: that joins the Mac build, or retries a publish that failed partway.
  # A manifest that is there but cannot be read stops the publish: taking it for none would let
  # an old run through. With none at all, the newest Windows file on the release is the floor.
  id=$(gh api "repos/$repo/releases/tags/dev" --jq .id)
  assets=$(release_assets "$repo" "$id")
  live=""
  if cut -d' ' -f2- <<< "$assets" | grep -qxF "$MANIFEST"; then
    live=$(gh release download dev --repo "$repo" --pattern "$MANIFEST" --output - | jq -ce 'select(.version)') ||
      fail "the dev release has a $MANIFEST that cannot be read. Run this job again."
  else
    floor=$(cut -d' ' -f2- <<< "$assets" | sed -n '/^AudioMosh_Dev_/d; s/^AudioMosh_\(.*\)_x64-setup\.exe$/\1/p' | sort -V | tail -n 1)
    if [ -n "$floor" ] && newer "$floor" "$version"; then
      fail "the dev release has no $MANIFEST, and holds files of $floor, newer than this run's $version. Run the newest build instead."
    fi
  fi
  # Empty for a Mac build older than update.json's version, which then stays as it is.
  next=$(next_manifest "$live" "$build")

  # What each platform of this build needs: its files, unless a manifest serves them already,
  # and its own manifest, unless that says the same. A platform whose own manifest is newer than
  # this build is left out.
  local key own wanted none='{}' bring='{}' upload='[]' write='[]'
  for key in $(jq -r '.platforms | keys[]' <<< "$build"); do
    wanted=$(jq -c --arg key "$key" '{version, notes, pub_date, platforms: {($key): .platforms[$key]}}' <<< "$build")
    own=""
    if cut -d' ' -f2- <<< "$assets" | grep -qxF "update-$key.json"; then
      own=$(gh release download dev --repo "$repo" --pattern "update-$key.json" --output - | jq -ce 'select(.version)') ||
        fail "the dev release has an update-$key.json that cannot be read. Run this job again. If it fails again, delete that file from the dev release by hand and run the newest dev build's publish jobs."
    fi
    # update.json counts too: where it names this platform at a newer version, the cleanup
    # below must not take that file away.
    served=$(jq -r --arg key "$key" 'select(.platforms[$key]) | .version' <<< "${live:-$none}")
    [ -z "$own" ] || served=$(printf '%s\n' "$served" "$(jq -r .version <<< "$own")" | sort -V | tail -n 1)
    if [ -n "$served" ] && newer "$served" "$version"; then
      echo "::notice::$key already has $served, newer than this build, $version, so its files are left out."
      continue
    fi
    bring=$(jq -c --argjson wanted "$wanted" '. + $wanted.platforms' <<< "$bring")
    if [ -n "$own" ] && [ "$(jq -cS '{version, platforms}' <<< "$own")" = "$(jq -cS '{version, platforms}' <<< "$wanted")" ]; then
      continue
    fi
    write=$(jq -c --arg key "$key" '. + [$key]' <<< "$write")
    # A file that update.json points at already stays as it is: only a second attempt of the
    # whole run, which builds the version again with new signatures, replaces served files.
    if [ -z "$live" ] || ! jq -e --arg key "$key" --argjson wanted "$wanted" \
      '.version == $wanted.version and .platforms[$key] == $wanted.platforms[$key]' <<< "$live" > /dev/null; then
      upload=$(jq -c --arg key "$key" '. + [$key]' <<< "$upload")
    fi
  done
  if [ "$bring" = '{}' ]; then
    echo "::notice::Every platform of this build, $version, already has a newer one. Nothing to publish."
    return 0
  fi

  local files=()
  mapfile -t files < <(files_of "$upload" "$@")
  if [ "${#files[@]}" -gt 0 ]; then
    # The dev tag names the commit of the newest files.
    [ -z "$next" ] || gh api -X PATCH "repos/$repo/git/refs/tags/dev" -f sha="$GITHUB_SHA" -F force=true > /dev/null
    gh release upload dev "${files[@]}" --repo "$repo" --clobber
  fi

  # A manifest goes up only when every file it names is on the release.
  assets=$(release_assets "$repo" "$id")
  while read -r name; do
    cut -d' ' -f2- <<< "$assets" | grep -qxF "$name" || fail "a manifest would name $name, which is not on the dev release"
  done < <(jq -r --argjson bring "$bring" '(.platforms // {}) + $bring | .[].url | sub(".*/"; "")' <<< "${next:-$none}")
  # An upload replaces the asset, and for that moment no check finds it. So a manifest goes up
  # only when it changes: the Mac build joining a publish that already took it writes nothing.
  work=$(mktemp -d)
  for key in $(jq -r '.[]' <<< "$write"); do
    jq --arg key "$key" '{version, notes, pub_date, platforms: {($key): .platforms[$key]}}' <<< "$build" > "$work/update-$key.json"
    gh release upload dev "$work/update-$key.json" --repo "$repo" --clobber
  done
  if [ -n "$next" ] && { [ -z "$live" ] || [ "$(jq -cS . <<< "$next")" != "$(jq -cS . <<< "$live")" ]; }; then
    jq . <<< "$next" > "$work/$MANIFEST"
    gh release upload dev "$work/$MANIFEST" --repo "$repo" --clobber
  fi
  rm -rf "$work"
  next=${next:-$live}

  names=$(files_of "$(jq -c keys <<< "$bring")" "$@" | sed 's|.*/||')
  stale_assets "$names" "$(jq -c '{platforms: .}' <<< "$bring")" <<< "$assets" |
    while read -r asset name; do
      echo "removing $name from an older build"
      gh api -X DELETE "repos/$repo/releases/assets/$asset"
    done

  assets=$(release_assets "$repo" "$id")
  gh api -X PATCH "repos/$repo/releases/$id" -F draft=false -F prerelease=true -f make_latest=false \
    -f name="AudioMosh dev builds" -f body="$(notes "$next" "$(cut -d' ' -f2- <<< "$assets")" "$GITHUB_SHA")" > /dev/null

  # Check what testers now get.
  [ "$(gh api "repos/$repo/releases/$id" --jq .prerelease)" = true ] || fail "the dev release is not a prerelease"
  latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name 2>/dev/null || true)
  [ "$latest" != dev ] || fail "the dev prerelease became the latest release. Mark the newest vX.Y.Z release as the latest."
  gh release download dev --repo "$repo" --pattern "$FROZEN" --output - | frozen_files "$repo" > /dev/null
  # GitHub's download redirect can lag, so a stale answer only warns: the upload itself succeeded.
  # Each platform this publish brought is read from its own manifest, as the app reads it.
  for key in $(jq -r 'keys[]' <<< "$bring"); do
    served=""
    for _ in $(seq 12); do
      served=$(curl -fsSL "https://github.com/$repo/releases/download/dev/update-$key.json" | jq -c --arg key "$key" '.platforms[$key]') || served=""
      [ "$served" = "$(jq -c --arg key "$key" '.[$key]' <<< "$bring")" ] && break
      sleep "${SERVED_WAIT:-10}"
    done
    if [ "$served" = "$(jq -c --arg key "$key" '.[$key]' <<< "$bring")" ]; then
      echo "AudioMosh $version is live on the dev channel for $key."
    else
      echo "::warning::releases/download/dev/update-$key.json does not serve this build yet. It should catch up within minutes."
    fi
  done
  echo "$MANIFEST serves $(jq -r '"\(.version) for \(.platforms | keys | join(", "))"' <<< "$next"). The latest release is ${latest:-none}."
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
