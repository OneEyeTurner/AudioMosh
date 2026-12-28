#!/usr/bin/env bash
# Copies the files a host may serve into <out>: `stage.sh github <out> [<listener>]` or
# `stage.sh cloudflare <out> [<listener>]`, with <listener> the folder web/build.sh wrote.
# This list is the whole site. Nothing else in the repo is ever served, on either host.
set -euo pipefail
host=$1 out=$2 listener=${3:-}
here=$(cd "$(dirname "$0")" && pwd)
# The listener's files, in byte order. A deploy builds them in a job of their own, so a folder that
# holds anything else, or lacks one of them, is refused rather than served.
LISTENER=(listen.js mosh_listener.js mosh_listener_bg.wasm mosh_player.wasm player-worklet.js)
if [ -n "$listener" ]; then
  got=$(cd "$listener" && { find . -mindepth 1 ! -type f; find . -mindepth 1 -type f | LC_ALL=C sort; } | tr '\n' ' ')
  want=$(printf './%s ' "${LISTENER[@]}")
  if [ "$got" != "$want" ]; then echo "stage.sh: $listener holds $got; want $want" >&2; exit 2; fi
fi
# A file already there would be published with the page.
if [ -e "$out" ]; then echo "stage.sh: $out exists" >&2; exit 2; fi
mkdir -p "$out/join/discord"
cp "$here"/join/{index.html,join.js,join.css,signin.js,icon.png} "$out/join/"
cp "$here"/join/discord/{index.html,callback.js} "$out/join/discord/"
if [ -n "$listener" ]; then
  mkdir "$out/join/listen"
  for f in "${LISTENER[@]}"; do cp "$listener/$f" "$out/join/listen/"; done
fi
case $host in
  github) ;;
  # Cloudflare Pages reads these two from the root of the upload and does not serve them.
  cloudflare) cp "$here/_headers" "$here/_redirects" "$out/" ;;
  *) echo "stage.sh: unknown host $host" >&2; exit 2 ;;
esac
