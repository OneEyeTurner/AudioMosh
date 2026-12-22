#!/usr/bin/env bash
# build.sh [out dir]: the listener as an ES module and its WebAssembly, in ./pkg by default.
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the version in Cargo.toml.
# wasm-opt, when installed, shrinks the result.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=$(realpath -m "${1:-$HERE/pkg}")
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
# From this folder, so rustup and Cargo read no other project's settings.
cd "$HERE"
cargo build --release --locked --target wasm32-unknown-unknown
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --out-dir "$OUT" \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/mosh_listener.wasm"
if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --all-features "$OUT/mosh_listener_bg.wasm" -o "$OUT/mosh_listener_bg.wasm"
fi
ls -l "$OUT"
