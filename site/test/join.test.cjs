// The invite page's checks. Run with `node --test site/test/`. The tickets here are made-up
// letters, not real invites.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { ticketFrom, appLink, osOf } = require("../join/join.js");

const ROOT = path.join(__dirname, "..", "..");
// The hosts `Listener.default_relays()` names, without the trailing dot of its URLs.
const RELAY_HOSTS = ["use1-1", "usw1-1", "euc1-1", "aps1-1"].map((r) => r + ".relay.n0.iroh.link");
const read = (file) => fs.readFileSync(path.join(ROOT, file), "utf8");
const cspOf = (html) => /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(html)[1];
const fake = (n) => "mosh2" + "abcdefghijklmnopqrstuvwxyz234567".repeat(40).slice(0, n);

test("a fragment that holds a ticket gives the ticket, lowercased", () => {
  assert.equal(ticketFrom("#" + fake(80)), fake(80));
  assert.equal(ticketFrom(fake(80)), fake(80));
  assert.equal(ticketFrom("#" + fake(80).toUpperCase()), fake(80));
});

test("the length limits are the app's ticket limit", () => {
  const rust = fs.readFileSync(path.join(ROOT, "crates/mosh-engine/src/ticket.rs"), "utf8");
  const max = Number(/MAX_TICKET_CHARS: usize = (\d+);/.exec(rust)[1]);
  assert.equal(max, 1024);
  assert.equal(ticketFrom(fake(1019)), fake(1019));
  assert.equal(ticketFrom(fake(1020)), null);
  assert.equal(ticketFrom(fake(60)), fake(60));
  assert.equal(ticketFrom(fake(59)), null);
  assert.equal(ticketFrom("#" + fake(5000)), null);
});

test("anything else in the fragment is refused", () => {
  const t = fake(80);
  for (const junk of [
    undefined,
    null,
    42,
    "",
    "#",
    "#mosh2",
    "#mosh1" + t.slice(5),
    "#" + t + "=",
    "#" + t + "0",
    "#" + t + "1",
    "#" + t + "8",
    "#" + t + "-",
    "#" + t + " ",
    "# " + t,
    "#" + t + "\n",
    "#" + t + "%41",
    "#" + t + "&dev",
    "#" + t + "#" + t,
    "#audiomosh://join/" + t,
    "#https://oneeyeturner.github.io/AudioMosh/join/#" + t,
    "#javascript:alert(1)",
    "#" + t.replace("a", "á"),
    "#" + t.replace("k", "K"),
  ]) {
    assert.equal(ticketFrom(junk), null, JSON.stringify(junk));
  }
});

test("the button opens AudioMosh, or AudioMosh Dev, with the ticket and nothing else", () => {
  assert.equal(appLink(fake(80), false), "audiomosh://join/" + fake(80));
  assert.equal(appLink(fake(80), true), "audiomosh-dev://join/" + fake(80));
});

