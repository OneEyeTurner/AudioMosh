// The invite page's checks. Run with `node --test site/test/`. The tickets here are made-up
// letters, not real invites.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { ticketFrom, appLink, osOf } = require("../join/join.js");

const ROOT = path.join(__dirname, "..", "..");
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
  const csp = /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(html)[1];
  assert.equal(
    csp,
    "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; form-action 'none'; base-uri 'none'",
  );
  assert.match(html, /<meta name="referrer" content="no-referrer">/);
  assert.match(html, /<meta name="robots" content="noindex">/);
  assert.doesNotMatch(html, /<script(?![^>]*\bsrc="join\.js")/, "every script is join.js");
  assert.doesNotMatch(html, /\son[a-z]+=/i, "no inline handlers");
  assert.doesNotMatch(html, /<(form|iframe|object|embed|base)\b/i);
  const refs = [...html.matchAll(/\s(?:src|href)="([^"]*)"/g)].map((m) => m[1]);
  for (const r of refs) {
    const ok = ["join.js", "join.css", "icon.png", "#"].includes(r) || r === "https://github.com/OneEyeTurner/AudioMosh/releases/latest";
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

// audiomosh.party serves the page from Cloudflare Pages, which reads site/_headers.
test("the headers Cloudflare sends repeat the page's policy and forbid framing", () => {
  const html = fs.readFileSync(path.join(ROOT, "site/join/index.html"), "utf8");
  const meta = /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(html)[1];
  const headers = fs.readFileSync(path.join(ROOT, "site/_headers"), "utf8");
  const sent = headers.split("\n").filter((l) => /^\s+\S/.test(l)).map((l) => l.trim());
  assert.ok(sent.includes("Content-Security-Policy: " + meta + "; frame-ancestors 'none'"));
  assert.ok(sent.includes("X-Content-Type-Options: nosniff"));
  assert.ok(sent.includes("Referrer-Policy: no-referrer"));
  // This header alone would let a script outside /join/ control the invite page.
  assert.doesNotMatch(headers.replace(/^#.*$/gm, ""), /service-worker-allowed/i);
});

// The publishing workflows run on Linux, and stage.sh is theirs.
test("only the page's four files are staged, on either host", { skip: process.platform === "win32" }, () => {
  const { execFileSync } = require("node:child_process");
  const os = require("node:os");
  const list = (dir, at = "") =>
    fs.readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? list(dir, at + e.name + "/") : [at + e.name]).sort();
  const page = ["join/icon.png", "join/index.html", "join/join.css", "join/join.js"];
  for (const [host, extra] of [["github", []], ["cloudflare", ["_headers", "_redirects"]]]) {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "mosh-site-"));
    const out = path.join(tmp, "out");
    const stage = () => execFileSync("bash", [path.join(ROOT, "site/stage.sh"), host, out], { stdio: "pipe" });
    stage();
    assert.deepEqual(list(out), [...extra, ...page]);
    assert.throws(stage, "a directory that exists is refused");
    fs.rmSync(tmp, { recursive: true });
  }
});
