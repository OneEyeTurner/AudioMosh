#!/usr/bin/env bash
# Refuses a release that installed apps could not verify. Fails when the signing key is missing,
# when the updater public key in tauri.conf.json is still the placeholder or not a minisign key,
# or when the dev overlay brings a key of its own. It never sees the key: SIGNING_KEY_SET and
# SIGNING_PASSWORD_SET say only whether the secrets exist ("true" or "false").
# Usage: check-signing.sh [tauri.conf.json [tauri.dev.conf.json]]
set -euo pipefail
shopt -s inherit_errexit

conf=${1:-app/src-tauri/tauri.conf.json}
dev=${2:-app/src-tauri/tauri.dev.conf.json}
fail=0
refuse() {
  echo "::error title=Unsigned release refused::$1"
  fail=1
}

if [ "${SIGNING_KEY_SET:-}" != true ]; then
  refuse "The repository secret TAURI_SIGNING_PRIVATE_KEY is missing. Add the private key from 'tauri signer generate' under Settings, Secrets and variables, Actions. Installed apps refuse any update that this key did not sign."
fi

pubkey=$(jq -r '.plugins.updater.pubkey // ""' "$conf")
decoded=$(printf '%s' "$pubkey" | base64 -d 2>/dev/null) || decoded=""
if [ -z "$pubkey" ] || [[ $pubkey == *PLACEHOLDER* ]]; then
  refuse "plugins.updater.pubkey in $conf is still the placeholder. Replace it with the contents of the .pub file that 'tauri signer generate' wrote."
elif [[ $decoded != "untrusted comment: minisign public key"* ]]; then
  refuse "plugins.updater.pubkey in $conf is not a minisign public key. Paste the whole contents of the .pub file that 'tauri signer generate' wrote."
fi

if [ "$(jq '.plugins.updater.pubkey' "$dev")" != null ]; then
  refuse "$dev sets its own plugins.updater.pubkey. Leave it out, so AudioMosh Dev trusts the same key as AudioMosh."
fi

if [ "$(jq -r '.bundle.createUpdaterArtifacts' "$conf")" != true ]; then
  refuse "bundle.createUpdaterArtifacts in $conf must be true, or the build writes no signed updater files."
fi

if [ "${SIGNING_PASSWORD_SET:-}" != true ]; then
  echo "::warning::The repository secret TAURI_SIGNING_PRIVATE_KEY_PASSWORD is not set. Signing then uses an empty password, which works only for a key generated without one."
fi

if [ "$fail" = 0 ]; then
  echo "The signing key is set and the updater public key is a minisign key."
fi
exit "$fail"
