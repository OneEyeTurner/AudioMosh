#!/usr/bin/env bash
# Prints what one bundle.yml call builds, as GitHub step outputs: the runners of its build jobs,
# the platforms its updater manifest must name, and the name of the artifact it leaves.
#   all            every platform. A release needs this set.
#   linux-windows  what a dev build publishes first, without waiting for a macOS runner.
#   <one runner>   that platform alone: the Mac half of a dev build, or a quick check.
# Usage: CHANNEL=prod|dev build-set.sh <set>
set -euo pipefail

set=${1:-}
case $set in
  all) runners='["ubuntu-24.04","macos-latest","windows-latest"]' platforms="windows linux macos" ;;
  linux-windows) runners='["ubuntu-24.04","windows-latest"]' platforms="windows linux" ;;
  ubuntu-24.04) runners='["ubuntu-24.04"]' platforms=linux ;;
  macos-latest) runners='["macos-latest"]' platforms=macos ;;
  windows-latest) runners='["windows-latest"]' platforms=windows ;;
  *)
    echo "::error::the build set must be all, linux-windows or one runner, not '$set'" >&2
    exit 1
    ;;
esac
case ${CHANNEL:-} in
  prod | dev) ;;
  *)
    echo "::error::CHANNEL must be prod or dev" >&2
    exit 1
    ;;
esac
artifact=AudioMosh-$CHANNEL
[ "$set" = all ] || artifact+=-$set

echo "runners=$runners"
echo "platforms=$platforms"
echo "artifact=$artifact"
