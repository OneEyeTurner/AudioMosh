#!/usr/bin/env bash
# Prints the version, release tag and updater manifest of a build as GitHub step outputs
# (version=..., tag=..., manifest=...). Both channels build the same app, AudioMosh.
#   prod: the workspace version in Cargo.toml, tag vX.Y.Z, manifest latest.json, which the stable
#         channel reads from releases/latest/download/. A tag run must match the version.
#   dev:  X.Y.(Z+1)-dev.N, where N is the workflow run number, tag dev, manifest update.json,
#         which Get dev builds reads from releases/download/dev/. It sorts above every release up
#         to X.Y.Z, and each run above the last. Nothing commits it: the build reads it from a
#         --config file. dev/latest.json stays AudioMosh Dev's: see publish-dev.sh.
# Usage: CHANNEL=prod|dev RUN_NUMBER=N channel-version.sh   (reads GITHUB_REF_TYPE, GITHUB_REF_NAME)
set -euo pipefail
shopt -s inherit_errexit

fail() {
  echo "::error::$1" >&2
  exit 1
}

cargo=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p;}' Cargo.toml | tr -d '\r')
[ -n "$cargo" ] || fail "no workspace version in Cargo.toml"

case ${CHANNEL:-} in
  prod)
    version=$cargo
    tag=v$version
    manifest=latest.json
    if [ "${GITHUB_REF_TYPE:-}" = tag ] && [ "${GITHUB_REF_NAME:-}" != "$tag" ]; then
      fail "tag ${GITHUB_REF_NAME:-} does not match workspace version $tag"
    fi
    ;;
  dev)
    [[ $cargo =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || fail "dev builds need a plain X.Y.Z workspace version, not $cargo"
    major=${BASH_REMATCH[1]} minor=${BASH_REMATCH[2]} patch=${BASH_REMATCH[3]}
    [[ ${RUN_NUMBER:-} =~ ^[0-9]+$ ]] || fail "RUN_NUMBER must be the workflow run number"
    version="$major.$minor.$((patch + 1))-dev.$RUN_NUMBER"
    tag=dev
    manifest=update.json
    ;;
  *) fail "CHANNEL must be prod or dev" ;;
esac

echo "version=$version"
echo "tag=$tag"
echo "manifest=$manifest"
