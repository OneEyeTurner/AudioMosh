#!/usr/bin/env bash
# Tests the release scripts' channel rules without GitHub: the version, tag and manifest of each
# channel, what each build set builds, the manifest names updater-manifest.sh accepts, and
# publish-dev.sh's checks that keep AudioMosh Dev's frozen latest.json and its files. CI runs it. Usage: test-channels.sh
set -euo pipefail
shopt -s inherit_errexit

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

pass() { echo "ok   $1"; }
bad() {
  echo "FAIL $1" >&2
  failures=$((failures + 1))
}
# expect_out <name> <expected stdout> <command...>: the command succeeds and prints exactly that.
expect_out() {
  local name=$1 want=$2 got
  shift 2
  if got=$("$@" 2> /dev/null) && [ "$got" = "$want" ]; then pass "$name"; else bad "$name: got '${got:-}'"; fi
}
# expect_fail <name> <command...>: the command fails.
expect_fail() {
  local name=$1
  shift
  if "$@" > /dev/null 2>&1; then bad "$name: it succeeded"; else pass "$name"; fi
}

# channel-version.sh reads the workspace version from ./Cargo.toml.
cargo() { printf '[workspace]\n\n[workspace.package]\nversion = "%s"\n' "$1" > "$work/Cargo.toml"; }
version() { (cd "$work" && env -u GITHUB_REF_TYPE -u GITHUB_REF_NAME "$@" "$here/channel-version.sh"); }

cargo 0.3.0
expect_out "stable builds the workspace version, tag vX.Y.Z and latest.json" \
  $'version=0.3.0\ntag=v0.3.0\nmanifest=latest.json' version CHANNEL=prod
expect_out "a matching tag builds" \
  $'version=0.3.0\ntag=v0.3.0\nmanifest=latest.json' version CHANNEL=prod GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.3.0
expect_fail "a tag that does not match the workspace version stops" version CHANNEL=prod GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.2.9
expect_out "dev builds X.Y.(Z+1)-dev.N, tag dev and update.json" \
  $'version=0.3.1-dev.42\ntag=dev\nmanifest=update.json' version CHANNEL=dev RUN_NUMBER=42
expect_fail "dev needs the run number" version CHANNEL=dev
expect_fail "dev refuses a run number that is not a number" version CHANNEL=dev RUN_NUMBER=4x
expect_fail "an unknown channel stops" version CHANNEL=nightly RUN_NUMBER=1
cargo 0.3.0-rc.1
expect_fail "dev needs a plain X.Y.Z workspace version" version CHANNEL=dev RUN_NUMBER=42
expect_out "stable builds a release candidate as it is" \
  $'version=0.3.0-rc.1\ntag=v0.3.0-rc.1\nmanifest=latest.json' version CHANNEL=prod

# build-set.sh: what one bundle.yml call builds.
set_of() { env "$1" "$here/build-set.sh" "$2"; }
expect_out "a release builds every platform into AudioMosh-prod" \
  $'runners=["ubuntu-24.04","macos-latest","windows-latest"]\nplatforms=windows linux macos\nartifact=AudioMosh-prod' set_of CHANNEL=prod all
expect_out "a dev build's first half is Linux and Windows" \
  $'runners=["ubuntu-24.04","windows-latest"]\nplatforms=windows linux\nartifact=AudioMosh-dev-linux-windows' set_of CHANNEL=dev linux-windows
expect_out "a dev build's Mac half is its own artifact" \
  $'runners=["macos-latest"]\nplatforms=macos\nartifact=AudioMosh-dev-macos-latest' set_of CHANNEL=dev macos-latest
expect_fail "an unknown build set stops" set_of CHANNEL=dev macos
expect_fail "a build set needs a channel" set_of CHANNEL= all

# updater-manifest.sh writes only the two manifests the apps read.
expect_fail "the manifest writer refuses another manifest name" \
  "$here/updater-manifest.sh" "$work" o/r 0.3.0 v0.3.0 nightly.json
