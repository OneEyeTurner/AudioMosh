// The invite page's checks. Run with `node --test site/test/`. The tickets here are made-up
// letters, not real invites.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { ticketFrom, appLink, osOf } = require("../join/join.js");
const { revalidates } = require("./cache.cjs");

const ROOT = path.join(__dirname, "..", "..");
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
    "#" + t + "&signin",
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
  const relays = RELAY_HOSTS.flatMap((h) => [`https://${h}`, `wss://${h}`]);
  assert.equal(
    cspOf(html),
    "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' https://cdn.discordapp.com; " +
      `connect-src 'self' ${relays.join(" ")} https://discord.com https://api.audiomosh.party; form-action 'none'; base-uri 'none'`,
  );
  assert.match(html, /<meta name="referrer" content="no-referrer">/);
  assert.match(html, /<meta name="robots" content="noindex">/);
  assert.doesNotMatch(html, /<script(?![^>]*\bsrc="(?:join|signin)\.js")/, "every script is join.js or signin.js");
  assert.doesNotMatch(html, /\son[a-z]+=/i, "no inline handlers");
  assert.doesNotMatch(html, /<(form|iframe|object|embed|base)\b/i);
  const refs = [...html.matchAll(/\s(?:src|href)="([^"]*)"/g)].map((m) => m[1]);
  for (const r of refs) {
    const ok = ["join.js", "signin.js", "join.css", "icon.png", "#", "#get"].includes(r) || r === "https://github.com/OneEyeTurner/AudioMosh/releases/latest";
    assert.ok(ok, r);
  }
});

// Discord's preview card links to the page without the fragment, so whoever clicks it lands here
// with no invite. Sending them back to "the link from Discord" sends them to the card again.
test("without an invite, the page sends the reader to the message's link, not the card", () => {
  const html = fs.readFileSync(path.join(ROOT, "site/join/index.html"), "utf8");
  const none = /<p id="none"[^>]*>([^<]*)<\/p>/.exec(html)[1];
  assert.match(none, /link in the message/);
  assert.match(none, /not the preview card/);
});

