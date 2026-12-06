#!/usr/bin/env bash
# Signs each updater file in a release folder with the release key. The signature names the app
# version, which installed apps require (requireSignedVersion). The build jobs never hold this key:
# they sign with a throwaway key, and the collect step drops those .sig files.
# Reads TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PASSWORD and prints neither.
# Needs the Tauri CLI in app/node_modules. Usage: sign-updates.sh <folder> <version>
set -euo pipefail
shopt -s inherit_errexit nullglob

dir=$1
version=$2
tauri=${TAURI_CLI:-app/node_modules/.bin/tauri}

fail() {
  echo "::error::$1" >&2
  exit 1
}

[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ] || fail "TAURI_SIGNING_PRIVATE_KEY is not set"
files=("$dir"/*.AppImage "$dir"/*-setup.exe "$dir"/*.app.tar.gz)
[ "${#files[@]}" -gt 0 ] || fail "no updater files in $dir"
for file in "${files[@]}"; do
  rm -f "$file.sig"
  # The CLI prints the signature and where it wrote it. The .sig file is all this needs.
  "$tauri" signer sign --app-version "$version" "$file" > /dev/null
  [ -s "$file.sig" ] || fail "signing wrote no $(basename "$file").sig"
  echo "signed $(basename "$file") for version $version"
done
