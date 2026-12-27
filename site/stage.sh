#!/usr/bin/env bash
# Copies the files a host may serve into <out>: `stage.sh github <out>` or `stage.sh cloudflare <out>`.
# This list is the whole site. Nothing else in the repo is ever served, on either host.
set -euo pipefail
host=$1 out=$2
here=$(cd "$(dirname "$0")" && pwd)
# A file already there would be published with the page.
if [ -e "$out" ]; then echo "stage.sh: $out exists" >&2; exit 2; fi
mkdir -p "$out/join"
cp "$here"/join/{index.html,join.js,join.css,icon.png} "$out/join/"
case $host in
  github) ;;
  # Cloudflare Pages reads these two from the root of the upload and does not serve them.
  cloudflare) cp "$here/_headers" "$here/_redirects" "$out/" ;;
  *) echo "stage.sh: unknown host $host" >&2; exit 2 ;;
esac
