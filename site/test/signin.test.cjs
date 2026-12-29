// The invite page's "Sign in with Discord". Run with `node --test site/test/signin.test.cjs`. Every
// token, id and key here is made up: the keys are the test keys of the pass service's vectors.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vm = require("node:vm");
const { pathToFileURL } = require("node:url");
const { createHash, webcrypto } = require("node:crypto");

const ROOT = path.join(__dirname, "..", "..");
const read = (file) => fs.readFileSync(path.join(ROOT, file), "utf8");
const signin = require("../join/signin.js");
const { answerIn } = require("../join/discord/callback.js");
const vectors = JSON.parse(read("services/api/test/vectors/pass.json"));
const directory = JSON.parse(read("services/api/test/vectors/directory.json"));

const DAY = 24 * 60 * 60 * 1000;
const NOW = 1800000000000;
const STATE = "s".repeat(43);
const AVATAR = "a_" + "0f".repeat(16);
const DEVICE = vectors.device_key.public;
const PASS = vectors.passes[0].bytes;
const RECORD = { v: 1, pass: PASS, expires_at_ms: NOW + DAY, name: "bix", avatar_id: "42", avatar_hash: AVATAR };

test("sign-in is offered at audiomosh.party once it is live and on this machine, and the redirect is that origin's", () => {
  const party = "https://audiomosh.party/join/discord/";
  assert.equal(signin.redirectFor("https://audiomosh.party", "audiomosh.party", true), party);
  assert.equal(signin.redirectFor("https://audiomosh.party", "audiomosh.party", false), null);
  assert.equal(signin.redirectFor("http://localhost:8765", "localhost", false), "http://localhost:8765/join/discord/");
  assert.equal(signin.redirectFor("http://127.0.0.1:8080", "127.0.0.1", false), "http://127.0.0.1:8080/join/discord/");
  for (const [origin, host] of [
    ["https://oneeyeturner.github.io", "oneeyeturner.github.io"],
    ["http://audiomosh.party", "audiomosh.party"],
    ["https://audiomosh.party:8443", "audiomosh.party"],
    ["https://storybook.audiomosh.party", "storybook.audiomosh.party"],
    ["https://audiomosh.party.evil.example", "audiomosh.party.evil.example"],
    ["http://127.0.0.2:8765", "127.0.0.2"],
    ["null", ""],
  ]) {
    assert.equal(signin.redirectFor(origin, host, true), null, origin);
  }
});

test("the authorize address carries the state and the challenge, and no secret", () => {
  const url = new URL(signin.authorizeUrl("https://audiomosh.party/join/discord/", STATE, "c".repeat(43), "identify relationships.read"));
  assert.equal(url.origin + url.pathname, "https://discord.com/oauth2/authorize");
  assert.deepEqual([...url.searchParams], [
    ["response_type", "code"],
    ["client_id", "1579251998383939636"],
    ["redirect_uri", "https://audiomosh.party/join/discord/"],
    ["scope", "identify relationships.read"],
    ["state", STATE],
    ["code_challenge", "c".repeat(43)],
    ["code_challenge_method", "S256"],
  ]);
});

test("the state and the verifier are 32 random bytes in base64url, and the challenge is S256", async () => {
  const [a, b] = [signin.secret(), signin.secret()];
  assert.match(a, /^[A-Za-z0-9_-]{43}$/);
  assert.notEqual(a, b);
  assert.equal(await signin.challengeOf(a), createHash("sha256").update(a).digest("base64url"));
});

test("an answer counts only with the sign-in's own state", () => {
  assert.deepEqual(signin.answerFrom({ state: STATE, code: "abc.DEF_1~-" }, STATE), { code: "abc.DEF_1~-" });
  assert.deepEqual(signin.answerFrom({ state: STATE, error: "access_denied" }, STATE), { error: "access_denied" });
  for (const data of [
    null,
    undefined,
    "text",
    [STATE, "abc"],
    new (class Answer { state = STATE; code = "abc"; })(),
    { code: "abc" },
    { state: STATE },
    { state: STATE.slice(1), code: "abc" },
    { state: STATE + "x", code: "abc" },
    { state: STATE.toUpperCase(), code: "abc" },
    { state: [STATE], code: "abc" },
    { state: STATE, code: "" },
    { state: STATE, code: "a b" },
    { state: STATE, code: "a&client_secret=x" },
    { state: STATE, code: "a".repeat(513) },
    { state: STATE, code: 5 },
    { state: STATE, error: "<b>" },
    { state: STATE, error: "e".repeat(65), code: "abc" },
  ]) {
    assert.equal(signin.answerFrom(data, STATE), null, JSON.stringify(data));
  }
});

test("the callback page reads a code or an error beside a well formed state, and nothing else", () => {
  assert.deepEqual(answerIn(`?code=abc123&state=${STATE}`), { state: STATE, code: "abc123" });
  assert.deepEqual(answerIn(`?error=access_denied&state=${STATE}&code=abc`), { state: STATE, error: "access_denied" });
  for (const search of [
    "",
    "?code=abc",
    `?state=${STATE}`,
    `?state=${STATE.slice(1)}&code=abc`,
    `?state=${STATE}x&code=abc`,
    `?state=${"%3C".repeat(43)}&code=abc`,
    `?state=${STATE}&code=`,
    `?state=${STATE}&code=a%20b`,
    `?state=${STATE}&code=${"a".repeat(513)}`,
    `?state=${STATE}&error=%3Cscript%3E&code=abc`,
  ]) {
    assert.equal(answerIn(search), null, search);
  }
});

test("Discord's token answer is checked", () => {
  const good = { access_token: "tok.en-1", token_type: "Bearer", scope: "identify", expires_in: 604800 };
  assert.equal(signin.tokenFrom(good), "tok.en-1");
  assert.equal(signin.tokenFrom({ ...good, scope: "email identify" }), "tok.en-1");
  for (const bad of [
    null,
    [],
    {},
    { ...good, access_token: "" },
    { ...good, access_token: "a b" },
    { ...good, access_token: "a\r\nx: y" },
    { ...good, access_token: "é" },
    { ...good, access_token: "a".repeat(513) },
    { ...good, access_token: 5 },
    { ...good, token_type: "bearer" },
    { ...good, scope: "identifyx email" },
    { ...good, scope: ["identify"] },
    { error: "invalid_grant" },
  ]) {
    assert.equal(signin.tokenFrom(bad), null, JSON.stringify(bad));
  }
});

test("Discord's profile gives a cut name as text, and a picture only from a real hash", () => {
  const user = { id: "80351110224678912", username: "bix", global_name: "Bix", avatar: AVATAR };
  assert.deepEqual(signin.profileFrom(user), { name: "Bix", avatar: { id: user.id, hash: AVATAR } });
  assert.equal(signin.profileFrom({ ...user, global_name: null }).name, "bix");
  // HTML stays the name's own letters: the page only ever sets textContent.
  assert.equal(signin.profileFrom({ ...user, global_name: "<img src=x onerror=alert(1)>" }).name, "<img src=x onerror=alert(1)>");
  assert.equal(signin.profileFrom({ ...user, global_name: "x".repeat(5000) }).name, "x".repeat(64));
  assert.equal([...signin.profileFrom({ ...user, global_name: "\u{1F47D}".repeat(80) }).name].length, 64);
  for (const avatar of [null, 5, "javascript:alert(1)", "../../x", AVATAR + "/x", AVATAR.toUpperCase(), "0".repeat(31)]) {
    assert.equal(signin.profileFrom({ ...user, avatar }).avatar, null, String(avatar));
  }
  for (const bad of [null, {}, { ...user, id: 5 }, { ...user, id: "05" }, { ...user, id: "1".repeat(21) }, { ...user, id: "1/x" }, { id: "1" }, { id: "1", username: 5 }]) {
    assert.equal(signin.profileFrom(bad), null, JSON.stringify(bad));
  }
  assert.equal(signin.avatarUrl({ id: "42", hash: AVATAR }), `https://cdn.discordapp.com/avatars/42/${AVATAR}.png?size=64`);
});

test("the service's answer must be a pass for this key that is still to expire", () => {
  const good = { pass: PASS, expires_at_ms: NOW + 7 * DAY };
  assert.deepEqual(signin.passFrom(good, NOW, DEVICE), { pass: PASS, expiresAtMs: NOW + 7 * DAY });
  for (const bad of [
    null,
    { ...good, pass: PASS.slice(2) },
    { ...good, pass: PASS + "00" },
    { ...good, pass: PASS.toUpperCase() },
    { ...good, pass: "00" + PASS.slice(2) },
    { ...good, pass: PASS.slice(0, 34) + "02" + PASS.slice(36) },
    { ...good, expires_at_ms: NOW },
    { ...good, expires_at_ms: NOW + 7 * DAY + 5 * 60 * 1000 + 1 },
    { ...good, expires_at_ms: String(NOW + DAY) },
    { ...good, expires_at_ms: NOW + 0.5 },
    { ...good, expires_at_ms: 1e300 },
  ]) {
    assert.equal(signin.passFrom(bad, NOW, DEVICE), null, JSON.stringify(bad));
  }
  assert.equal(signin.passFrom(good, NOW, "0".repeat(64)), null, "a pass for another key");
});

test("the page signs the bytes the pass service checks", async () => {
  const seed = Buffer.from(vectors.device_key.seed, "hex");
  const { timestamp_ms, message, signature } = vectors.request;
  assert.equal(Buffer.from(signin.requestMessage(Buffer.from(DEVICE, "hex"), timestamp_ms)).toString("hex"), message);
  assert.deepEqual(await signin.passRequest("a-token", new Uint8Array(seed), timestamp_ms), {
    token: "a-token",
    device_key: DEVICE,
    timestamp_ms,
    signature,
  });
});

test("a stored sign-in is checked like anything else from outside", () => {
  const text = (changes) => JSON.stringify({ ...RECORD, ...changes });
  const read = (changes) => signin.readRecord(text(changes), NOW);
  const good = { pass: PASS, expiresAtMs: NOW + DAY, name: "bix", avatar: { id: "42", hash: AVATAR }, friendsScope: false };
  assert.deepEqual(read({}), good);
  assert.deepEqual(read({ avatar_id: null, avatar_hash: null }), { ...good, avatar: null });
  assert.deepEqual(signin.readRecord(signin.recordOf(good), NOW), good);
  // RECORD is what a script from before the friends list wrote, and a later script's extra fields
  // are left alone.
  assert.equal(read({ friends_scope: true }).friendsScope, true);
  assert.equal(read({ friends_scope: "yes" }).friendsScope, false);
  assert.deepEqual(read({ later: 1 }), good);
  for (const changes of [
    { v: 2 },
    { v: "1" },
    { pass: PASS.slice(2) },
    { pass: "0".repeat(284) },
    { expires_at_ms: NOW },
    { expires_at_ms: NOW - 1 },
    { expires_at_ms: NOW + 8 * DAY },
    { name: "" },
    { name: "x".repeat(65) },
    { name: 5 },
    { avatar_id: "javascript:alert(1)" },
    { avatar_id: null },
    { avatar_hash: null },
    { avatar_hash: "../../evil" },
  ]) {
    assert.equal(read(changes), null, JSON.stringify(changes));
  }
  for (const junk of ["", "junk", "null", "[]", "1", '"x"', "{}"]) assert.equal(signin.readRecord(junk, NOW), null, junk);
});