expect_fail "the manifest writer needs the manifest name" "$here/updater-manifest.sh" "$work" o/r 0.3.0 v0.3.0

# publish-dev.sh's checks. Each runs in a subshell, because a failed check exits.
pub() { (FROZEN_MIN=0.3.1-dev.50 && source "$here/publish-dev.sh" && "$@"); }
frozen() { # frozen <version> <file prefix> <repo in the URLs>
  jq -n --arg v "$1" --arg p "$2" --arg r "$3" '{version: $v, platforms: {
    "windows-x86_64": {url: "https://github.com/\($r)/releases/download/dev/\($p)_\($v)_x64-setup.exe", signature: "s"},
    "linux-x86_64": {url: "https://github.com/\($r)/releases/download/dev/\($p)_\($v)_amd64.AppImage", signature: "s"},
    "darwin-aarch64": {url: "https://github.com/\($r)/releases/download/dev/\($p)_\($v)_aarch64.app.tar.gz", signature: "s"}}}'
}
frozen_files() { local json=$1; shift; pub frozen_files "$@" <<< "$json"; }

if pub newer 0.3.1-dev.10 0.3.1-dev.9; then pass "dev.10 is newer than dev.9"; else bad "dev.10 is newer than dev.9"; fi
if pub newer 0.3.2-dev.1 0.3.1-dev.99; then pass "a later patch is newer"; else bad "a later patch is newer"; fi
if pub newer 0.3.1-dev.9 0.3.1-dev.9; then bad "a version is not newer than itself"; else pass "a version is not newer than itself"; fi
if pub newer 0.3.1-dev.9 0.3.1-dev.10; then bad "dev.9 is not newer than dev.10"; else pass "dev.9 is not newer than dev.10"; fi

expect_out "the frozen manifest's AudioMosh Dev files are kept" \
  $'AudioMosh_Dev_0.3.1-dev.50_x64-setup.exe\nAudioMosh_Dev_0.3.1-dev.50_amd64.AppImage\nAudioMosh_Dev_0.3.1-dev.50_aarch64.app.tar.gz' \
  frozen_files "$(frozen 0.3.1-dev.50 AudioMosh_Dev o/r)" o/r
expect_out "a later AudioMosh Dev build may be the frozen one" \
  $'AudioMosh_Dev_0.3.1-dev.51_x64-setup.exe\nAudioMosh_Dev_0.3.1-dev.51_amd64.AppImage\nAudioMosh_Dev_0.3.1-dev.51_aarch64.app.tar.gz' \
  frozen_files "$(frozen 0.3.1-dev.51 AudioMosh_Dev o/r)" o/r
expect_fail "an AudioMosh Dev build without the move notice stops the publish" \
  frozen_files "$(frozen 0.3.1-dev.49 AudioMosh_Dev o/r)" o/r
expect_fail "a frozen manifest that points at AudioMosh's files stops the publish" \
  frozen_files "$(frozen 0.3.1-dev.50 AudioMosh o/r)" o/r
expect_fail "a frozen manifest that points at another repository stops the publish" \
  frozen_files "$(frozen 0.3.1-dev.50 AudioMosh_Dev x/y)" o/r
expect_fail "a frozen manifest without files stops the publish" frozen_files '{"version": "0.3.1-dev.50", "platforms": {}}' o/r
expect_fail "a missing frozen manifest stops the publish" frozen_files '' o/r

# A whole publish, with signed files and a stand-in for the release, is test-dev-publish.sh.
mkdir "$work/good"
expect_fail "only main publishes" env GITHUB_REF=refs/heads/other GITHUB_REPOSITORY=o/r "$here/publish-dev.sh" "$work/good"

if [ "$failures" -gt 0 ]; then
  echo "$failures check(s) failed" >&2
  exit 1
fi
echo "all channel checks pass"