test("the friend's OS comes first, and phones and tablets get none", () => {
  assert.equal(osOf("Windows", ""), "windows");
  assert.equal(osOf("macOS", ""), "macos");
  assert.equal(osOf("Linux", ""), "linux");
  assert.equal(osOf("Android", "Mozilla/5.0 (Linux; Android 14)"), null);
  assert.equal(osOf("Chrome OS", ""), null);
  assert.equal(osOf(undefined, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Firefox/140.0"), "windows");
  assert.equal(osOf(undefined, "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) Safari/605.1.15"), "macos");
  assert.equal(osOf(undefined, "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Firefox/140.0"), "linux");
  assert.equal(osOf(undefined, "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)"), null);
  assert.equal(osOf(undefined, "Mozilla/5.0 (Linux; Android 14; Pixel 8)"), null);
  assert.equal(osOf(undefined, "Mozilla/5.0 (X11; CrOS x86_64 16000.0.0)"), null);
  assert.equal(osOf(undefined, ""), null);
});

test("the page loads only its own files and links only to the releases", () => {
  const html = fs.readFileSync(path.join(ROOT, "site/join/index.html"), "utf8");
  // Chromium matches a relay's URL, which ends in a dot, only against a source with the dot.
  const relays = RELAY_HOSTS.flatMap((h) => [`https://${h}.`, `https://${h}`, `wss://${h}.`, `wss://${h}`]);
  assert.equal(
    cspOf(html),
    "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; " +
      `connect-src 'self' ${relays.join(" ")}; form-action 'none'; base-uri 'none'`,
  );
  assert.match(html, /<meta name="referrer" content="no-referrer">/);
  assert.match(html, /<meta name="robots" content="noindex">/);
  assert.doesNotMatch(html, /<script(?![^>]*\bsrc="join\.js")/, "every script is join.js");
  assert.doesNotMatch(html, /\son[a-z]+=/i, "no inline handlers");
  assert.doesNotMatch(html, /<(form|iframe|object|embed|base)\b/i);
  const refs = [...html.matchAll(/\s(?:src|href)="([^"]*)"/g)].map((m) => m[1]);
  for (const r of refs) {
    const ok = ["join.js", "join.css", "icon.png", "#", "#get"].includes(r) || r === "https://github.com/OneEyeTurner/AudioMosh/releases/latest";
    assert.ok(ok, r);
  }
});

// Discord's preview card links to the page without the fragment, so whoever clicks it lands here
// with no invite. Sending them back to "the link from Discord" sends them to the card again.
test("without an invite, the page sends the reader to the message's link, not the card", () => {
  const html = fs.readFileSync(path.join(ROOT, "site/join/index.html"), "utf8");
  const none = /<p id="none">([^<]*)<\/p>/.exec(html)[1];
  assert.match(none, /link in the message/);
  assert.match(none, /not the preview card/);
});

test("the script never stores, sends or opens anything on its own", () => {
  const js = fs.readFileSync(path.join(ROOT, "site/join/join.js"), "utf8");
  for (const api of ["fetch", "XMLHttpRequest", "sendBeacon", "localStorage", "sessionStorage", "indexedDB", "cookie", "WebSocket", "location.href =", "location.assign", "location.replace", "window.open", "eval", "innerHTML", "postMessage", ".click()"]) {
    assert.ok(!js.includes(api), api);
  }
});

test("an invite offers to listen in the browser, under the button that opens the app", () => {
  const html = read("site/join/index.html");
  const invite = /<section id="invite" hidden>([\s\S]*?)<\/section>/.exec(html)[1];
  assert.match(invite, /id="open"[\s\S]*<button id="listen" [^>]*type="button">Listen in the browser<\/button>/);
  assert.match(html, /<section id="player" [^>]*hidden>/);
});

test("the listener is loaded by the press alone, from the folder the workflow stages", () => {
  const js = read("site/join/join.js");
  assert.equal(js.match(/import\(/g).length, 1);
  assert.match(js, /addEventListener\("click", function \(\) \{[^]*?import\("\.\/listen\/listen\.js"\)/);
  assert.match(read(".github/workflows/pages.yml"), /web\/build\.sh _site\/join\/listen\r?\n/);
});

test("the listener logs nothing, and keeps only the name and the key", () => {
  const js = read("web/www/listen.js");
  assert.doesNotMatch(js, /console\.|sessionStorage|indexedDB|cookie|innerHTML|sendBeacon|XMLHttpRequest|WebSocket/);
  const stored = [...js.matchAll(/store\.set\((\w+)/g)].map((m) => m[1]);
  assert.deepEqual(stored.sort(), ["IDENTITY", "NAME"]);
});

// A release raises the workspace version, and the page's `--locked` build then refuses its lockfiles.
test("the page's lockfiles name this version of mosh-core", () => {
  const version = /\[workspace\.package\]\r?\nversion = "([^"]+)"/.exec(read("Cargo.toml"))[1];
  for (const lock of ["web/listener/Cargo.lock", "web/player/Cargo.lock"]) {
    const locked = /name = "mosh-core"\r?\nversion = "([^"]+)"/.exec(read(lock))[1];
    assert.equal(locked, version, `${lock}: run "cargo update -p mosh-core" in its folder`);
  }
});

// The Pages workflow sets LISTEN_DIR to what it built.
test("the CSP lists the relays the built listener dials", { skip: !process.env.LISTEN_DIR }, async () => {
  const dir = path.resolve(process.env.LISTEN_DIR);
  const glue = fs.readFileSync(path.join(dir, "mosh_listener.js"));
  const { default: init, Listener } = await import("data:text/javascript;base64," + glue.toString("base64"));
  await init({ module_or_path: fs.readFileSync(path.join(dir, "mosh_listener_bg.wasm")) });
  const dialed = Listener.default_relays().map((url) => new URL(url).hostname.replace(/\.$/, ""));
  assert.deepEqual(dialed.sort(), [...RELAY_HOSTS].sort());
});