test("the sign-in scripts log nothing, and have no other way out", () => {
  for (const file of ["site/join/signin.js", "site/join/discord/callback.js", "web/www/listen.js"]) {
    const js = read(file);
    assert.doesNotMatch(js, /console\.|sessionStorage|indexedDB|cookie|innerHTML|sendBeacon|XMLHttpRequest|WebSocket|eval\(/, file);
  }
  assert.doesNotMatch(read("site/join/discord/callback.js"), /localStorage|fetch|import/);
  const stored = [...read("site/join/signin.js").matchAll(/store\.set\((\w+)/g)].map((m) => m[1]);
  assert.deepEqual([...new Set(stored)].sort(), ["FRIENDS", "IDENTITY", "SIGN_IN"]);
});

test("the callback page has the narrow policy, and only its own script", () => {
  const html = read("site/join/discord/index.html");
  const csp = /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(html)[1];
  assert.equal(csp, "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; form-action 'none'; base-uri 'none'");
  assert.match(html, /<meta name="referrer" content="no-referrer">/);
  assert.match(html, /<meta name="robots" content="noindex">/);
  assert.deepEqual([...html.matchAll(/<script[^>]*>/g)].map((m) => m[0]), ['<script src="callback.js" defer>']);
  assert.doesNotMatch(html, /\son[a-z]+=|<(form|iframe|object|embed|base)\b/i);
  const refs = [...html.matchAll(/\s(?:src|href)="([^"]*)"/g)].map((m) => m[1]);
  assert.deepEqual(refs.sort(), ["../icon.png", "../join.css", "callback.js"]);
});

// The rest runs signin.js itself on a page made of the few things it touches.

const tick = () => new Promise((r) => setTimeout(r, 5));

async function until(test) {
  for (let i = 0; i < 400 && !test(); i++) await tick();
  assert.ok(test(), "timed out");
}

/** An invite page at `origin`. `answers` stands in for the network, by URL. */
// The page with sign-in on, or with `live: false` switched off, whichever way the file ships.
const LIVE = /^  var LIVE = (?:true|false);$/m;
// With `hash`, join.js runs first on an invite page that has that fragment and `search`, as
// index.html loads the two scripts. Without it, the invite is taken as shown already.
function page({ origin = "https://audiomosh.party", kept = {}, answers = {}, popups = true, framed = false, keeps = true, live = true, hash, search = "", channels = true, subtle, missing = [] } = {}) {
  const elements = new Map();
  const element = (hidden = true) => {
    const listeners = {};
    const attributes = {};
    let own = "";
    const made = {
      hidden,
      disabled: false,
      children: [],
      // As a browser: the text of an element is its own, or that of all it holds.
      get textContent() { return made.children.length ? made.children.map((c) => (typeof c === "string" ? c : c.textContent)).join("") : own; },
      set textContent(value) { own = String(value); made.children = []; },
      append: (...nodes) => { made.children.push(...nodes); },
      replaceChildren: (...nodes) => { own = ""; made.children = nodes; },
      // join.js moves the "no invite" line for a broken link.
      parentNode: { insertBefore() {} },
      set src(value) { attributes.src = value; },
      getAttribute: (name) => attributes[name] ?? null,
      setAttribute: (name, value) => { attributes[name] = String(value); },
      addEventListener: (type, run) => { (listeners[type] ??= []).push(run); },
      // As a browser: a disabled button takes no press.
      click() { if (!this.disabled) for (const run of listeners.click ?? []) run(); },
      querySelector: () => null,
      querySelectorAll: () => [],
      attributes,
    };
    return made;
  };
  // `missing` are the parts a cached index.html from an earlier deploy does not have.
  const $ = (id) => {
    if (missing.includes(id)) return null;
    if (!elements.has(id)) elements.set(id, element());
    return elements.get(id);
  };
  $("invite").hidden = hash !== undefined;
  const world = { $, kept: { ...kept }, requests: [], popups: [], channel: null, listeners: {}, timers: [], contexts: [] };
  // listen.js as signin.js calls it. `rounds` holds each ask round, for the test to answer.
  world.rounds = [];
  world.opened = [];
  world.listener = {
    askFriends: (devices, friends, onView) => new Promise((done) => {
      world.rounds.push({
        devices: [...devices],
        friends: [...friends],
        say: (view) => onView(world.parse(JSON.stringify(view))),
        done: (result = { busy: false }) => done(world.parse(JSON.stringify(result))),
      });
    }),
    openFriend: async (friend) => { world.opened.push(friend); },
  };
  const url = new URL(origin);
  const window = {
    location: { origin: url.origin, hostname: url.hostname },
    open: () => {
      if (!popups) return null;
      const popup = { opener: window, at: null };
      popup.location = { replace: (to) => { popup.at = to; popup.openerWhenLeaving = popup.opener; } };
      world.popups.push(popup);
      return popup;
    },
    addEventListener: (type, run) => { world.listeners[type] = run; },
  };
  window.self = window;
  window.top = framed ? {} : window;
  window.location.hash = hash ?? "";
  window.location.search = search;
  window.location.pathname = "/join/";
  // The address bar, as far as the page has rewritten it.
  world.address = "/join/" + search + (hash ?? "");
  const context = vm.createContext({
    window,
    location: window.location,
    history: { replaceState: (state, title, to) => { world.address = to; window.location.hash = ""; } },
    navigator: { userAgent: "" },
    document: { getElementById: $, createElement: (tag) => Object.assign(element(false), { tagName: tag }), querySelector: () => null, querySelectorAll: () => [] },
    setTimeout: (run, ms) => { world.timers.push({ run, ms }); },
    AudioContext: class {
      constructor(options) {
        this.options = { ...options };
        world.contexts.push(this);
      }
      resume() { this.resumed = true; }
      close() { this.closed = true; }
    },
    localStorage: {
      getItem: (k) => (k in world.kept ? world.kept[k] : null),
      setItem: (k, v) => { if (keeps) world.kept[k] = String(v); },
      removeItem: (k) => { delete world.kept[k]; },
    },
    BroadcastChannel: channels ? class {
      constructor(name) {
        world.channel = this;
        this.name = name;
      }
    } : undefined,
    fetch: async (to, init) => {
      world.requests.push({ url: to, init });
      const answer = answers[to];
      if (!answer) throw new TypeError("Failed to fetch");
      const [status, body] = await answer(init);
      const text = typeof body === "string" ? body : JSON.stringify(body);
      return { ok: status < 300, status, json: async () => world.parse(text), text: async () => text };
    },
    crypto: subtle ? { subtle, getRandomValues: (a) => webcrypto.getRandomValues(a) } : webcrypto,
    URLSearchParams,
    TextEncoder,
    AbortSignal,
    btoa,
    atob,
  });
  // Values made inside the page's realm, as a browser hands a page its JSON and messages.
  world.parse = vm.runInContext("JSON.parse", context);
  world.say = (data) => world.channel.onmessage({ data: world.parse(JSON.stringify(data)) });
  if (hash !== undefined) vm.runInContext(read("site/join/join.js"), context);
  world.invited = !$("invite").hidden;
  const source = read("site/join/signin.js");
  assert.match(source, LIVE);
  vm.runInContext(source.replace(LIVE, `  var LIVE = ${live};`), context);
  world.moshPage = window.moshPage;
  world.moshPage.loadListener = async () => {
    if (!world.listener) throw new TypeError("Failed to fetch dynamically imported module");
    return world.listener;
  };
  world.record = (key) => (world.kept[key] === undefined ? undefined : JSON.parse(world.kept[key]));
  world.note = () => ($("friends-note").hidden ? "" : $("friends-note").textContent);
  /** The friends list as it reads: each row's lines, and "Listen" where it has the button. */
  world.rows = () => $("friends-list").children.map((row) => (row.children.some((c) => c.textContent === "Has AudioMosh open") ? row.textContent : row.children.map((c) => c.textContent)));
  world.listenButtons = () => $("friends-list").children.flatMap((row) => row.children.filter((c) => c.textContent === "Listen"));
  world.shows = () => ["discord-out", "discord-wait", "discord-user"].filter((id) => !$(id).hidden).join();
  world.failure = () => ($("discord-failure").hidden ? "" : $("discord-failure").textContent);
  world.ready = () => until(() => !$("discord").hidden);
  /** Presses sign in and gives the state Discord's window was sent with. */
  world.press = async (button = "discord-in") => {
    const before = world.popups.length;
    $(button).click();
    await until(() => world.popups[before]?.at);
    return new URL(world.popups[before].at).searchParams;
  };
  return world;
}

const TOKEN_URL = "https://discord.com/api/v10/oauth2/token";
const PROFILE_URL = "https://discord.com/api/v10/users/@me";
const RELATIONSHIPS_URL = "https://discord.com/api/v10/users/@me/relationships";
const PASS_URL = "https://api.audiomosh.party/v1/pass";
const DIRECTORY_URL = "https://api.audiomosh.party/v1/directory";
const REMOVE_URL = "https://api.audiomosh.party/v1/directory/remove";
const TOKEN = "made-up-access-token";
const WIDE = "identify relationships.read";
const ADA = "80351110224678912";
const BIX = "80351110224678913";
const CY = "80351110224678914";
const key = (n) => n.toString(16).padStart(2, "0").repeat(32);
const [ADA_PC, ADA_LAPTOP, BIX_PC, CY_PC] = [0xa1, 0xa2, 0xb1, 0xc1].map(key);
/** A pass for the device in `key` and the Discord id `account`, with a signature nobody checks. */
const passOf = (device, account = "42", salt = 0) =>
  PASS.slice(0, 44) + BigInt(account).toString(16).padStart(16, "0") + device + PASS.slice(124, 282) + salt.toString(16).padStart(2, "0");

const friend = (id, name, type = 1) => ({ type, user: { id, username: name.toLowerCase(), global_name: name } });
const RELATIONSHIPS = [friend(ADA, "Ada"), friend(BIX, "Bix"), friend(CY, "Cy"), friend("5", "Blocked", 2)];
const LISTED = { expires_at_ms: 1800662400000, friends: [{ id: ADA, devices: [ADA_PC, ADA_LAPTOP] }, { id: BIX, devices: [BIX_PC] }] };

/** Discord and the service. Each press gets a pass of its own, as each has its own time. */
function discord(expiresIn = 7 * DAY, { scope = WIDE, account = "42" } = {}) {
  let salt = 0;
  return {
    [TOKEN_URL]: () => [200, { access_token: TOKEN, token_type: "Bearer", scope }],
    [PROFILE_URL]: () => [200, { id: account, username: "bix", avatar: AVATAR }],
    [PASS_URL]: (init) => {
      const device = JSON.parse(init.body).device_key;
      return [200, { pass: passOf(device, account, ++salt), expires_at_ms: Date.now() + expiresIn }];
    },
    [RELATIONSHIPS_URL]: () => [200, RELATIONSHIPS],
    [DIRECTORY_URL]: () => [200, LISTED],
    [REMOVE_URL]: () => [200, { ok: true }],
  };
}

/** Presses `button` and answers Discord's window with a code. */
async function signsIn(world, button = "discord-in") {
  const query = await world.press(button);
  const before = world.requests.length;
  world.say({ state: query.get("state"), code: "c" });
  await until(() => world.shows() === "discord-user" || world.failure());
  await new Promise((r) => setTimeout(r, 20));
  return { query, asked: world.requests.slice(before).map((r) => r.url) };
}

const IDENTITY = "11".repeat(32);

test("signing in goes through Discord's window to a stored pass, and keeps no token", async () => {
  const world = page({ answers: discord(), kept: { "audiomosh.web.identity": IDENTITY } });
  await world.ready();
  assert.equal(world.shows(), "discord-out");
  assert.equal(world.moshPage.passBytes().length, 0);
  const query = await world.press();
  assert.equal(world.shows(), "discord-wait");
  assert.equal(world.popups[0].openerWhenLeaving, null, "Discord's page gets no opener");
  assert.equal(query.get("redirect_uri"), "https://audiomosh.party/join/discord/");
  assert.deepEqual(Object.keys(world.kept), ["audiomosh.web.identity"], "nothing is stored for the round trip");
  assert.equal(world.channel.name, "audiomosh.discord");

  world.say({ state: "x".repeat(43), code: "attacker" });
  world.say("junk");
  assert.equal(world.shows(), "discord-wait");
  assert.equal(world.requests.length, 0);

  world.say({ state: query.get("state"), code: "the-code" });
  world.say({ state: query.get("state"), code: "replayed" });
  await until(() => world.kept["audiomosh.web.friends"]);
  assert.deepEqual(world.requests.map((r) => r.url), [TOKEN_URL, PROFILE_URL, PASS_URL, RELATIONSHIPS_URL, DIRECTORY_URL]);
  for (const { init } of world.requests) {
    assert.deepEqual([init.credentials, init.referrerPolicy, init.redirect, init.cache], ["omit", "no-referrer", "error", "no-store"]);
    assert.ok(init.signal instanceof AbortSignal);
    assert.equal(init.keepalive, undefined, "only sign-out's removal outlives the tab");
  }
  const sent = new URLSearchParams(String(world.requests[0].init.body));
  assert.deepEqual([...sent.keys()], ["grant_type", "code", "client_id", "redirect_uri", "code_verifier"]);
  assert.equal(sent.get("code"), "the-code");
  assert.equal(createHash("sha256").update(sent.get("code_verifier")).digest("base64url"), query.get("code_challenge"));
  assert.equal(world.requests[1].init.headers.authorization, "Bearer " + TOKEN);
  assert.equal(world.requests[3].init.headers.authorization, "Bearer " + TOKEN);
  assert.equal(JSON.parse(world.requests[4].init.body).token, TOKEN);

  assert.equal(world.failure(), "");
  assert.equal(world.$("discord-name").textContent, "bix");
  assert.equal(world.$("discord-avatar").getAttribute("src"), `https://cdn.discordapp.com/avatars/42/${AVATAR}.png?size=64`);
  assert.equal(world.$("discord-renew").hidden, true);
  const record = JSON.parse(world.kept["audiomosh.web.discord"]);
  assert.deepEqual(Object.keys(record), ["v", "pass", "expires_at_ms", "name", "avatar_id", "avatar_hash", "friends_scope"]);
  assert.equal(record.friends_scope, true);
  assert.deepEqual(world.record("audiomosh.web.friends"), {
    v: 1,
    friends: [{ id: ADA, name: "Ada", devices: [ADA_PC, ADA_LAPTOP] }, { id: BIX, name: "Bix", devices: [BIX_PC] }],
  });
  assert.ok(!JSON.stringify(world.kept).includes(TOKEN));
  assert.equal(Buffer.from(world.moshPage.passBytes()).toString("hex"), record.pass);

  world.$("discord-signout").click();
  assert.equal(world.shows(), "discord-out");
  assert.deepEqual(world.kept, { "audiomosh.web.identity": IDENTITY });
  assert.equal(world.moshPage.passBytes().length, 0);
});

test("a refusal, a silent service and a wrong clock each say their own sentence", async () => {
  const failing = async (answers, message = { code: "c" }) => {
    const world = page({ answers });
    await world.ready();
    const query = await world.press();
    world.say({ state: query.get("state"), ...message });
    await until(() => world.failure());
    assert.equal(world.shows(), "discord-out");
    assert.equal(world.kept["audiomosh.web.discord"], undefined);
    return world.failure();
  };
  const failed = "Discord sign-in did not work. Try again.";
  assert.equal(await failing(discord(), { error: "access_denied" }), "Discord sign-in was cancelled.");
  // A rejected fetch is what the zone's rate limit looks like from a page.
  assert.equal(await failing({ ...discord(), [PASS_URL]: undefined }), "AudioMosh's sign-in service could not be reached. Try again in a minute.");
  assert.equal(await failing({ ...discord(), [PASS_URL]: () => [400, { error: "stale_timestamp" }] }), "Set this computer's clock, then sign in again.");
  assert.equal(await failing({ ...discord(), [PASS_URL]: () => [502, { error: "discord_unavailable" }] }), failed);
  assert.equal(await failing({ ...discord(), [PASS_URL]: () => [200, { pass: PASS, expires_at_ms: Date.now() + DAY }] }), failed, "a pass for another key");
  assert.equal(await failing({ ...discord(), [TOKEN_URL]: () => [400, { error: "invalid_grant" }] }), failed);
  assert.equal(await failing({ ...discord(), [PROFILE_URL]: undefined }), failed);
});

test("a blocked window, a browser that keeps nothing, and Cancel", async () => {
  const blocked = page({ popups: false });
  await blocked.ready();
  blocked.$("discord-in").click();
  assert.equal(blocked.failure(), "Your browser blocked the sign-in window. Allow pop-ups for this page, then try again.");
  assert.equal(blocked.shows(), "discord-out");

  const forgetful = page({ answers: discord(), keeps: false });
  await forgetful.ready();
  const query = await forgetful.press();
  forgetful.say({ state: query.get("state"), code: "c" });
  await until(() => forgetful.failure());
  assert.match(forgetful.failure(), /would not keep the sign-in/);

  const world = page({ answers: discord() });
  await world.ready();
  const first = await world.press();
  world.$("discord-cancel").click();
  assert.equal(world.shows(), "discord-out");
  world.say({ state: first.get("state"), code: "late" });
  assert.equal(world.requests.length, 0);
});

test("one sign-in at a time, and the listener reads where it stands", async () => {
  let release;
  const held = new Promise((r) => { release = r; });
  const answers = { ...discord(), [TOKEN_URL]: async () => { await held; return discord()[TOKEN_URL](); } };
  const world = page({ answers });
  await world.ready();
  const account = () => JSON.parse(JSON.stringify(world.moshPage.account()));
  const waiting = { kind: "waiting", line: "Waiting for Discord in the other window\u2026" };

  world.moshPage.signIn();
  assert.deepEqual(account(), { name: null, busy: waiting });
  assert.equal(world.$("discord-wait-text").textContent, waiting.line, "the row's line is the same one");
  world.moshPage.signIn();
  world.$("discord-in").click();
  assert.equal(world.popups.length, 1, "no second window while the first waits");

  world.moshPage.cancel();
  assert.deepEqual(account(), { name: null, busy: null });
  const query = await world.press();
  world.say({ state: query.get("state"), code: "c" });
  assert.deepEqual(account(), { name: null, busy: { kind: "finishing", line: "Signing in\u2026" } });
  assert.equal(world.$("discord-wait-text").textContent, "Signing in\u2026");
  world.moshPage.signIn();
  world.moshPage.cancel();
  assert.equal(world.popups.length, 2, "a press during the exchange does not drop it");
  release();
  await until(() => world.shows() === "discord-user");
  assert.deepEqual(account(), { name: "bix", busy: null });
});

test("with less than a day left, the row offers to sign in again, and keeps the pass meanwhile", async () => {
  const soon = Date.now() + DAY - 60000;
  const kept = { "audiomosh.web.identity": IDENTITY, "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: soon }) };
  const world = page({ answers: discord(), kept });
  await world.ready();
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.$("discord-renew").hidden, false);
  const query = await world.press("discord-renew");
  assert.equal(query.get("prompt"), null);
  assert.equal(query.get("scope"), "identify", "a renewal never widens what the record holds");
  assert.equal(world.moshPage.passBytes().length, 142);
  world.say({ state: query.get("state"), error: "access_denied" });
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.failure(), "Discord sign-in was cancelled.");
  const again = await world.press("discord-renew");
  world.say({ state: again.get("state"), code: "c" });
  await until(() => world.shows() === "discord-user");
  assert.equal(world.$("discord-renew").hidden, true);
});

test("an expired or broken record reads as signed out, and is deleted", async () => {
  for (const text of [JSON.stringify({ ...RECORD, expires_at_ms: Date.now() - 1 }), "junk"]) {
    const world = page({ kept: { "audiomosh.web.discord": text } });
    await world.ready();
    assert.equal(world.shows(), "discord-out");
    assert.equal(world.kept["audiomosh.web.discord"], undefined);
  }
});

test("another tab's sign out reaches the row", async () => {
  const world = page({ kept: { "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: Date.now() + 2 * DAY }) } });
  await world.ready();
  assert.equal(world.shows(), "discord-user");
  delete world.kept["audiomosh.web.discord"];
  world.listeners.storage();
  assert.equal(world.shows(), "discord-out");
});

test("the button does not show on the old address or in a frame, and the listener still has its key", async () => {
  for (const options of [{ origin: "https://oneeyeturner.github.io" }, { framed: true }]) {
    const world = page(options);
    for (let i = 0; i < 20; i++) await tick();
    assert.equal(world.$("discord").hidden, true, JSON.stringify(options));
    assert.equal(world.channel, null);
    assert.equal(world.moshPage.identity().length, 32);
    assert.match(world.kept["audiomosh.web.identity"], /^[0-9a-f]{64}$/);
  }
});

test("switched off, audiomosh.party and the old address offer no sign-in", async () => {
  for (const origin of ["https://audiomosh.party", "https://oneeyeturner.github.io"]) {
    const world = page({ origin, live: false });
    await new Promise((r) => setTimeout(r, 50));
    assert.equal(world.$("discord").hidden, true, origin);
    assert.equal(world.$("moved-row").hidden, true, origin);
  }
  const old = page({ origin: "https://oneeyeturner.github.io" });
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(old.$("discord").hidden, true);
  assert.equal(old.$("moved-row").hidden, false);
});

test("a Discord error that is no refusal by the friend is not called a cancel", async () => {
  const world = page();
  await world.ready();
  const query = await world.press("discord-in");
  world.say({ state: query.get("state"), error: "server_error" });
  assert.equal(world.failure(), "Discord sign-in did not work. Try again.");
});

test("the listener hands the page's key and pass to the join", () => {
  assert.match(read("web/www/listen.js"), /identity\(\),\s*passBytes\(\),/);
});

const TICKET = "mosh2" + "abcdefghijklmnopqrstuvwxyz234567".repeat(3);
const signedIn = () => ({ "audiomosh.web.identity": IDENTITY, "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: Date.now() + 2 * DAY }) });
const settle = () => new Promise((r) => setTimeout(r, 50));

/** Which of the row's parts for a signed-out visitor show, and the button's style. */
function row(world) {
  const shown = ["discord-first", "discord-lead", "discord-why", "discord-next"].filter((id) => !world.$(id).hidden);
  return { shown: shown.join(), button: world.$("discord-in").className };
}

test("join.js shows the invite before signin.js reads it, and both are deferred in that order", async () => {
  const scripts = [...read("site/join/index.html").matchAll(/<script [^>]*>/g)].map((m) => m[0]);
  assert.deepEqual(scripts, ['<script src="join.js" defer>', '<script src="signin.js" defer>']);
  for (const search of ["", "?signin"]) {
    const world = page({ hash: "#" + TICKET, search });
    assert.equal(world.invited, true, search);
    await world.ready();
    assert.equal(world.shows(), "discord-out", search);
  }
  for (const hash of ["", "#" + TICKET + "&signin", "#junk"]) {
    const world = page({ hash });
    assert.equal(world.invited, false, hash);
    await world.ready();
    assert.equal(world.shows(), "discord-out", hash);
    // The row moves out of the hidden invite, under its own label.
    assert.deepEqual(world.$("home").children, [world.$("discord"), world.$("discord-unable")], hash);
    assert.equal(world.$("discord-in").textContent, "Sign in with Discord to see friends' rooms");
    assert.equal(world.$("discord-lead").hidden, true);
    assert.equal(world.$("discord-shares").textContent, signin.sharing);
    assert.equal(world.$("friends").hidden, true);
    assert.deepEqual(world.requests, []);
  }
});

test("?signin in the query says the visitor came to sign in, and leaves the address bar", () => {
  for (const [search, arrival, scheme, address] of [
    ["", null, "audiomosh", "/join/"],
    ["?signin", "sign-in", "audiomosh", "/join/"],
    ["?signin=1", "sign-in", "audiomosh", "/join/"],
    ["?dev", null, "audiomosh-dev", "/join/?dev"],
    ["?dev&signin", "sign-in", "audiomosh-dev", "/join/?dev"],
    ["?signin&dev", "sign-in", "audiomosh-dev", "/join/?dev"],
    // The listener reads a local test relay from the query, so the rest of it stays.
    ["?relay=https://localhost:3443/&signin", "sign-in", "audiomosh", "/join/?relay=https://localhost:3443/"],
    ["?signing", null, "audiomosh", "/join/?signing"],
  ]) {
    const world = page({ hash: "#" + TICKET, search });
    assert.equal(world.$("invite").getAttribute("data-arrival"), arrival, search);
    assert.equal(world.$("open").href, scheme + "://join/" + TICKET, search);
    assert.equal(world.address, address, search);
  }
});

// The app writes its links to the old address. The link from there is one that an older copy of the
// page and the app's join box take too: both want nothing but the ticket after "#".
test("the old address links the same invite at audiomosh.party, marked in the query", () => {
  for (const [search, mark] of [["", "?signin"], ["?dev", "?dev&signin"]]) {
    const old = page({ origin: "https://oneeyeturner.github.io", hash: "#" + TICKET, search });
    const link = old.$("moved").href;
    assert.equal(link, "https://audiomosh.party/join/" + mark + "#" + TICKET);
    const there = page({ hash: new URL(link).hash, search: new URL(link).search });
    assert.equal(there.$("invite").getAttribute("data-arrival"), "sign-in");
    assert.equal(there.$("open").href, old.$("open").href);
  }
});

test("a plain arrival leads with what sign-in gets, on a button that is not the page's first", async () => {
  const world = page({ hash: "#" + TICKET, answers: discord() });
  await world.ready();
  assert.equal(world.$("invite").getAttribute("data-arrival"), null);
  assert.deepEqual(row(world), { shown: "discord-lead", button: "btn quiet" });
  const query = await world.press();
  world.say({ state: query.get("state"), code: "c" });
  await until(() => world.shows() === "discord-user");
  assert.equal(world.$("discord-next").hidden, true);
});

test("an arrival to sign in puts sign-in first, then points at Listen until it is pressed", async () => {
  const world = page({ hash: "#" + TICKET, search: "?signin", answers: discord() });
  assert.equal(world.$("invite").getAttribute("data-arrival"), "sign-in");
  await world.ready();
  assert.deepEqual(row(world), { shown: "discord-first,discord-why", button: "btn" });
  const query = await world.press();
  world.say({ state: query.get("state"), code: "c" });
  await until(() => world.shows() === "discord-user");
  assert.equal(world.$("discord-next").hidden, false);
  world.$("listen").click();
  assert.equal(world.$("discord-next").hidden, true);
  // Signed out again after Listen, the row is as any visitor's.
  world.$("discord-signout").click();
  assert.deepEqual(row(world), { shown: "discord-lead", button: "btn quiet" });
});

test("arriving to sign in, already signed in, points at Listen", async () => {
  const world = page({ hash: "#" + TICKET, search: "?signin", kept: signedIn() });
  await world.ready();
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.$("discord-next").hidden, false);
});

test("a browser that cannot sign in says what it lacks, where the row would be", async () => {
  const noEd25519 = { importKey: async () => { throw new Error("NotSupportedError"); } };
  const noChannel = "Update your browser to sign in with Discord. This one lacks BroadcastChannel.";
  const noCurve = "Update your browser to sign in with Discord. This one lacks Ed25519 in Web Crypto.";
  for (const [options, sentence] of [[{ channels: false }, noChannel], [{ subtle: noEd25519 }, noCurve]]) {
    const world = page({ ...options, hash: "#" + TICKET });
    await until(() => !world.$("discord-unable").hidden);
    assert.equal(world.$("discord-unable").textContent, sentence);
    assert.equal(world.$("discord").hidden, true);
    assert.equal(world.moshPage.account(), null);
    // Listening needs none of it.
    assert.equal(world.moshPage.identity().length, 32);
  }
  // Where sign-in is not offered at all, there is nothing to say.
  for (const options of [{ origin: "https://oneeyeturner.github.io" }, { framed: true }, { live: false }]) {
    const world = page({ ...options, channels: false, hash: "#" + TICKET });
    await settle();
    assert.equal(world.$("discord-unable").hidden, true, JSON.stringify(options));
  }
  const able = page({ hash: "#" + TICKET });
  await able.ready();
  assert.equal(able.$("discord-unable").hidden, true);
});

test("a page back from the back/forward cache shows the sign-in as it is now", async () => {
  const world = page({ kept: signedIn() });
  await world.ready();
  delete world.kept["audiomosh.web.discord"];
  assert.equal(world.shows(), "discord-user");
  world.listeners.pageshow({ persisted: true });
  assert.equal(world.shows(), "discord-out");
  Object.assign(world.kept, signedIn());
  world.listeners.pageshow({ persisted: true });
  assert.equal(world.shows(), "discord-user");
});

test("the listener reads the sign-in through window.moshPage: account, signIn and onChange", async () => {
  const world = page({ answers: discord() });
  assert.equal(world.moshPage.account(), null, "not offered until the row is");
  await world.ready();
  assert.deepEqual({ ...world.moshPage.account() }, { name: null, busy: null });
  const seen = [];
  world.moshPage.onChange = () => seen.push(world.moshPage.account().name);
  world.moshPage.signIn();
  assert.equal(world.popups.length, 1, "the window opens inside the call, so inside the click");
  await until(() => world.popups[0].at);
  world.say({ state: new URL(world.popups[0].at).searchParams.get("state"), code: "c" });
  await until(() => world.shows() === "discord-user");
  assert.equal(seen.at(-1), "bix");
  assert.equal(seen[0], null);
  world.$("discord-signout").click();
  assert.equal(seen.at(-1), null);

  const js = read("web/www/listen.js");
  assert.doesNotMatch(js, /\$\('discord/, "the row is signin.js's alone");
  assert.match(js, /addEventListener\('click', \(\) => page\.signIn\(\)\)/);
});

/** web/www/listen.js itself, beside a stand-in for the built listener, on a page of the few things
 * it touches. `joins` holds one entry for each Listener.join, for the test to answer. */
async function listener(account, { oldPage = false, oldScript = false, locks, storedName = "web tester" } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mosh-listen-"));
  fs.writeFileSync(path.join(dir, "package.json"), '{"type":"module"}');
  fs.copyFileSync(path.join(ROOT, "web/www/listen.js"), path.join(dir, "listen.js"));
  fs.writeFileSync(path.join(dir, "mosh_listener.js"), "export default async function init() { globalThis.inits.push(1); }\nexport const Listener = globalThis.FakeListener;\nexport const Lobby = globalThis.FakeLobby;\n");
  const elements = new Map();
  const $ = (id) => {
    if (oldPage && !OLD_PAGE_IDS.includes(id)) return null;
    if (!elements.has(id)) {
      const listeners = {};
      elements.set(id, {
        hidden: true,
        textContent: "",
        value: "",
        style: {},
        focus() {},
        addEventListener: (type, run) => { listeners[type] = run; },
        click: () => listeners.click(),
      });
    }
    return elements.get(id);
  };
  const world = { $, joins: [], players: [], contexts: 0, account, signIns: 0, cancels: 0, asks: [], inits: [], closed: 0 };
  const moshPage = {
    store: { get: () => storedName, set: () => {} },
    identity: () => new Uint8Array(32),
    passBytes: () => new Uint8Array(world.account?.name ? 142 : 0),
    account: () => world.account,
    signIn: () => { world.signIns++; },
    cancel: () => { world.cancels++; },
    onChange: null,
  };
  if (oldScript) for (const name of ["account", "signIn", "cancel", "onChange"]) delete moshPage[name];
  world.change = (next) => {
    world.account = next;
    moshPage.onChange();
  };
  const globals = {
    window: { moshPage, addEventListener: () => {} },
    document: { getElementById: $ },
    location: { hostname: "audiomosh.party", search: "" },
    AudioDecoder: { isConfigSupported: async () => ({ supported: true }) },
    AudioContext: class {
      constructor() {
        world.contexts++;
        this.audioWorklet = { addModule: async () => {} };
        this.destination = {};
      }
      resume() {}
      close() { world.closed++; }
    },
    AudioWorkletNode: class {
      constructor() {
        this.port = { postMessage: (m) => { if (m.type === "init") queueMicrotask(() => this.port.onmessage({ data: { type: "ready", bufferMs: 40 } })); } };
      }
      connect() {
        world.players.push(this);
      }
      disconnect() {
        this.disconnected = true;
      }
    },
    fetch: async () => ({ ok: true, arrayBuffer: async () => new ArrayBuffer(0) }),
    inits: world.inits,
    FakeLobby: class {
      ask(key, pass, devices, friends, relays, onView, cancelled) {
        return new Promise((done) => {
          const ask = { devices, friends, view: onView, done, cancelled: false };
          world.asks.push(ask);
          cancelled.then(() => {
            ask.cancelled = true;
            done();
          });
        });
      }
    },
    FakeListener: {
      default_relays: () => [],
      join_friend: (host, ...rest) => globalThis.FakeListener.join(host, ...rest),
      join: (ticket, name, key, pass, relays, onEvent, onAudio, cancelled) => new Promise((resolve, reject) => {
        const join = { ticket, name, passed: pass.length, event: onEvent, audio: onAudio, left: false };
        world.joins.push(join);
        cancelled.then(() => {
          join.left = true;
          // The built listener says "left" only once its connection has closed. With `slowClose`,
          // the test says when that is.
          join.close = () => {
            onEvent({ type: "ended", reason: "left", again: true });
            reject(new Error("left"));
          };
          if (!world.slowClose) join.close();
        });
      }),
    },
  };
  if (locks) globals.navigator = { locks };
  const before = Object.fromEntries(Object.keys(globals).map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  for (const [k, value] of Object.entries(globals)) Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
  world.close = () => {
    for (const [k, descriptor] of Object.entries(before)) {
      if (descriptor) Object.defineProperty(globalThis, k, descriptor);
      else delete globalThis[k];
    }
    fs.rmSync(dir, { recursive: true, force: true });
  };
  world.module = await import(pathToFileURL(path.join(dir, "listen.js")).href);
  world.counters = globals.window.moshListen;
  if (!world.friendOnly) await world.module.open(TICKET);
  world.press = async () => {
    const at = world.joins.length;
    $("join-button").click();
    await until(() => world.joins.length > at);
    return world.joins[at];
  };
  // What the waiting screen's offer holds: its button, or the sign-in under way.
  world.offered = () => ({
    button: !$("knock-signin-button").hidden,
    line: $("knock-wait").hidden ? null : $("knock-wait-text").textContent,
    cancel: !$("knock-wait").hidden && !$("knock-cancel").hidden,
  });
  world.shown = () => ({
    status: $("status").textContent,
    account: $("account").hidden ? null : $("account").textContent,
    offer: !$("knock-signin").hidden,
  });
  return world;
}

// The ids of the invite page as it was deployed before this listen.js, where join.js and signin.js
// gave window.moshPage no more than store, identity and passBytes.
const OLD_PAGE_IDS = [
  "invite", "open", "listen", "moved-row", "moved", "discord", "discord-out", "discord-in",
  "discord-wait", "discord-wait-text", "discord-cancel", "discord-user", "discord-avatar",
  "discord-name", "discord-renew", "discord-signout", "discord-failure", "player", "join", "name",
  "join-button", "status", "room", "host", "stage", "volume", "level", "leave", "none", "get", "list",
];

const room = (verified) => ({ type: "room", host: 0, me: 1, members: [{ idx: 0, name: "host" }, { idx: 1, name: "web tester", verified }], stage: [] });
const WAITING = "Waiting for the host to let you in\u2026";

test("a signed-out knock offers sign-in, and signing in knocks again with the pass", async () => {
  const world = await listener({ name: null });
  try {
    assert.deepEqual(world.shown(), { status: "", account: "Not signed in with Discord.", offer: false });
    const first = await world.press();
    assert.equal(first.passed, 0);
    first.event({ type: "knocking" });
    assert.deepEqual(world.shown(), { status: WAITING, account: "Not signed in with Discord.", offer: true });
    world.$("knock-signin-button").click();
    assert.equal(world.signIns, 1);
    // Cancelled or failed: nothing changes.
    world.change({ name: null });
    assert.equal(first.left, false);
    assert.equal(world.shown().offer, true);

    world.change({ name: "Webby" });
    assert.deepEqual(world.shown(), { status: "Signed in. Joining again\u2026", account: "Signed in as Webby.", offer: false });
    await until(() => world.joins.length === 2);
    const second = world.joins[1];
    assert.equal(first.left, true, "the first knock was left before the second");
    assert.equal(second.passed, 142);
    assert.equal(second.name, "web tester");
    assert.equal(world.contexts, 1, "the second join plays in the first press's AudioContext");
    // Not this host's friend: it waits again, with nothing extra, and tries no third time.
    second.event({ type: "knocking" });
    world.change({ name: "Webby" });
    assert.deepEqual(world.shown(), { status: WAITING, account: "Signed in as Webby.", offer: false });
    assert.equal(world.joins.length, 2);
  } finally {
    world.close();
  }
});

test("while a sign-in is under way, the waiting screen shows it in place of its button", async () => {
  const world = await listener({ name: null, busy: null });
  try {
    const first = await world.press();
    first.event({ type: "knocking" });
    assert.deepEqual(world.offered(), { button: true, line: null, cancel: false });
    world.change({ name: null, busy: { kind: "waiting", line: "the line while waiting" } });
    assert.equal(world.shown().offer, true);
    assert.deepEqual(world.offered(), { button: false, line: "the line while waiting", cancel: true });
    world.$("knock-cancel").click();
    assert.equal(world.cancels, 1);
    world.change({ name: null, busy: { kind: "finishing", line: "the line while finishing" } });
    assert.deepEqual(world.offered(), { button: false, line: "the line while finishing", cancel: false });
    world.change({ name: null, busy: null });
    assert.deepEqual(world.offered(), { button: true, line: null, cancel: false });
  } finally {
    world.close();
  }
});

test("the second join waits for the first to close, and nothing of the first is heard after", async () => {
  const world = await listener({ name: null, busy: null });
  try {
    world.slowClose = true;
    const first = await world.press();
    first.event({ type: "knocking" });
    first.audio("a".repeat(64), 1, new Uint8Array(1));
    assert.equal(world.counters.frames, 1);
    world.change({ name: "Webby", busy: null });
    await settle();
    assert.equal(world.joins.length, 1, "the host still has the first knock");
    assert.equal(world.players[0].disconnected, true, "the first player is off the speakers");
    assert.equal(world.players[0].port.onmessage, null);
    // What the first connection still says while it closes changes nothing.
    first.event(room(true));
    first.event({ type: "searching" });
    first.audio("a".repeat(64), 2, new Uint8Array(1));
    assert.equal(world.shown().status, "Signed in. Joining again\u2026");
    assert.equal(world.$("room").hidden, true);
    assert.equal(world.counters.frames, 0);
    first.close();
    await until(() => world.joins.length === 2);
    assert.equal(world.players.length, 2);
    assert.equal(world.players[1].disconnected, undefined);
  } finally {
    world.close();
  }
});

test("only a knock that is still waiting is made again", async () => {
  const signIn = async (world) => {
    world.change({ name: "Webby", busy: null });
    await settle();
  };
  for (const [when, before, status] of [
    ["not yet asked to wait", async () => {}, "Connecting\u2026"],
    ["walked in without a knock", async (world, join) => join.event(room(false)), "You are in the room."],
    ["let in after the knock", async (world, join) => {
      join.event({ type: "knocking" });
      join.event(room(false));
    }, "You are in the room."],
    ["denied", async (world, join) => {
      join.event({ type: "knocking" });
      join.event({ type: "ended", reason: "not-admitted", again: true });
    }, "The host did not let you in."],
    ["left", async (world, join) => {
      join.event({ type: "knocking" });
      world.$("leave").click();
      await until(() => world.shown().status === "You left the room.");
    }, "You left the room."],
  ]) {
    const world = await listener({ name: null, busy: null });
    try {
      await before(world, await world.press());
      await signIn(world);
      assert.equal(world.joins.length, 1, when);
      assert.equal(world.shown().status, status, when);
      assert.equal(world.shown().offer, false, when);
    } finally {
      world.close();
    }
  }
});

test("Leave counts from the press: a sign-in finishing while the knock closes joins nothing", async () => {
  const world = await listener({ name: null, busy: null });
  try {
    world.slowClose = true;
    const first = await world.press();
    first.event({ type: "knocking" });
    world.change({ name: null, busy: { kind: "finishing", line: "Signing in\u2026" } });
    world.$("leave").click();
    assert.equal(world.shown().offer, false, "the offer goes with the press");
    // The host's news can still arrive before the connection has closed.
    first.event({ type: "knocking" });
    world.change({ name: "Webby", busy: null });
    await settle();
    first.close();
    await settle();
    assert.equal(world.joins.length, 1);
    assert.equal(world.shown().status, "You left the room.");
    assert.equal(world.shown().account, "Signed in as Webby.");
  } finally {
    world.close();
  }
});

test("a sign-in that lands before the knock does is used as soon as the host asks", async () => {
  const world = await listener({ name: null });
  try {
    const first = await world.press();
    world.change({ name: "Webby" });
    assert.equal(world.joins.length, 1, "no knock yet, so nothing to make again");
    first.event({ type: "knocking" });
    await until(() => world.joins.length === 2);
    assert.equal(world.joins[1].passed, 142);
  } finally {
    world.close();
  }
});

test("a knock made signed in is left to wait, and a room's line never says more than the host did", async () => {
  const world = await listener({ name: "Webby" });
  try {
    const join = await world.press();
    join.event({ type: "knocking" });
    assert.deepEqual(world.shown(), { status: WAITING, account: "Signed in as Webby.", offer: false });
    world.change({ name: null });
    assert.equal(world.shown().offer, false);
    join.event(room(true));
    assert.equal(world.shown().account, "Signed out of Discord. This host shows you as signed in until you leave.");
    assert.equal(world.$("host").textContent, "host is hosting. Signed in with Discord.");
    join.event(room(false));
    assert.equal(world.shown().account, "Not signed in with Discord.");
    world.change({ name: "Webby" });
    // This visit showed a pass, so joining again would show the host nothing new.
    assert.equal(world.shown().account, "Signed in as Webby. This host has not checked it.");
    assert.equal(world.$("host").textContent, "host is hosting.");
    join.event(room(true));
    assert.equal(world.shown().account, "Signed in as Webby.");
    assert.equal(world.joins.length, 1);
    world.$("leave").click();
    await until(() => world.shown().status === "You left the room.");
    assert.equal(world.shown().account, "Signed in as Webby.");
  } finally {
    world.close();
  }
});

test("signed in after walking in, the line says how to use the sign-in", async () => {
  const world = await listener({ name: null, busy: null });
  try {
    const join = await world.press();
    join.event(room(false));
    world.change({ name: "Webby", busy: null });
    assert.equal(world.shown().account, "Signed in as Webby. This host has not checked it. Discord friends can leave and join again to use it.");
  } finally {
    world.close();
  }
});

test("where sign-in is not offered, the player says nothing about it", async () => {
  const world = await listener(null);
  try {
    const join = await world.press();
    join.event({ type: "knocking" });
    assert.deepEqual(world.shown(), { status: WAITING, account: null, offer: false });
    join.event(room(false));
    assert.equal(world.shown().account, null);
  } finally {
    world.close();
  }
});

// The listener is fetched at the press, so a tab open across a deploy, or a cache, can give a new
// listen.js an older page or an older signin.js.
test("a browser without BroadcastChannel or Web Locks still listens", async () => {
  const before = globalThis.BroadcastChannel;
  globalThis.BroadcastChannel = undefined;
  const world = await listener(null);
  try {
    const join = await world.press();
    join.event(room(false));
    assert.equal(world.shown().status, "You are in the room.");
  } finally {
    world.close();
    globalThis.BroadcastChannel = before;
  }
});

test("with an older page or an older signin.js, there is no offer, and listening works as before", async () => {
  for (const older of [{ oldPage: true, oldScript: true }, { oldPage: true }, { oldScript: true }]) {
    const world = await listener({ name: null, busy: null }, older);
    try {
      const join = await world.press();
      join.event({ type: "knocking" });
      assert.equal(world.$("status").textContent, WAITING, JSON.stringify(older));
      join.event(room(false));
      assert.equal(world.$("status").textContent, "You are in the room.", JSON.stringify(older));
      assert.equal(world.$("host").textContent, "host is hosting.");
      world.$("leave").click();
      await until(() => world.$("status").textContent === "You left the room.");
      assert.equal(world.$("join").hidden, false);
      assert.equal(world.joins.length, 1);
    } finally {
      world.close();
    }
  }
});

// The friends list (docs/design/friend-directory.md, The web page).

test("the sentence about what signing in shares is the design's, and stands by every control that asks for the list", async () => {
  const design = read("docs/design/friend-directory.md");
  const copy = /The copy, signed out, replacing[^\n]*\n\n> (.*)\n/.exec(design)[1];
  assert.equal(signin.sharing, copy);
  const world = page({ answers: discord() });
  await world.ready();
  for (const id of ["discord-shares", "knock-shares", "see-shares", "find-shares", "renew-shares"]) {
    assert.equal(world.$(id).textContent, copy, id);
  }
});

test("every sign-in asks for the friends list, but a renewal that never had it", async () => {
  const soon = Date.now() + DAY - 60000;
  const kept = (scope) => ({
    "audiomosh.web.identity": IDENTITY,
    "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: soon, friends_scope: scope }),
  });
  const asks = async (button, options) => {
    const world = page(options);
    await world.ready();
    return (await world.press(button)).get("scope");
  };
  assert.equal(await asks("discord-in"), WIDE);
  assert.equal(await asks("see-friends", { kept: kept(false) }), WIDE);
  assert.equal(await asks("find-friends", { kept: kept(true) }), WIDE);
  assert.equal(await asks("discord-renew", { kept: kept(true) }), WIDE);
  assert.equal(await asks("discord-renew", { kept: kept(false) }), "identify");
  // The listener's button is the same one entry, whatever it hands the call.
  const world = page();
  await world.ready();
  world.moshPage.signIn({ type: "click" });
  await until(() => world.popups[0].at);
  assert.equal(new URL(world.popups[0].at).searchParams.get("scope"), WIDE);
});

test("the renewal's sentence shows with it only where it asks for the list", async () => {
  for (const scope of [true, false]) {
    const record = { ...RECORD, expires_at_ms: Date.now() + DAY - 60000, friends_scope: scope };
    const world = page({ kept: { "audiomosh.web.discord": JSON.stringify(record) } });
    await world.ready();
    assert.equal(world.$("renew-shares").hidden, !scope);
  }
});

test("Discord refusing the friends list is said, and the next press leaves it out", async () => {
  const world = page({ answers: discord(7 * DAY, { scope: "identify" }) });
  await world.ready();
  const query = await world.press();
  assert.equal(query.get("scope"), WIDE);
  world.say({ state: query.get("state"), error: "invalid_scope" });
  assert.equal(world.failure(), "Discord did not share your friends list. Sign in again to go on without it.");
  assert.equal(world.shows(), "discord-out");
  assert.equal(world.requests.length, 0);
  const { query: second } = await signsIn(world);
  assert.equal(second.get("scope"), "identify");
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.record("audiomosh.web.discord").friends_scope, false);
  // Asking again in this page would ask for identify alone, so the friends' part says why in place
  // of its buttons.
  assert.equal(world.$("friends").hidden, false);
  assert.equal(world.$("friends-see").hidden, true);
  assert.equal(world.$("friends-more").hidden, true);
  assert.equal(world.note(), "Discord did not share your friends list. Sign in again to go on without it.");
  // For as long as the page is open, and refused without the list it is an error like any other.
  world.moshPage.signIn();
  await until(() => world.popups[2]?.at);
  const third = new URL(world.popups[2].at).searchParams;
  assert.equal(third.get("scope"), "identify");
  world.say({ state: third.get("state"), error: "invalid_scope" });
  assert.equal(world.failure(), "Discord sign-in did not work. Try again.");
});

test("signed in, a refusal of the friends list takes the offer's place, and says so once", async () => {
  const world = page({ kept: signedIn() });
  await world.ready();
  assert.equal(world.$("friends-see").hidden, false);
  const query = await world.press("see-friends");
  world.say({ state: query.get("state"), error: "invalid_scope" });
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.$("friends-see").hidden, true);
  assert.equal(world.$("friends-more").hidden, true);
  assert.equal(world.note(), "Discord did not share your friends list. Sign in again to go on without it.");
  assert.equal(world.failure(), "", "not said a second time in the row");
});

test("granted identify alone, the page signs in, reads no list and offers it", async () => {
  const world = page({ answers: discord(7 * DAY, { scope: "identify" }), kept: { "audiomosh.web.identity": IDENTITY } });
  await world.ready();
  const { asked } = await signsIn(world);
  assert.deepEqual(asked, [TOKEN_URL, PROFILE_URL, PASS_URL], "nothing is filed and no list is read");
  assert.equal(world.record("audiomosh.web.discord").friends_scope, false);
  assert.equal(world.kept["audiomosh.web.friends"], undefined);
  assert.equal(world.$("friends").hidden, false);
  assert.equal(world.$("friends-see").hidden, false);
  assert.equal(world.$("friends-more").hidden, true);
  assert.equal(world.note(), "");
  assert.equal(world.rounds.length, 0);
});

test("a record an older script wrote reads as signed in, and is offered the list", async () => {
  const world = page({ kept: signedIn() });
  await world.ready();
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.$("friends-see").hidden, false);
});

test("a browser that keeps nothing files nothing in the directory", async () => {
  const world = page({ answers: discord(), keeps: false });
  await world.ready();
  const { asked } = await signsIn(world);
  assert.match(world.failure(), /would not keep the sign-in/);
  assert.deepEqual(asked, [TOKEN_URL, PROFILE_URL, PASS_URL]);
  // A full storage that still holds the sign-in from before does not count either.
  const full = page({ answers: discord(), keeps: false, kept: signedIn() });
  await full.ready();
  const second = await signsIn(full, "see-friends");
  assert.deepEqual(second.asked, [TOKEN_URL, PROFILE_URL, PASS_URL]);
});

test("a friends list that cannot be read leaves the visitor signed in", async () => {
  const notRead = "Your friends list could not be read. Press Find new friends to try again.";
  for (const [url, answer] of [
    [DIRECTORY_URL, () => [429, { error: "slow_down" }]],
    [DIRECTORY_URL, () => [200, "<html>"]],
    [DIRECTORY_URL, () => [200, { expires_at_ms: 1, friends: [], pad: "x".repeat(64 * 1024) }]],
    // A rate-limited answer has no CORS header, so the fetch fails.
    [DIRECTORY_URL, undefined],
    [RELATIONSHIPS_URL, () => [403, {}]],
    [RELATIONSHIPS_URL, () => [200, {}]],
  ]) {
    const world = page({ answers: { ...discord(), [url]: answer } });
    await world.ready();
    await signsIn(world);
    assert.equal(world.shows(), "discord-user", url);
    assert.equal(world.failure(), "", url);
    assert.equal(world.note(), notRead, url);
    assert.equal(world.kept["audiomosh.web.friends"], undefined, url);
    assert.equal(world.$("friends-more").hidden, false);
    assert.equal(world.$("look-again").hidden, true);
  }
  const none = page({ answers: { ...discord(), [DIRECTORY_URL]: () => [200, { expires_at_ms: 1, friends: [] }] } });
  await none.ready();
  await signsIn(none);
  assert.equal(none.note(), "None of your Discord friends is signed in to AudioMosh yet.");
  assert.deepEqual(none.record("audiomosh.web.friends"), { v: 1, friends: [] });
  assert.equal(none.rounds.length, 0);
});

test("another account's friends go at once, the same account's stay until a new list comes", async () => {
  const list = JSON.stringify({ v: 1, friends: [{ id: CY, name: "Cy", devices: [CY_PC] }] });
  const kept = () => ({
    "audiomosh.web.identity": IDENTITY,
    "audiomosh.web.discord": JSON.stringify({ ...RECORD, pass: passOf(DEVICE, "42"), expires_at_ms: Date.now() + DAY, friends_scope: true }),
    "audiomosh.web.friends": list,
  });
  const failing = (account) => ({ ...discord(7 * DAY, { account }), [DIRECTORY_URL]: undefined });
  const notRead = "Your friends list could not be read. Press Find new friends to try again.";
  for (const [account, stays] of [["42", true], ["43", false]]) {
    const world = page({ answers: failing(account), kept: kept() });
    await world.ready();
    await signsIn(world, "find-friends");
    assert.equal(world.kept["audiomosh.web.friends"], stays ? list : undefined, account);
    // Said too where the old list still shows, or the press would seem to have found nobody new.
    assert.equal(world.note(), notRead, account);
  }
  // And one that Discord no longer grants the list goes too.
  const world = page({ answers: discord(7 * DAY, { scope: "identify" }), kept: kept() });
  await world.ready();
  await signsIn(world, "find-friends");
  assert.equal(world.kept["audiomosh.web.friends"], undefined);
});

test("the friends record lives only beside a sign-in that is in date", async () => {
  const list = JSON.stringify({ v: 1, friends: [{ id: ADA, name: "Ada", devices: [ADA_PC] }] });
  const expired = JSON.stringify({ ...RECORD, expires_at_ms: Date.now() - 1, friends_scope: true });
  for (const sign of [undefined, expired, "junk"]) {
    const world = page({ kept: { "audiomosh.web.friends": list, ...(sign && { "audiomosh.web.discord": sign }) } });
    await world.ready();
    await settle();
    assert.equal(world.kept["audiomosh.web.friends"], undefined, sign);
    assert.equal(world.$("friends").hidden, true);
    assert.equal(world.rounds.length, 0);
  }
  // A tab still running an older script signs out without knowing the record.
  const world = page({ kept: { "audiomosh.web.friends": list, "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: Date.now() + DAY, friends_scope: true }) } });
  await world.ready();
  delete world.kept["audiomosh.web.discord"];
  world.listeners.storage();
  assert.equal(world.kept["audiomosh.web.friends"], undefined);
  assert.equal(world.$("friends").hidden, true);
});

test("the directory's answer and the stored record are read as mosh-core reads an answer", () => {
  const names = new Map(directory.answer.friends.map((f, i) => [f.id, ["Ada", "Max"][i]]));
  assert.deepEqual(
    signin.listedFrom(directory.answer.body, names),
    directory.answer.friends.map((f) => ({ id: f.id, name: names.get(f.id), devices: f.devices })),
  );
  const [a, b, c, d, e] = [1, 2, 3, 4, 5].map(key);
  const answer = (friends) => signin.listedFrom(JSON.stringify({ expires_at_ms: 1, friends }), new Map());
  assert.deepEqual(
    answer([
      7, null, {}, { id: 5, devices: [a] }, { id: "0", devices: [a] }, { id: "18446744073709551616", devices: [a] },
      { id: "1" }, { id: "2", devices: "none" }, { id: "3", devices: [] },
      { id: "4", devices: ["zz", "0A".repeat(32), 4, a.slice(2), a + "00"] },
      { id: "05", devices: [a, a, "zz", b, c, d, e], extra: 1 },
      { id: "5", devices: [e] },
      { id: "3", devices: [a] },
    ]).map((f) => [f.id, f.devices]),
    [["5", [a, b, c, d]], ["3", [a]]],
  );
  const many = Array.from({ length: 44 }, (_, i) => ({ id: String(100 + i), devices: [a, b, c] }));
  const got = answer(many);
  assert.equal(got.flatMap((f) => f.devices).length, 128);
  assert.deepEqual([got.length, got.at(-1).devices.length], [43, 2]);
  for (const text of ["", "<html>", "[]", "{}", '{"friends":[]}', '{"expires_at_ms":"1","friends":[]}', '{"expires_at_ms":-1,"friends":[]}', '{"expires_at_ms":1.5,"friends":[]}', '{"expires_at_ms":1,"friends":{}}']) {
    assert.equal(signin.listedFrom(text, new Map()), null, text);
  }
  const record = (changes) => signin.readFriends(JSON.stringify({ v: 1, friends: [{ id: ADA, name: "Ada", devices: [a] }], ...changes }));
  assert.deepEqual(record({}), [{ id: ADA, name: "Ada", devices: [a] }]);
  assert.deepEqual(record({ friends: [{ id: ADA, name: "x".repeat(33), devices: [a] }, { id: BIX, name: "a\nb", devices: [b] }] }).map((f) => f.name), ["", ""]);
  assert.deepEqual(record({ friends: [{ id: "x", name: "Ada", devices: [a] }] }), []);
  for (const bad of [{ v: 2 }, { friends: {} }]) assert.equal(record(bad), null, JSON.stringify(bad));
  for (const junk of ["", "junk", "null", "[]", "{}"]) assert.equal(signin.readFriends(junk), null, junk);
});

test("Discord's friends answer gives a name by id for friends alone", () => {
  const names = signin.namesFrom(JSON.stringify([
    ...RELATIONSHIPS,
    { type: 1, user: { id: "7", username: "dee", global_name: null } },
    { type: 1, user: { id: "8", username: "x".repeat(33) } },
    { type: 1 }, null, { type: 1, user: { id: "no" } },
  ]));
  assert.deepEqual([...names], [[ADA, "Ada"], [BIX, "Bix"], [CY, "Cy"], ["7", "dee"], ["8", ""]]);
  assert.equal(signin.namesFrom("{}"), null);
});

test("the page signs the check-in and the removal the service checks", async () => {
  const seed = new Uint8Array(Buffer.from(vectors.device_key.seed, "hex"));
  const private_ = await webcrypto.subtle.importKey("pkcs8", Buffer.from("302e020100300506032b657004220420" + vectors.device_key.seed, "hex"), "Ed25519", false, ["sign"]);
  const signs = async (hex) => Buffer.from(await webcrypto.subtle.sign("Ed25519", private_, Buffer.from(hex, "hex"))).toString("hex");
  const { token, timestamp_ms } = directory;
  assert.deepEqual(await signin.checkInRequest(token, seed, timestamp_ms), {
    token,
    device_key: directory.device_key,
    timestamp_ms,
    signature: await signs(directory.check_in_message),
  });
  assert.deepEqual(await signin.removeRequest(seed, timestamp_ms), {
    device_key: directory.device_key,
    timestamp_ms,
    signature: await signs(directory.remove_device_message),
  });
});

test("the next round asks every friend's first key first, and who answered before all others", () => {
  const friends = [
    { id: ADA, name: "Ada", devices: [ADA_PC, ADA_LAPTOP] },
    { id: BIX, name: "Bix", devices: [BIX_PC] },
    { id: CY, name: "Cy", devices: [CY_PC] },
  ];
  assert.deepEqual(signin.askOrder(friends), [ADA_PC, BIX_PC, CY_PC, ADA_LAPTOP]);
  const sorted = signin.answeredFirst(friends, [CY_PC, ADA_LAPTOP]);
  assert.deepEqual(sorted.map((f) => [f.name, f.devices]), [["Ada", [ADA_LAPTOP, ADA_PC]], ["Cy", [CY_PC]], ["Bix", [BIX_PC]]]);
  assert.deepEqual(signin.askOrder(sorted), [ADA_LAPTOP, CY_PC, BIX_PC, ADA_PC]);
});

const tag = "7".repeat(64);
const view = ({ walkIn = true, host = true, answered = [ADA_LAPTOP] } = {}) => ({
  rooms: [{ key: tag, host: host ? { friend: ADA, device: ADA_LAPTOP } : null, headcount: 3, capacity: 16, walkIn, friends: [ADA] }],
  open: [BIX],
  answered,
});
const listed = () => ({
  "audiomosh.web.identity": IDENTITY,
  "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: Date.now() + 2 * DAY, friends_scope: true }),
  "audiomosh.web.friends": JSON.stringify({ v: 1, friends: [{ id: ADA, name: "Ada", devices: [ADA_PC, ADA_LAPTOP] }, { id: BIX, name: "Bix", devices: [BIX_PC] }] }),
});

test("the list asks when it opens, shows each answer as it comes, and rests Look again for 20 s", async () => {
  const world = page({ kept: listed() });
  await world.ready();
  await until(() => world.rounds.length === 1);
  const [round] = world.rounds;
  assert.deepEqual(round.devices, [ADA_PC, BIX_PC, ADA_LAPTOP]);
  assert.deepEqual(round.friends, [ADA, BIX]);
  assert.equal(world.note(), "Looking for friends\u2026");
  assert.equal(world.$("look-again").disabled, true);
  round.say({ rooms: [], open: [BIX], answered: [BIX_PC] });
  assert.deepEqual(world.rows(), ["Bix Has AudioMosh open"]);
  assert.equal(world.note(), "");
  round.say(view({ answered: [BIX_PC, ADA_LAPTOP] }));
  assert.deepEqual(world.rows(), [["Ada's room", "3 of 16", "Listen"], "Bix Has AudioMosh open"]);
  // The keys that answered are first in the record now, Bix's ahead as it answered first.
  assert.deepEqual(world.record("audiomosh.web.friends").friends.map((f) => f.devices), [[BIX_PC], [ADA_LAPTOP, ADA_PC]]);
  round.done();
  await until(() => world.timers.length === 1);
  assert.equal(world.timers[0].ms, 20000);
  assert.equal(world.$("look-again").disabled, true);
  world.listeners.focus();
  world.listeners.storage();
  assert.equal(world.rounds.length, 1, "no ask on a timer, a focus or a reorder");
  world.timers[0].run();
  assert.equal(world.$("look-again").disabled, false);
  world.$("look-again").click();
  await until(() => world.rounds.length === 2);
  assert.deepEqual(world.rounds[1].devices, [BIX_PC, ADA_LAPTOP, ADA_PC]);
  assert.deepEqual(world.rows().length, 2, "what was heard stays while the next round runs");
  world.rounds[1].say({ rooms: [], open: [], answered: [] });
  assert.equal(world.note(), "Looking for friends\u2026");
  world.rounds[1].done();
  await until(() => world.note() === "No friend has AudioMosh open right now.");
});

test("a room says Listen only where its host lets friends walk in, and names only kept friends", async () => {
  const world = page({ kept: listed() });
  await world.ready();
  await until(() => world.rounds.length === 1);
  const say = (next) => world.rounds[0].say(next);
  say(view({ walkIn: false }));
  assert.deepEqual(world.rows()[0], ["Ada's room", "3 of 16", "Ask for an invite link to join."]);
  assert.equal(world.listenButtons().length, 0);
  say(view({ host: false, walkIn: false }));
  assert.deepEqual(world.rows()[0], ["A room with Ada", "3 of 16", "Ask for an invite link to join."]);
  say({ ...view(), rooms: [{ ...view().rooms[0], friends: [ADA, BIX, "999"] }], open: ["999"] });
  assert.deepEqual(world.rows(), [["Ada's room", "3 of 16", "With Bix", "Listen"]]);
  say({ rooms: [{ ...view().rooms[0], host: { friend: "999", device: CY_PC }, friends: ["999"] }], open: [], answered: [] });
  assert.deepEqual(world.rows(), [], "a friend the record does not name is not shown");
});

test("each name after \"With\" is set apart, so that one cannot reorder the others", async () => {
  const kept = listed();
  const record = JSON.parse(kept["audiomosh.web.friends"]);
  record.friends[1].name = "Bix\u202e";
  record.friends.push({ id: CY, name: "Cy", devices: [CY_PC] });
  const world = page({ kept: { ...kept, "audiomosh.web.friends": JSON.stringify(record) } });
  await world.ready();
  await until(() => world.rounds.length === 1);
  world.rounds[0].say({ ...view(), rooms: [{ ...view().rooms[0], friends: [ADA, BIX, CY] }] });
  const line = world.$("friends-list").children[0].children[2];
  assert.equal(line.textContent, "With Bix\u202e, Cy");
  assert.deepEqual(line.children.map((c) => (typeof c === "string" ? c : [c.tagName, c.textContent])), ["With ", ["bdi", "Bix\u202e"], ", ", ["bdi", "Cy"]]);
});

test("Listen starts audio inside the press and joins the host by its key, under the Discord name", async () => {
  const world = page({ kept: listed() });
  await world.ready();
  await until(() => world.rounds.length === 1);
  world.rounds[0].say(view());
  const [button] = world.listenButtons();
  button.click();
  assert.equal(world.contexts.length, 1, "made in the press itself");
  assert.deepEqual([world.contexts[0].options, world.contexts[0].resumed], [{ sampleRate: 48000 }, true]);
  await until(() => world.opened.length === 1);
  assert.equal(world.opened[0].host, ADA_LAPTOP);
  assert.equal(world.opened[0].name, "bix");
  assert.equal(world.opened[0].context, world.contexts[0]);
  // The row is not redrawn while nothing changes, so a press is not lost.
  world.rounds[0].say(view());
  assert.equal(world.listenButtons()[0], button);
});

test("sign out forgets at once and takes this browser out of the directory", async () => {
  let release;
  const held = new Promise((r) => { release = r; });
  const answers = { ...discord(), [REMOVE_URL]: async () => { await held; return [200, { ok: true }]; } };
  const world = page({ answers, kept: listed() });
  await world.ready();
  await until(() => world.rounds.length === 1);
  world.$("discord-signout").click();
  assert.equal(world.shows(), "discord-out");
  assert.equal(world.$("friends").hidden, true);
  assert.deepEqual(world.kept, { "audiomosh.web.identity": IDENTITY });
  await until(() => world.requests.length === 1);
  const [{ url, init }] = world.requests;
  assert.equal(url, REMOVE_URL);
  assert.deepEqual(Object.keys(JSON.parse(init.body)), ["device_key", "timestamp_ms", "signature"], "no token");
  assert.deepEqual([init.method, init.credentials, init.redirect], ["POST", "omit", "error"]);
  assert.equal(init.keepalive, true, "a tab closed or reloaded now still gets it sent");
  // What the round still says is nobody's now.
  world.rounds[0].say(view());
  assert.equal(world.$("friends").hidden, true);
  assert.deepEqual(world.kept, { "audiomosh.web.identity": IDENTITY });
  release();
  await settle();
  assert.equal(world.failure(), "");

  for (const answer of [undefined, () => [503, { error: "directory_unavailable" }]]) {
    const failing = page({ answers: { [REMOVE_URL]: answer }, kept: listed() });
    await failing.ready();
    failing.$("discord-signout").click();
    await until(() => failing.failure());
    assert.equal(failing.failure(), "AudioMosh's sign-in service could not be reached. Friends can still find this browser for up to 8 days.");
    assert.equal(failing.shows(), "discord-out");
  }
});

test("a sign out while the list is read keeps nothing that comes back", async () => {
  let release;
  const held = new Promise((r) => { release = r; });
  const answers = { ...discord(), [DIRECTORY_URL]: async () => { await held; return [200, LISTED]; } };
  const world = page({ answers });
  await world.ready();
  await signsIn(world);
  assert.equal(world.note(), "Getting your friends list\u2026");
  world.$("discord-signout").click();
  release();
  await settle();
  assert.equal(world.kept["audiomosh.web.friends"], undefined);
  assert.equal(world.kept["audiomosh.web.discord"], undefined);
  assert.equal(world.rounds.length, 0);
  assert.ok(!JSON.stringify(world.kept).includes(TOKEN));
});

test("a tab listening elsewhere is said, and Look again stays usable", async () => {
  const world = page({ kept: listed() });
  await world.ready();
  await until(() => world.rounds.length === 1);
  world.rounds[0].done({ busy: true });
  await until(() => world.note() === "You are listening in another tab. Press Look again once you leave that room.");
  assert.equal(world.$("look-again").disabled, false);
  assert.equal(world.timers.length, 0);
});

test("a cached listen.js from before the list, or none, is said", async () => {
  for (const [listener, sentence] of [
    [{}, "Reload this page to see friends' rooms."],
    [null, "AudioMosh's listener could not load. Reload this page."],
  ]) {
    const world = page({ kept: listed() });
    world.listener = listener;
    await world.ready();
    await until(() => world.note() === sentence);
    assert.equal(world.shows(), "discord-user");
  }
  const old = page({ kept: listed() });
  await old.ready();
  await until(() => old.rounds.length === 1);
  old.rounds[0].say(view());
  old.listener = {};
  old.listenButtons()[0].click();
  await until(() => old.note() === "Reload this page to see friends' rooms.");
  assert.equal(old.contexts[0].closed, true);
});

// The parts a page from before the friends list does not have.
const NEW_PARTS = ["home", "friends", "friends-note", "friends-list", "friends-see", "see-friends", "friends-more", "look-again", "find-friends", "discord-shares", "knock-shares", "see-shares", "find-shares", "renew-shares"];

test("a cached index.html from before the list asks Discord for no friends, as it says", async () => {
  const html = read("site/join/index.html");
  for (const id of NEW_PARTS) assert.match(html, new RegExp(`id="${id}"`), id);
  const world = page({ answers: discord(7 * DAY, { scope: "identify" }), missing: NEW_PARTS });
  await world.ready();
  const { query, asked } = await signsIn(world);
  assert.equal(query.get("scope"), "identify");
  assert.deepEqual(asked, [TOKEN_URL, PROFILE_URL, PASS_URL]);
  assert.equal(world.shows(), "discord-user");
  // A record a newer page left says it has the list: this one still says none, so it asks none.
  const renewing = page({ kept: { "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: Date.now() + DAY - 60000, friends_scope: true }) }, missing: NEW_PARTS });
  await renewing.ready();
  assert.equal((await renewing.press("discord-renew")).get("scope"), "identify");
  // And with no invite it offers nothing, as before.
  const bare = page({ hash: "", missing: NEW_PARTS });
  await settle();
  assert.equal(bare.$("discord").hidden, true);
});

/** Presses a friend's Listen, as signin.js does. */
async function friendListen(world, host, name = "Discord Name") {
  const at = world.joins.length;
  await world.module.openFriend({ host, name });
  await until(() => world.joins.length > at);
  return world.joins[at];
}

test("a friend's Listen joins the host by its key, under the last name or the Discord one", async () => {
  const world = await listener({ name: "Webby" });
  try {
    const join = await friendListen(world, ADA_PC);
    assert.deepEqual([join.ticket, join.name, join.passed], [ADA_PC, "web tester", 142]);
    join.event(room(true));
    assert.equal(world.shown().status, "You are in the room.");
    // A refusal that may pass on another try offers Join, which goes back to the same friend.
    join.event({ type: "ended", reason: "refused", again: true, detail: "A member already uses that name." });
    assert.equal(world.$("join").hidden, false);
    world.$("name").value = "other name";
    const again = await world.press();
    assert.deepEqual([again.ticket, again.name], [ADA_PC, "other name"]);
    again.event({ type: "ended", reason: "refused", again: false, detail: "This room is not letting friends walk in." });
    assert.equal(world.$("join").hidden, true);
    assert.equal(world.shown().status, "This room is not letting friends walk in.");
    assert.equal(world.inits.length, 1, "the listener is set up once");
  } finally {
    world.close();
  }
  // The room refuses a name that mosh_core::wire::valid_name does, so none of these may reach it.
  const names = [
    ["  Ada\u200e Lovelace\n", "Ada Lovelace"],
    ["\u{1F47D}".repeat(40), "\u{1F47D}".repeat(32)],
    ["\u200f", "Listener"],
    ["\u202eAda\u2066 \u2069L\u2028\u2029\ufff9\ufffb", "Ada L"],
    ["\u3164", "Listener"],
    ["\u200b\u200d\u2060\ufeff \u{e0001}", "Listener"],
    ["\u200b".repeat(32) + "Ada", "Listener"],
    // Joiners inside a name stay, as the room lets them.
    ["\u{1F468}\u200d\u{1F469}", "\u{1F468}\u200d\u{1F469}"],
  ];
  for (const [name, taken] of names) {
    const world = await listener({ name: "Webby" }, { storedName: null });
    try {
      assert.equal((await friendListen(world, ADA_PC, name)).name, taken, JSON.stringify(name));
    } finally {
      world.close();
    }
  }
});

test("another Listen leaves the room listened to, and the invite stays a press away", async () => {
  const world = await listener({ name: null, busy: null });
  try {
    world.$("invite").hidden = false;
    const invited = await world.press();
    invited.event(room(false));
    assert.equal(world.$("listen").hidden, true);
    const first = await friendListen(world, ADA_PC);
    assert.equal(invited.left, true);
    assert.equal(world.$("listen").hidden, false);
    assert.equal(world.$("room").hidden, true);
    const second = await friendListen(world, BIX_PC);
    assert.equal(first.left, true);
    assert.equal(second.ticket, BIX_PC);
    // What the room left behind still says changes nothing.
    first.event({ type: "ended", reason: "lost", again: true });
    assert.equal(world.shown().status, "Connecting\u2026");
    assert.equal(world.closed, 2, "each room left closes its own audio");
    await world.module.open(TICKET);
    assert.equal(second.left, true);
    assert.equal(world.$("join").hidden, false);
    assert.equal((await world.press()).ticket, TICKET);
    // A second set of listeners would join twice on one press.
    await settle();
    assert.equal(world.joins.length, 4);
  } finally {
    world.close();
  }
});

/** Web Locks as far as listen.js uses them. */
function fakeLocks() {
  const held = [];
  return {
    held,
    query: async () => ({ held: [...held] }),
    async request(name, options, run) {
      const lock = { name };
      held.push(lock);
      try {
        return await (run ?? options)();
      } finally {
        held.splice(held.indexOf(lock), 1);
      }
    },
  };
}

test("the list is not asked while another tab listens, and a tab that starts to ends a round", async () => {
  const locks = fakeLocks();
  const world = await listener({ name: "Webby" }, { locks });
  const listening = "audiomosh.web.listening";
  try {
    locks.held.push({ name: listening });
    assert.deepEqual(await world.module.askFriends([ADA_PC], [ADA], () => {}), { busy: true });
    assert.equal(world.asks.length, 0);
    locks.held.length = 0;

    const round = world.module.askFriends([ADA_PC], [ADA], () => {});
    await until(() => world.asks.length === 1);
    assert.deepEqual([world.asks[0].devices, world.asks[0].friends], [[ADA_PC], [ADA]]);
    const other = new BroadcastChannel(listening);
    other.postMessage("another tab");
    other.close();
    assert.deepEqual(await round, { busy: true });
    assert.equal(world.asks[0].cancelled, true);

    // This tab's own room shares its connection, so it asks while it listens.
    const join = await world.press();
    assert.deepEqual(locks.held.map((l) => l.name), [listening]);
    const during = world.module.askFriends([ADA_PC], [ADA], () => {});
    await until(() => world.asks.length === 2);
    await settle();
    assert.equal(world.asks[1].cancelled, false, "its own visit is no other tab's");
    world.asks[1].done();
    assert.deepEqual(await during, { busy: false });
    join.event({ type: "ended", reason: "left", again: true });
    await until(() => locks.held.length === 0);
  } finally {
    world.close();
  }
});

test("a tab that starts to listen while a round is still getting ready is heard", async () => {
  const locks = fakeLocks();
  let release;
  const held = new Promise((r) => { release = r; });
  // The other tab takes its lock after this answer was made.
  locks.query = async () => { await held; return { held: [] }; };
  const world = await listener({ name: "Webby" }, { locks });
  try {
    const round = world.module.askFriends([ADA_PC], [ADA], () => {});
    const other = new BroadcastChannel("audiomosh.web.listening");
    other.postMessage("another tab");
    other.close();
    await settle();
    release();
    await settle();
    assert.equal(world.asks.length, 0, "no ask, which would cut that tab's room off");
    assert.deepEqual(await round, { busy: true });
  } finally {
    world.asks.forEach((ask) => ask.done());
    world.close();
  }
});
