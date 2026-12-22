#!/usr/bin/env bash
# Builds the page's wasm into www/pkg. Needs the wasm32-unknown-unknown target and the
# wasm-bindgen CLI of the version in Cargo.lock (cargo install wasm-bindgen-cli@<version>).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --target wasm32-unknown-unknown --release
wasm-bindgen --target web --no-typescript --out-dir www/pkg \
  target/wasm32-unknown-unknown/release/web_listener.wasm
ls -l www/pkg
