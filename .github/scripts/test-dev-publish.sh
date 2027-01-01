#!/usr/bin/env bash
# A dry run of a dev publish, with no GitHub and no release key. It makes a throwaway key, signs
# fake builds with sign-updates.sh, verifies them and writes their manifests with
# updater-manifest.sh, and runs publish-dev.sh against a folder that stands in for the `dev`
# release (test/fake-github). After each publish it asks what a tester on each platform gets, by
# the updater's own rules: one version for every platform, an entry for this platform, a file that
# exists and a signature that verifies and names that version.
# Needs jq, minisign and the Tauri CLI in app/node_modules. CI runs it. Usage: test-dev-publish.sh
set -euo pipefail
shopt -s inherit_errexit

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
tauri=${TAURI_CLI:-$here/../../app/node_modules/.bin/tauri}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

pass() { echo "ok   $1"; }
bad() {
  echo "FAIL $1" >&2
  failures=$((failures + 1))
}
expect() { # expect <name> <wanted> <got>
  if [ "$2" = "$3" ]; then pass "$1"; else bad "$1: wanted '$2', got '$3'"; fi
}

# A throwaway key, and a config that trusts it as tauri.conf.json trusts the release key.
"$tauri" signer generate --ci -w "$work/key" > /dev/null 2>&1
jq -n --arg pubkey "$(cat "$work/key.pub")" '{plugins: {updater: {pubkey: $pubkey}}}' > "$work/conf.json"
base64 -d < "$work/key.pub" > "$work/updater.pub"
export CONF=$work/conf.json TAURI_CLI=$tauri

# The release before any AudioMosh dev build: AudioMosh Dev's last build and its latest.json.
export FAKE_RELEASE=$work/release
frozen=0.3.1-dev.50
mkdir -p "$FAKE_RELEASE/assets"
for name in AudioMosh_Dev_${frozen}_x64-setup.exe AudioMosh_Dev_${frozen}_amd64.AppImage AudioMosh_Dev_${frozen}_aarch64.app.tar.gz; do
  echo "$name" > "$FAKE_RELEASE/assets/$name"
  echo "1 $name" >> "$FAKE_RELEASE/ids"
done
jq -n --arg v "$frozen" '{version: $v, platforms: {
  "windows-x86_64": {url: "https://github.com/o/r/releases/download/dev/AudioMosh_Dev_\($v)_x64-setup.exe", signature: "s"},
  "linux-x86_64": {url: "https://github.com/o/r/releases/download/dev/AudioMosh_Dev_\($v)_amd64.AppImage", signature: "s"},
  "darwin-aarch64": {url: "https://github.com/o/r/releases/download/dev/AudioMosh_Dev_\($v)_aarch64.app.tar.gz", signature: "s"}}}' \
  > "$FAKE_RELEASE/assets/latest.json"
echo "2 latest.json" >> "$FAKE_RELEASE/ids"