// The profile's Get AudioMosh button opens the page with no invite, and it must read so with
// scripts off or inside a frame.
test("the page as written says what AudioMosh is, where to get it, and what a failed Join means", () => {
  const html = read("site/join/index.html");
  const text = html.replace(/<!--[\s\S]*?-->/g, "").replace(/<[^>]+>/g, "").replace(/\s+/g, " ");
  assert.match(html, /<title>Get AudioMosh<\/title>/);
  assert.match(html, /<span id="title">Get AudioMosh<\/span>/);
  assert.ok(text.includes("AudioMosh shares live computer audio with your friends in a room. It is free, for Windows, macOS and Linux."));
  assert.ok(text.includes("If you pressed Join in Discord and nothing happened, you do not have AudioMosh yet: get it here."));
  for (const os of ["windows", "macos", "linux"]) {
    const link = new RegExp(`<li data-os="${os}"><a href="https://github\\.com/OneEyeTurner/AudioMosh/releases/latest"`);
    assert.match(html, link);
  }
  assert.doesNotMatch(html, /<[^>]*class="[^"]*no-invite[^>]*\shidden/);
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
  // Cloudflare joins a header two rules set, so the callback page's rule drops the wide policy first.
  const callback = fs.readFileSync(path.join(ROOT, "site/join/discord/index.html"), "utf8");
  const narrow = /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(callback)[1];
  const rule = headers.split(/\n(?=\/)/).find((r) => r.startsWith("/join/discord/*"));
  assert.deepEqual(rule.trim().split("\n").map((l) => l.trim()), [
    "/join/discord/*",
    "! Content-Security-Policy",
    "Content-Security-Policy: " + narrow + "; frame-ancestors 'none'",
  ]);
  // This header alone would let a script outside /join/ control the invite page.
  assert.doesNotMatch(headers.replace(/^#.*$/gm, ""), /service-worker-allowed/i);
});

// The publishing workflows run on Linux, and stage.sh is theirs.
test("only the page's seven files are staged, on either host", { skip: process.platform === "win32" }, () => {
  const { execFileSync } = require("node:child_process");
  const os = require("node:os");
  const list = (dir, at = "") =>
    fs.readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((e) =>
      e.isDirectory() ? list(dir, at + e.name + "/") : [at + e.name]).sort();
  const page = [
    "join/discord/callback.js", "join/discord/index.html",
    "join/icon.png", "join/index.html", "join/join.css", "join/join.js", "join/signin.js",
  ];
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

// A deploy builds the listener in a job of its own and stages only these files from it.
test("the listener's five files are staged, and a folder with any other set is refused", { skip: process.platform === "win32" }, () => {
  const { execFileSync } = require("node:child_process");
  const os = require("node:os");
  const built = ["listen.js", "mosh_listener.js", "mosh_listener_bg.wasm", "mosh_player.wasm", "player-worklet.js"];
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "mosh-site-"));
  const stage = (files, dirs = []) => {
    const listener = fs.mkdtempSync(path.join(tmp, "listener-"));
    for (const d of dirs) fs.mkdirSync(path.join(listener, d));
    for (const f of files) fs.writeFileSync(path.join(listener, f), f);
    const out = path.join(listener + "-out");
    execFileSync("bash", [path.join(ROOT, "site/stage.sh"), "cloudflare", out, listener], { stdio: "pipe" });
    return fs.readdirSync(path.join(out, "join/listen")).sort();
  };
  assert.deepEqual(stage(built), built);
  assert.throws(() => stage([...built, "_worker.js"]), "an extra file");
  assert.throws(() => stage(built.slice(1)), "a missing file");
  assert.throws(() => stage([...built, "snippets/a.js"], ["snippets"]), "a folder");
  assert.ok(!fs.readdirSync(tmp).some((d) => d.endsWith("-out") && fs.existsSync(path.join(tmp, d, "join/listen/_worker.js"))));
  fs.rmSync(tmp, { recursive: true });
});

test("an invite offers to listen in the browser, under the button that opens the app", () => {
  const html = read("site/join/index.html");
  const invite = /<section id="invite" hidden>([\s\S]*?)<\/section>/.exec(html)[1];
  assert.match(invite, /id="open"[\s\S]*<button id="listen" [^>]*type="button">Listen in the browser<\/button>/);
  assert.match(html, /<section id="player" [^>]*hidden>/);
});

// The row, or at the old address the line that links to it, sits where a visitor meets it before
// "Listen in the browser", with one line that says what signing in gets them.
test("the sign-in row, and the old address's line, stand above Listen", () => {
  const html = read("site/join/index.html");
  const at = (mark) => {
    const i = html.indexOf(mark);
    assert.ok(i >= 0, mark);
    return i;
  };
  const order = [
    'id="open"',
    'id="discord" hidden',
    'id="discord-first"',
    'id="discord-lead"',
    'id="discord-in"',
    'id="discord-why"',
    'id="discord-next"',
    'id="discord-unable"',
    'id="moved-row"',
    'id="listen"',
    'id="status"',
    'id="knock-signin"',
    'id="account"',
    'id="leave"',
  ].map(at);
  assert.deepEqual(order, [...order].sort((a, b) => a - b));
  assert.match(html, /<button id="discord-in" class="btn quiet" type="button">Sign in with Discord<\/button>/);
  assert.match(html, /<p id="discord-lead">Discord friends walk in without waiting\.<\/p>/);
  assert.match(html, /<h2 id="discord-first" hidden>Sign in with Discord first<\/h2>/);
  assert.match(html, /<p id="discord-why" hidden>Your Discord friends' rooms let you in without waiting\.<\/p>/);
  assert.match(html, /<p id="discord-shares" class="muted"><\/p>/);
  assert.match(html, /<p id="discord-next" class="muted" hidden>Now press Listen in the browser\.<\/p>/);
  // In the text's own colour and size, not the small muted print.
  assert.match(html, /<p id="moved-row" hidden>Want to skip waiting in your Discord friends' rooms\? <a id="moved" href="#">Sign in with Discord at audiomosh\.party<\/a>\.<\/p>/);
  assert.match(html, /<div id="knock-signin" hidden>\s*<p>Sign in with Discord to skip this wait in your Discord friends' rooms\.<\/p>\s*<button id="knock-signin-button" class="btn" type="button">Sign in with Discord<\/button>/);
  // The waiting screen's offer and the row's button, or its line about a sign-in under way, are
  // never both shown.
  assert.match(read("site/join/join.css"), /body:has\(#knock-signin:not\(\[hidden\]\)\) :is\(#discord-out, #discord-wait\) \{ display: none; \}/);
});

// The row's signed-out block, with what signing in shares, is hidden while the waiting screen
// offers the sign-in, so the offer says it too, under its own button.
test("the waiting screen's offer says what signing in shares, as the row does", () => {
  const html = read("site/join/index.html");
  const offer = /<div id="knock-signin" hidden>([^]*?)\n      <\/div>/.exec(html)[1];
  assert.ok(offer.indexOf('<p id="knock-shares" class="muted"></p>') > offer.indexOf('id="knock-signin-button"'), "under the button");
  // signin.js alone holds the sentence, and writes it into each place (signin.test.cjs).
  assert.doesNotMatch(html, /AudioMosh sees/);
});

// The friends list stands under the invite's row and above the player, and with no invite the
// sign-in row goes above it.
test("the friends list stands between the invite and the player", () => {
  const html = read("site/join/index.html");
  const marks = ['id="invite"', 'id="listen"', 'class="no-invite">AudioMosh shares', 'id="home"', 'id="friends"', 'id="player"', 'id="list"'];
  const order = marks.map((mark) => html.indexOf(mark));
  assert.ok(order.every((i) => i >= 0), marks.join());
  assert.deepEqual(order, [...order].sort((a, b) => a - b));
  // Each control that asks Discord for the friends list has the sentence's place beside it.
  assert.match(html, /id="see-friends"[^>]*>See friends' rooms<\/button>\s*<p id="see-shares"/);
  assert.match(html, /id="find-friends"[^>]*>Find new friends<\/button>\s*<\/p>\s*<p id="find-shares"/);
  assert.match(html, /id="look-again"[^>]*>Look again<\/button>/);
});

// A zone setting once had browsers keep the page's scripts for 4 hours, so a new index.html ran an
// old signin.js and showed no sign-in at all. served.cjs asks this of every file on Cloudflare.
test("a cached copy must be checked with the server before each use", () => {
  for (const ok of ["public, max-age=0, must-revalidate", "no-cache", "private, No-Cache", "max-age=0,must-revalidate", "no-store", "no-store, max-age=14400"]) {
    assert.equal(revalidates(ok), true, ok);
  }
  for (const stale of [
    "public, max-age=14400, must-revalidate",
    "public, max-age=600",
    "max-age=0",
    "must-revalidate",
    "public, max-age=0, must-revalidate, immutable",
    "no-cache, immutable",
    "max-age=00600, must-revalidate",
    "public, max-age=0, must-revalidate, stale-while-revalidate=86400",
    "no-cache, stale-while-revalidate=60",
    "max-age=0, must-revalidate, max-age=14400",
    "max-age=14400, max-age=0, must-revalidate",
    // Only the named header must be checked again, so the file itself is reused.
    'no-cache="set-cookie", max-age=14400',
    "x-no-store, max-age=14400",
    "",
    null,
  ]) {
    assert.equal(revalidates(stale), false, String(stale));
  }
  assert.match(read("site/test/served.cjs"), /if \(github\) return;[^]*?assert\.ok\(revalidates\(r\.headers\.get\("cache-control"\)\)/);
});

test("the listener is loaded by the press alone, from the folder the workflow stages", () => {
  const js = read("site/join/join.js");
  assert.equal(js.match(/import\(/g).length, 1);
  assert.match(js, /addEventListener\("click", function \(\) \{[^]*?import\("\.\/listen\/listen\.js"\)/);
  for (const [workflow, host] of [["pages", "github"], ["site-cloudflare", "cloudflare"]]) {
    const yml = read(`.github/workflows/${workflow}.yml`);
    assert.match(yml, /web\/build\.sh "\$RUNNER_TEMP\/listen"\r?\n/, workflow);
    assert.match(yml, new RegExp(`site/stage\\.sh ${host} \\S+ "\\$RUNNER_TEMP/listen"\\r?\\n`), workflow);
  }
});

test("the listener logs nothing, and keeps only the name", () => {
  const js = read("web/www/listen.js");
  assert.doesNotMatch(js, /console\.|sessionStorage|indexedDB|cookie|innerHTML|sendBeacon|XMLHttpRequest|WebSocket/);
  const stored = [...js.matchAll(/store\.set\((\w+)/g)].map((m) => m[1]);
  // signin.js makes and keeps the key (signin.test.cjs).
  assert.deepEqual(stored, ["NAME"]);
});

// A release raises the workspace version, and the page's `--locked` build then refuses its lockfiles.
test("the page's lockfiles name this version of mosh-core", () => {
  const version = /\[workspace\.package\]\r?\nversion = "([^"]+)"/.exec(read("Cargo.toml"))[1];
  for (const lock of ["web/listener/Cargo.lock", "web/player/Cargo.lock"]) {
    const locked = /name = "mosh-core"\r?\nversion = "([^"]+)"/.exec(read(lock))[1];
    assert.equal(locked, version, `${lock}: run "cargo update -p mosh-core" in its folder`);
  }
});

// A mosh-core change that adds a dependency must add it here too, or both deploys stop at `--locked`.
test("the page's lockfiles give mosh-core the dependencies its manifest names", () => {
  const table = /^\[dependencies\]\r?\n([^]*?)^\[/m.exec(read("crates/mosh-core/Cargo.toml"))[1];
  const named = [...table.matchAll(/^([\w-]+)\s*[.=]/gm)].map((m) => m[1]).sort();
  assert.ok(named.includes("serde"));
  for (const lock of ["web/listener/Cargo.lock", "web/player/Cargo.lock"]) {
    const entry = /\[\[package\]\]\r?\nname = "mosh-core"\r?\nversion = "[^"]+"\r?\ndependencies = \[([^\]]*)\]/.exec(read(lock))[1];
    const locked = [...entry.matchAll(/^\s*"([^" ]+)/gm)].map((m) => m[1]).sort();
    assert.deepEqual(locked, named, `${lock}: run "cargo update -p mosh-core" in its folder`);
  }
});

test("the CSP lists the relays the built listener dials", { skip: !process.env.LISTEN_DIR }, async () => {
  const dir = path.resolve(process.env.LISTEN_DIR);
  const glue = fs.readFileSync(path.join(dir, "mosh_listener.js"));
  const { default: init, Listener } = await import("data:text/javascript;base64," + glue.toString("base64"));
  await init({ module_or_path: fs.readFileSync(path.join(dir, "mosh_listener_bg.wasm")) });
  const dialed = Listener.default_relays().map((url) => new URL(url).hostname);
  assert.deepEqual(dialed.sort(), [...RELAY_HOSTS].sort());
});

test("the page speaks to the app with the iroh the app runs", () => {
  const iroh = (lock) => /name = "iroh"\r?\nversion = "([^"]+)"/.exec(read(lock))[1];
  assert.equal(iroh("web/listener/Cargo.lock"), iroh("Cargo.lock"));
});
