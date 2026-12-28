#!/usr/bin/env bash
# build.sh <out dir>: everything "Listen in the browser" loads. The invite page serves it as
# listen/. Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the version in
# listener/Cargo.lock ($WASM_BINDGEN names another binary). Each crate builds into its own target
# folder unless CARGO_TARGET_DIR, LISTENER_TARGET_DIR or PLAYER_TARGET_DIR says otherwise.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?usage: build.sh <out dir>}
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
LISTENER=${LISTENER_TARGET_DIR:-${CARGO_TARGET_DIR:-$HERE/listener/target}}
PLAYER=${PLAYER_TARGET_DIR:-${CARGO_TARGET_DIR:-$HERE/player/target}}
CARGO_TARGET_DIR=$LISTENER "$HERE/listener/build.sh" "$OUT"
# From the crate's folder, where .cargo/config.toml turns on SIMD.
(cd "$HERE/player" && CARGO_TARGET_DIR=$PLAYER cargo build --release --locked --target wasm32-unknown-unknown)
cp "$PLAYER/wasm32-unknown-unknown/release/mosh_player.wasm" "$HERE/www/listen.js" "$HERE/www/player-worklet.js" "$OUT/"
ls -l "$OUT"
