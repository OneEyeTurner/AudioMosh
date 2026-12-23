# Web listener spike

## Trial over n0's relays

The shipped page and a native `mosh join` listen to one host through a public relay for 30 s. It needs Linux with PipeWire, WirePlumber, `pw-record`, `jq`, `dbus-run-session`, Python with numpy and Node with Playwright's Chromium (set `NODE_PATH` if Node does not find it). Every sound plays into a null sink. Run from the repository's root, in one shell:

```bash
RELAY='<relay URL>'        # such as https://use1-1.relay.n0.iroh.link./
H=$PWD/prototypes/web-listener/harness
W=$(mktemp -d)

# Build: a `mosh` that can be told its only relay, and the page.
git worktree add --detach "$W/src"
git -C "$W/src" apply "$H/mosh-spike-relay.patch"
cargo build --release -p mosh-cli --manifest-path "$W/src/Cargo.toml" --target-dir "$W/target"
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130   # the version in web/listener/Cargo.lock
mkdir -p "$W/site/join" && cp site/join/{index.html,join.js,join.css,icon.png} "$W/site/join/"
web/build.sh "$W/site/join/listen"

# Serve. The page takes ?relay= on localhost only.
python3 -m http.server 8080 --bind 127.0.0.1 --directory "$W/site" & SERVER=$!

# Run, in a private PipeWire that stops when the trial ends.
python3 "$H/make-tone.py" "$W/tone.wav" 60
XDG_RUNTIME_DIR=$(mktemp -d) MOSH="$W/target/release/mosh" TONE="$W/tone.wav" dbus-run-session -- bash -c '
  trap "kill \$(jobs -p)" EXIT
  . "$1/pw-up.sh" "$2/pw.log" >/dev/null && "$1/trial.sh" "$2/trial" 30 "$3"' _ "$H" "$W" "$RELAY"
kill $SERVER
echo "$W/trial/metrics.json" && cat "$W/trial/metrics.json"
```

`$W/trial/ticket.secret` holds the dead room's ticket, so share `metrics.json` and `web.png`, not the folder.

Throwaway code for `docs/design/web-listener.md`. It answers whether a friend can listen to an AudioMosh room from a web page with nothing installed, and measures how it sounds. Nothing here is part of the workspace, the app, the release or CI.

The page that shipped is the invite page (`site/join/`) with `web/`. The harness measures that page. The spike's own page (`src/`, `www/`, `build.sh`) is kept for the design doc's numbers and is no longer measured.

- `src/lib.rs`: a listen-only member compiled to WebAssembly. It joins with a ticket through iroh's browser build (relay only), follows the stage, and hands each audio datagram's Opus frame to the page. It reuses `mosh-core`'s wire types and includes `crates/mosh-engine/src/ticket.rs` as it is.
- `www/`: the page. `main.js` decodes Opus with WebCodecs, and `player-worklet.js` plays it from a 200 ms buffer, as the native receiver does.
- `harness/`: the measurement rig. See "Measure" below.

## Build the page

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130   # the version in web/listener/Cargo.lock
SITE=$(mktemp -d) && mkdir "$SITE/join"
cp site/join/{index.html,join.js,join.css,icon.png} "$SITE/join/"
web/build.sh "$SITE/join/listen"
python3 -m http.server 8080 --bind 127.0.0.1 --directory "$SITE"
```

Those run from the repository's root. Open `http://localhost:8080/join/#<ticket>` and press **Listen in the browser**. On localhost only, `?relay=https://host:port/` replaces n0's relays. A local relay also needs its `https:` and `wss:` origins in the served copy's `connect-src`; the harness adds them itself.

`web/test/page-e2e.cjs` checks the same page end to end against a local relay.

## Measure

Linux, with PipeWire, WirePlumber, `pw-record`, `jq`, Node with Playwright, Python with numpy, and the iroh relay server (`cargo install iroh-relay@1.6.0 --features server`). Every sound plays into a null sink.

1. Build `mosh` with `harness/mosh-spike-relay.patch` in a scratch worktree, never on a branch. It adds three variables: `MOSH_SPIKE_RELAY` (the only relay), `MOSH_SPIKE_RELAY_CA` (a DER CA to trust for it) and `MOSH_SPIKE_RELAY_ONLY` (no UDP, so a native peer reaches others as a browser does).
2. Make a CA and a `localhost` certificate signed by it. Copy `harness/relay.toml.in` to `relay.toml`, replace `@DIR@` with the folder that holds `relay.pem` and `relay.key`, and run `iroh-relay --config-path relay.toml`.
3. Start a private PipeWire in a new `XDG_RUNTIME_DIR` and D-Bus session: `harness/pw-up.sh`. It turns off WirePlumber's sound card and Bluetooth monitors and makes three null sinks: `mosh-null` for the tone app, which the host captures; `mosh-native`, the default, for `mosh join`; and `mosh-web` for Chromium (`PULSE_SINK`).
4. `python3 harness/make-tone.py tone.wav 900`, build and serve the page as above, then:

```bash
MOSH=<patched mosh> CA=<ca.der> TONE=tone.wav harness/series.sh <out dir> 5 120
```

`python3 harness/summary.py <out dir> chart.svg` then prints the table in the design doc and draws its chart.

Each trial starts the tone app, a host that shares it, a web listener in headless Chromium and a native `mosh join`, both forced through the relay, and a recorder that takes the tone app's output and both listeners' outputs on one PipeWire clock. `analyze.py` reads each recording. Rough trials go through `relay-link.py`, which models a far relay's link: delay, jitter and the stalls a lost TCP segment causes.

For one of n0's relays, leave `CA` unset and pass its URL, such as `https://use1-1.relay.n0.iroh.link./`, to `trial.sh`. The page then runs with its own Content Security Policy.

The page's time to first sound runs from the press of **Listen in the browser** (the spike's ran from page load), and it has no round trip to report.

`python3 tauri-reach.py ../../app/src` counts the app's Svelte components that reach Tauri through their imports, as "Reusing the Svelte UI" in the design doc does.
