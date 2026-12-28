// The invite page's "Sign in with Discord". Run with `node --test site/test/signin.test.cjs`. Every
// token, id and key here is made up: the keys are the test keys of the pass service's vectors.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { createHash, webcrypto } = require("node:crypto");

const ROOT = path.join(__dirname, "..", "..");
const read = (file) => fs.readFileSync(path.join(ROOT, file), "utf8");
const signin = require("../join/signin.js");
const { answerIn } = require("../join/discord/callback.js");
const vectors = JSON.parse(read("services/api/test/vectors/pass.json"));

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
  const url = new URL(signin.authorizeUrl("https://audiomosh.party/join/discord/", STATE, "c".repeat(43), false));
  assert.equal(url.origin + url.pathname, "https://discord.com/oauth2/authorize");
  assert.deepEqual([...url.searchParams], [
    ["response_type", "code"],
    ["client_id", "1579251998383939636"],
    ["redirect_uri", "https://audiomosh.party/join/discord/"],
    ["scope", "identify"],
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
  const good = { pass: PASS, expiresAtMs: NOW + DAY, name: "bix", avatar: { id: "42", hash: AVATAR } };
  assert.deepEqual(read({}), good);
  assert.deepEqual(read({ avatar_id: null, avatar_hash: null }), { ...good, avatar: null });
  assert.deepEqual(signin.readRecord(signin.recordOf(good), NOW), good);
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
  assert.deepEqual(stored.sort(), ["IDENTITY", "SIGN_IN"]);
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
// The page as it will run once sign-in is live, unless `live` is false: the file ships with it off.
const LIVE_OFF = "  var LIVE = false;\n";
function page({ origin = "https://audiomosh.party", kept = {}, answers = {}, popups = true, framed = false, keeps = true, live = true } = {}) {
  const elements = new Map();
  const element = () => {
    const listeners = {};
    const attributes = {};
    return {
      hidden: true,
      textContent: "",
      set src(value) { attributes.src = value; },
      getAttribute: (name) => attributes[name] ?? null,
      addEventListener: (type, run) => { listeners[type] = run; },
      click: () => listeners.click(),
      attributes,
    };
  };
  const $ = (id) => {
    if (!elements.has(id)) elements.set(id, element());
    return elements.get(id);
  };
  $("invite").hidden = false;
  const world = { $, kept: { ...kept }, requests: [], popups: [], channel: null, listeners: {} };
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
  const context = vm.createContext({
    window,
    location: window.location,
    document: { getElementById: $ },
    localStorage: {
      getItem: (k) => (k in world.kept ? world.kept[k] : null),
      setItem: (k, v) => { if (keeps) world.kept[k] = String(v); },
      removeItem: (k) => { delete world.kept[k]; },
    },
    BroadcastChannel: class {
      constructor(name) {
        world.channel = this;
        this.name = name;
      }
    },
    fetch: async (to, init) => {
      world.requests.push({ url: to, init });
      const answer = answers[to];
      if (!answer) throw new TypeError("Failed to fetch");
      const [status, body] = await answer(init);
      return { ok: status < 300, status, json: async () => world.parse(JSON.stringify(body)) };
    },
    crypto: webcrypto,
    URLSearchParams,
    TextEncoder,
    AbortSignal,
    btoa,
    atob,
  });
  // Values made inside the page's realm, as a browser hands a page its JSON and messages.
  world.parse = vm.runInContext("JSON.parse", context);
  world.say = (data) => world.channel.onmessage({ data: world.parse(JSON.stringify(data)) });
  const source = read("site/join/signin.js");
  assert.ok(source.includes(LIVE_OFF));
  vm.runInContext(live ? source.replace(LIVE_OFF, "  var LIVE = true;\n") : source, context);
  world.moshPage = window.moshPage;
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
const PASS_URL = "https://api.audiomosh.party/v1/pass";
const TOKEN = "made-up-access-token";

function discord(expiresIn = 7 * DAY) {
  return {
    [TOKEN_URL]: () => [200, { access_token: TOKEN, token_type: "Bearer", scope: "identify" }],
    [PROFILE_URL]: () => [200, { id: "42", username: "bix", avatar: AVATAR }],
    [PASS_URL]: (init) => {
      const key = JSON.parse(init.body).device_key;
      return [200, { pass: PASS.slice(0, 60) + key + PASS.slice(124), expires_at_ms: Date.now() + expiresIn }];
    },
  };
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
  await until(() => world.shows() === "discord-user");
  assert.deepEqual(world.requests.map((r) => r.url), [TOKEN_URL, PROFILE_URL, PASS_URL]);
  for (const { init } of world.requests) {
    assert.deepEqual([init.credentials, init.referrerPolicy, init.redirect, init.cache], ["omit", "no-referrer", "error", "no-store"]);
    assert.ok(init.signal instanceof AbortSignal);
  }
  const sent = new URLSearchParams(String(world.requests[0].init.body));
  assert.deepEqual([...sent.keys()], ["grant_type", "code", "client_id", "redirect_uri", "code_verifier"]);
  assert.equal(sent.get("code"), "the-code");
  assert.equal(createHash("sha256").update(sent.get("code_verifier")).digest("base64url"), query.get("code_challenge"));
  assert.equal(world.requests[1].init.headers.authorization, "Bearer " + TOKEN);

  assert.equal(world.failure(), "");
  assert.equal(world.$("discord-name").textContent, "bix");
  assert.equal(world.$("discord-avatar").getAttribute("src"), `https://cdn.discordapp.com/avatars/42/${AVATAR}.png?size=64`);
  assert.equal(world.$("discord-renew").hidden, true);
  const record = JSON.parse(world.kept["audiomosh.web.discord"]);
  assert.deepEqual(Object.keys(record), ["v", "pass", "expires_at_ms", "name", "avatar_id", "avatar_hash"]);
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

test("with less than a day left, the row offers to sign in again, and keeps the pass meanwhile", async () => {
  const soon = Date.now() + DAY - 60000;
  const kept = { "audiomosh.web.identity": IDENTITY, "audiomosh.web.discord": JSON.stringify({ ...RECORD, expires_at_ms: soon }) };
  const world = page({ answers: discord(), kept });
  await world.ready();
  assert.equal(world.shows(), "discord-user");
  assert.equal(world.$("discord-renew").hidden, false);
  const query = await world.press("discord-renew");
  assert.equal(query.get("prompt"), null);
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

test("as shipped, audiomosh.party and the old address offer no sign-in yet", async () => {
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