# files <folder> <version> <platform>...: the unsigned files a build job collects.
files() {
  local dir=$work/$1 version=$2 platform
  shift 2
  rm -rf "$dir" && mkdir "$dir"
  for platform in "$@"; do
    case $platform in
      windows) echo "windows $version" > "$dir/AudioMosh_${version}_x64-setup.exe" ;;
      linux) echo "linux $version" > "$dir/AudioMosh_${version}_amd64.AppImage" ;;
      macos)
        echo "mac $version" > "$dir/AudioMosh_${version}_aarch64.app.tar.gz"
        echo "dmg $version" > "$dir/AudioMosh_${version}_aarch64.dmg"
        ;;
    esac
  done
}
# sign <folder> <version> <platform>...: bundle.yml's sign job. Fails as that job would.
sign() {
  local dir=$work/$1 version=$2
  shift 2
  TAURI_SIGNING_PRIVATE_KEY=$(cat "$work/key") TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
    "$here/sign-updates.sh" "$dir" "$version" > /dev/null 2>&1 &&
    PLATFORMS="$*" "$here/updater-manifest.sh" "$dir" o/r "$version" dev update.json > /dev/null 2>&1
}
build() { # build <folder> <version> <platform>...
  files "$@"
  sign "$@"
}
# publish <folder>...: dev.yml's publish job on main. Prints what the script says.
publish() {
  local dirs=()
  for dir in "$@"; do dirs+=("$work/$dir"); done
  PATH=$here/test/fake-github:$PATH GITHUB_REPOSITORY=o/r GITHUB_REF=refs/heads/main GITHUB_SHA=commit-of-"$1" \
    SERVED_WAIT=0 FROZEN_MIN=$frozen "$here/publish-dev.sh" "${dirs[@]}" 2>&1
}
snapshot() { (cd "$FAKE_RELEASE" && sha256sum assets/* body tag 2> /dev/null | sha256sum); }
# published <name> <folder>...: the publish succeeds.
published() {
  local name=$1 out
  shift
  if out=$(publish "$@"); then pass "$name"; else bad "$name: $out"; fi
}
# refused <name> <folder>...: the publish fails and leaves the release as it was.
refused() {
  local name=$1 before out
  shift
  before=$(snapshot)
  if out=$(publish "$@"); then
    bad "$name: it published: $out"
  elif [ "$(snapshot)" != "$before" ]; then
    bad "$name: it failed, but changed the release"
  else
    pass "$name"
  fi
}

# What AudioMosh on the dev channel does at a check, for a platform and an installed version. It
# reads its platform's own manifest, and update.json where that is missing. With `old` it is a
# build from before the platforms had manifests of their own, which reads update.json only.
tester() { # tester <platform key> <installed version> [old]
  local key=$1 installed=$2 manifest=$FAKE_RELEASE/assets/update-$1.json version url signature name comment
  [ -f "$manifest" ] && [ "${3:-}" != old ] || manifest=$FAKE_RELEASE/assets/update.json
  [ -f "$manifest" ] || { echo "the check fails: no update.json"; return; }
  version=$(jq -r .version "$manifest")
  if [ "$version" = "$installed" ] || [ "$(printf '%s\n' "$version" "$installed" | sort -V | tail -n 1)" = "$installed" ]; then
    echo "stays on $installed: up to date"
    return
  fi
  url=$(jq -r --arg key "$key" '.platforms[$key].url // ""' "$manifest")
  [ -n "$url" ] || { echo "stays on $installed: the check fails, $version has no $key entry"; return; }
  signature=$(jq -r --arg key "$key" '.platforms[$key].signature' "$manifest")
  name=${url#https://github.com/o/r/releases/download/dev/}
  [ -f "$FAKE_RELEASE/assets/$name" ] || { echo "BROKEN: $version points at $name, which is missing"; return; }
  base64 -d <<< "$signature" > "$work/tester.minisig"
  comment=$(minisign -V -Q -p "$work/updater.pub" -m "$FAKE_RELEASE/assets/$name" -x "$work/tester.minisig" 2> /dev/null) ||
    { echo "BROKEN: the signature of $name does not verify"; return; }
  [[ $'\t'$comment$'\t' == *$'\t'"version:$version"$'\t'* ]] || { echo "BROKEN: $name is signed for another version than $version"; return; }
  echo "updates to $version"
}
testers() { # testers <name> <installed> <windows> <linux> <mac>: what each platform's tester gets
  expect "$1: Windows" "$3" "$(tester windows-x86_64 "$2")"
  expect "$1: Linux" "$4" "$(tester linux-x86_64 "$2")"
  expect "$1: Mac" "$5" "$(tester darwin-aarch64 "$2")"
}
old_mac() { expect "$1: a Mac build from before this change" "$3" "$(tester darwin-aarch64 "$2" old)"; }
assets() { (cd "$FAKE_RELEASE/assets" && ls | grep -v -e '^AudioMosh_Dev_' -e '^latest.json$' -e '^update-' | tr '\n' ' '); }
mac_note() { grep -o 'The Mac files are from an older build, [^:]*' "$FAKE_RELEASE/body" || echo none; }

# Build 51: every platform is ready when the publish starts.
build b51 0.3.1-dev.51 windows linux
build m51 0.3.1-dev.51 macos
published "a build with all three platforms publishes" b51 m51
testers "all three present" 0.3.1-dev.50 "updates to 0.3.1-dev.51" "updates to 0.3.1-dev.51" "updates to 0.3.1-dev.51"
old_mac "all three present" 0.3.1-dev.50 "updates to 0.3.1-dev.51"
expect "each platform has a manifest of its own" "update-darwin-aarch64.json update-linux-x86_64.json update-windows-x86_64.json" \
  "$(cd "$FAKE_RELEASE/assets" && echo update-*.json)"
expect "all three present: the notes name no older Mac build" none "$(mac_note)"
expect "the files go up before the manifest, and the tag names the commit" \
  "tag upload upload upload upload upload upload upload upload upload upload upload notes" \
  "$(awk '{print $1}' "$FAKE_RELEASE/log" | tr '\n' ' ' | sed 's/ $//')"
expect "the tag names the commit the files were built from" "commit-of-b51" "$(cat "$FAKE_RELEASE/tag")"
expect "the manifest goes up last" "upload update.json" "$(grep upload "$FAKE_RELEASE/log" | tail -n 1)"
log=$(wc -l < "$FAKE_RELEASE/log")
published "the Mac build publishing again changes nothing" m51
expect "publishing again uploads nothing, the manifest included" "notes" \
  "$(tail -n +$((log + 1)) "$FAKE_RELEASE/log" | tr '\n' ' ' | sed 's/ $//')"

# Build 52: the Mac build never got a runner.
build b52 0.3.1-dev.52 windows linux
published "Linux and Windows publish without the Mac build" b52
testers "Mac missing" 0.3.1-dev.51 "updates to 0.3.1-dev.52" "updates to 0.3.1-dev.52" "stays on 0.3.1-dev.51: up to date"
testers "Mac missing, two builds behind" 0.3.1-dev.50 "updates to 0.3.1-dev.52" "updates to 0.3.1-dev.52" "updates to 0.3.1-dev.51"
old_mac "Mac missing" 0.3.1-dev.51 "stays on 0.3.1-dev.51: the check fails, 0.3.1-dev.52 has no darwin-aarch64 entry"
expect "Mac missing: the manifest names Windows and Linux only" '["linux-x86_64","windows-x86_64"]' \
  "$(jq -c '.platforms | keys' "$FAKE_RELEASE/assets/update.json")"
expect "Mac missing: the last Mac build's files stay, the older Windows and Linux files go" \
  "AudioMosh_0.3.1-dev.51_aarch64.app.tar.gz AudioMosh_0.3.1-dev.51_aarch64.app.tar.gz.sig AudioMosh_0.3.1-dev.51_aarch64.dmg AudioMosh_0.3.1-dev.52_amd64.AppImage AudioMosh_0.3.1-dev.52_amd64.AppImage.sig AudioMosh_0.3.1-dev.52_x64-setup.exe AudioMosh_0.3.1-dev.52_x64-setup.exe.sig update.json " \
  "$(assets)"
expect "Mac missing: the notes say the Mac files are older" "The Mac files are from an older build, 0.3.1-dev.51" "$(mac_note)"

# Build 53 publishes while build 52's Mac build is still waiting. That Mac build then goes into
# the Mac's own manifest, and update.json stays as it is.
build b53 0.3.1-dev.53 windows linux
published "the next build publishes" b53
build m52 0.3.1-dev.52 macos
before=$(sha256sum < "$FAKE_RELEASE/assets/update.json")
log=$(wc -l < "$FAKE_RELEASE/log")
published "a Mac build older than update.json publishes for the Mac alone" m52
expect "a late Mac build leaves update.json as it is" "$before" "$(sha256sum < "$FAKE_RELEASE/assets/update.json")"
expect "a late Mac build replaces no Windows or Linux file" "" \
  "$(tail -n +$((log + 1)) "$FAKE_RELEASE/log" | grep -e setup.exe -e AppImage -e 'update.json' -e tag || true)"
testers "a late Mac build" 0.3.1-dev.51 "updates to 0.3.1-dev.53" "updates to 0.3.1-dev.53" "updates to 0.3.1-dev.52"
old_mac "a late Mac build" 0.3.1-dev.51 "stays on 0.3.1-dev.51: the check fails, 0.3.1-dev.53 has no darwin-aarch64 entry"
expect "a late Mac build: the notes say which build the Mac files are from" "The Mac files are from an older build, 0.3.1-dev.52" "$(mac_note)"

# Build 53's Mac build arrives late.
build m53 0.3.1-dev.53 macos
log=$(wc -l < "$FAKE_RELEASE/log")
published "the Mac build joins its version late" m53
testers "Mac arriving late" 0.3.1-dev.51 "updates to 0.3.1-dev.53" "updates to 0.3.1-dev.53" "updates to 0.3.1-dev.53"
expect "Mac arriving late: only Mac files go up, and the older Mac files go" \
  "tag upload upload upload upload upload delete delete delete notes" \
  "$(tail -n +$((log + 1)) "$FAKE_RELEASE/log" | awk '{print $1}' | tr '\n' ' ' | sed 's/ $//')"
expect "Mac arriving late: no Windows or Linux file is replaced" "" \
  "$(tail -n +$((log + 1)) "$FAKE_RELEASE/log" | grep -e setup.exe -e AppImage || true)"
expect "Mac arriving late: the notes name no older Mac build" none "$(mac_note)"
old_mac "Mac arriving late" 0.3.1-dev.51 "updates to 0.3.1-dev.53"
cp "$FAKE_RELEASE/ids" "$work/kept.ids"
mv "$FAKE_RELEASE/assets/update-darwin-aarch64.json" "$work/kept.json"
sed -i '/ update-darwin-aarch64.json$/d' "$FAKE_RELEASE/ids"
before=$(snapshot)
out=$(publish m52) || bad "a Mac build older than update.json's Mac entry stops the job: $out"
expect "with no manifest of its own, a Mac build older than update.json's Mac entry is left out" "$before" "$(snapshot)"
mv "$work/kept.json" "$FAKE_RELEASE/assets/update-darwin-aarch64.json"
cp "$work/kept.ids" "$FAKE_RELEASE/ids"
before=$(snapshot)
out=$(publish m52) || bad "a Mac build older than the Mac's own manifest stops the job: $out"
expect "a Mac build older than the Mac's own manifest is left out" "$before" "$(snapshot)"
expect "AudioMosh Dev's last build is still there" 4 "$(ls "$FAKE_RELEASE/assets" | grep -c -e '^AudioMosh_Dev_' -e '^latest.json$')"

# What must never publish.
build l54 0.3.1-dev.54 linux
refused "Windows missing: Linux alone does not publish" l54
build m54 0.3.1-dev.54 macos
refused "Windows missing: Linux and the Mac build do not publish" l54 m54
refused "the Mac build alone does not move the channel" m54
refused "an older Linux and Windows build does not replace a newer one" b52
refused "builds of two versions do not publish together" b53 m54
testers "after the refusals" 0.3.1-dev.53 "stays on 0.3.1-dev.53: up to date" "stays on 0.3.1-dev.53: up to date" "stays on 0.3.1-dev.53: up to date"

files u54 0.3.1-dev.54 windows linux
if PLATFORMS="windows linux" "$here/updater-manifest.sh" "$work/u54" o/r 0.3.1-dev.54 dev update.json > /dev/null 2>&1; then
  bad "unsigned files get a manifest"
else
  pass "unsigned files get no manifest"
fi
refused "a build without a manifest does not publish" u54

build w54 0.3.1-dev.54 windows linux
echo tampered >> "$work/w54/AudioMosh_0.3.1-dev.54_x64-setup.exe"
if PLATFORMS="windows linux" "$here/updater-manifest.sh" "$work/w54" o/r 0.3.1-dev.54 dev update.json > /dev/null 2>&1; then
  bad "a file changed after signing gets a manifest"
else
  pass "a file changed after signing gets no manifest"
fi

files v54 0.3.1-dev.54 windows linux
TAURI_SIGNING_PRIVATE_KEY=$(cat "$work/key") TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" "$here/sign-updates.sh" "$work/v54" 0.3.1-dev.53 > /dev/null 2>&1
if PLATFORMS="windows linux" "$here/updater-manifest.sh" "$work/v54" o/r 0.3.1-dev.54 dev update.json > /dev/null 2>&1; then
  bad "a file signed for another version gets a manifest"
else
  pass "a file signed for another version gets no manifest"
fi

"$tauri" signer generate --ci -w "$work/other" > /dev/null 2>&1
files k54 0.3.1-dev.54 windows linux
TAURI_SIGNING_PRIVATE_KEY=$(cat "$work/other") TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" "$here/sign-updates.sh" "$work/k54" 0.3.1-dev.54 > /dev/null 2>&1
if PLATFORMS="windows linux" "$here/updater-manifest.sh" "$work/k54" o/r 0.3.1-dev.54 dev update.json > /dev/null 2>&1; then
  bad "a file signed by another key gets a manifest"
else
  pass "a file signed by another key gets no manifest"
fi

files s54 0.3.1-dev.54 windows linux macos
if sign s54 0.3.1-dev.54 windows linux; then
  bad "a Mac file the run did not ask for gets through"
else
  pass "an updater file of a platform the run did not build stops the manifest"
fi
build p54 0.3.1-dev.54 windows linux
if PLATFORMS="windows linux" "$here/updater-manifest.sh" "$work/p54" o/r 0.3.1-dev.54 v0.3.1 latest.json > /dev/null 2>&1 && [ ! -e "$work/p54/latest.json" ]; then
  pass "a partial run writes no latest.json"
else
  bad "a partial run writes latest.json"
fi

# A folder someone changed after the sign job: each must stop the publish.
build t54 0.3.1-dev.54 windows linux
cp "$work/m53/AudioMosh_0.3.1-dev.53_aarch64.dmg" "$work/t54/"
refused "a file of a platform the manifest does not name does not publish" t54
build t54 0.3.1-dev.54 windows linux
jq '.platforms["windows-x86_64"].signature = "forged"' "$work/t54/update.json" > "$work/t54/new" && mv "$work/t54/new" "$work/t54/update.json"
refused "a manifest with another signature than the .sig file does not publish" t54
build t54 0.3.1-dev.54 windows linux
jq '.platforms["darwin-aarch64"] = .platforms["linux-x86_64"]' "$work/t54/update.json" > "$work/t54/new" && mv "$work/t54/new" "$work/t54/update.json"
refused "a manifest that gives the Mac a Linux file does not publish" t54
build t54 0.3.1-dev.54 windows linux
jq '.platforms["linux-x86_64"].url = "https://example.com/AudioMosh_0.3.1-dev.54_amd64.AppImage"' "$work/t54/update.json" > "$work/t54/new" && mv "$work/t54/new" "$work/t54/update.json"
refused "a manifest that points outside the dev release does not publish" t54
build t54 0.3.1-dev.54 windows linux
rm "$work/t54/AudioMosh_0.3.1-dev.54_x64-setup.exe.sig"
refused "a file without its signature does not publish" t54
build t54 0.3.1-dev.54 windows linux
echo x > "$work/t54/latest.json"
refused "a dev build never publishes latest.json" t54
build t54 0.3.1-dev.54 windows linux
echo x > "$work/t54/AudioMosh_Dev_0.3.1-dev.54_x64-setup.exe"
refused "a dev build never replaces an AudioMosh Dev file" t54

# A Mac build whose Windows and Linux files someone deleted by hand has nothing whole to join.
build b55 0.3.1-dev.55 windows linux
published "build 55 publishes" b55
id=$(sed -n 's/ AudioMosh_0.3.1-dev.55_x64-setup.exe$//p' "$FAKE_RELEASE/ids")
FAKE_RELEASE=$FAKE_RELEASE "$here/test/fake-github/gh" api -X DELETE "repos/o/r/releases/assets/$id"
build m55 0.3.1-dev.55 macos
out=$(publish m55) && bad "a manifest that names a missing file goes up: $out"
expect "update.json is not written while a file it names is missing" "" "$(jq -r '.platforms["darwin-aarch64"] // ""' "$FAKE_RELEASE/assets/update.json")"
expect "nor is the Mac's own manifest" 0.3.1-dev.53 "$(jq -r .version "$FAKE_RELEASE/assets/update-darwin-aarch64.json")"

# With no manifest on the release, a publish that died between deleting and uploading it, an
# older run must not take the channel back, and the Mac build cannot stand in for the rest.
build b56 0.3.1-dev.56 windows linux
published "build 56 publishes" b56
id=$(sed -n 's/ update.json$//p' "$FAKE_RELEASE/ids")
"$here/test/fake-github/gh" api -X DELETE "repos/o/r/releases/assets/$id"
refused "with no manifest, an older build does not publish over newer files" b53
build m56 0.3.1-dev.56 macos
refused "with no manifest, the Mac build alone does not publish" m56
published "with no manifest, the same build publishes again" b56 m56
testers "after the manifest came back" 0.3.1-dev.55 "updates to 0.3.1-dev.56" "updates to 0.3.1-dev.56" "updates to 0.3.1-dev.56"
echo '{broken' > "$FAKE_RELEASE/assets/update.json"
build b57 0.3.1-dev.57 windows linux
refused "a manifest that cannot be read stops the publish" b57

if [ "$failures" -gt 0 ]; then
  echo "$failures check(s) failed" >&2
  exit 1
fi
echo "all dev publish checks pass"
