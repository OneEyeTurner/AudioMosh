# Web listener spike

Throwaway code for `docs/design/web-listener.md`. It answers whether a friend can listen to an AudioMosh room from a web page with nothing installed, and measures how it sounds. Nothing here is part of the workspace, the app, the release or CI.

- `src/lib.rs`: a listen-only member compiled to WebAssembly. It joins with a ticket through iroh's browser build (relay only), follows the stage, and hands each audio datagram's Opus frame to the page. It reuses `mosh-core`'s wire types and includes `crates/mosh-engine/src/ticket.rs` as it is.
- `www/`: the page. `main.js` decodes Opus with WebCodecs, and `player-worklet.js` plays it from a 200 ms buffer, as the native receiver does.
- `harness/`: the measurement rig. See "Measure" below.

## Build

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli@0.2.130   # the version in Cargo.lock
./build.sh                               # writes www/pkg
```

Serve `www/` on localhost (a secure context, which WebCodecs needs) and open `http://localhost:8080/#<ticket>`. `?relay=https://host:port/` dials that relay instead of n0's.

## Measure

Linux, with PipeWire, WirePlumber, `pw-record`, `jq`, Node with Playwright, Python with numpy, and the iroh relay server (`cargo install iroh-relay@1.6.0 --features server`). Every sound plays into a null sink.

1. Build `mosh` with `harness/mosh-spike-relay.patch` in a scratch worktree, never on a branch. It adds three variables: `MOSH_SPIKE_RELAY` (the only relay), `MOSH_SPIKE_RELAY_CA` (a DER CA to trust for it) and `MOSH_SPIKE_RELAY_ONLY` (no UDP, so a native peer reaches others as a browser does).
2. Make a CA and a `localhost` certificate signed by it. Copy `harness/relay.toml.in` to `relay.toml`, replace `@DIR@` with the folder that holds `relay.pem` and `relay.key`, and run `iroh-relay --config-path relay.toml`.
3. Start a private PipeWire in a new `XDG_RUNTIME_DIR` and D-Bus session: `harness/pw-up.sh`. It turns off WirePlumber's sound card and Bluetooth monitors and makes three null sinks: `mosh-null` for the tone app, which the host captures; `mosh-native`, the default, for `mosh join`; and `mosh-web` for Chromium (`PULSE_SINK`).
4. `python3 harness/make-tone.py tone.wav 900`, serve `www/` on port 8080, then:

```bash
MOSH=<patched mosh> CA=<ca.der> TONE=tone.wav harness/series.sh <out dir> 5 120
```

`python3 harness/summary.py <out dir> chart.svg` then prints the table in the design doc and draws its chart.

Each trial starts the tone app, a host that shares it, a web listener in headless Chromium and a native `mosh join`, both forced through the relay, and a recorder that takes the tone app's output and both listeners' outputs on one PipeWire clock. `analyze.py` reads each recording. Rough trials go through `relay-link.py`, which models a far relay's link: delay, jitter and the stalls a lost TCP segment causes.

`python3 tauri-reach.py ../../app/src` counts the app's Svelte components that reach Tauri through their imports, as "Reusing the Svelte UI" in the design doc does.
