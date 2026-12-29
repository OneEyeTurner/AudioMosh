// Checks a served copy of the site against the files in site/, as a browser would see it.
//   node site/test/served.cjs https://audiomosh.party            the Cloudflare copy, with headers
//   node site/test/served.cjs https://oneeyeturner.github.io/AudioMosh --github
// With LISTEN_DIR=<the folder web/build.sh wrote>, it also checks that join/listen/ serves it.
// It sends no ticket: a fragment never leaves the browser, so there is none to send.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { revalidates } = require("./cache.cjs");

const base = (process.argv[2] || "").replace(/\/$/, "");
const github = process.argv.includes("--github");
if (!/^https?:\/\//.test(base)) {
  console.error("usage: served.cjs <base url> [--github]");
  process.exit(2);
}
const origin = new URL(base).origin;
const prefix = new URL(base + "/").pathname;
const JOIN = path.join(__dirname, "..", "join");
const LISTEN = process.env.LISTEN_DIR;
// Cloudflare sends each page's own policy as a header too, with no framing. The callback page under
// discord/ has its own, narrower one.
const policy = (file) =>
  /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(fs.readFileSync(path.join(JOIN, file), "utf8"))[1] +
  "; frame-ancestors 'none'";
const HEADERS = {
  "x-frame-options": "DENY",
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
};

const get = (p) => fetch(base + p, { redirect: "manual" });

/** A 200 whose body is the repo's file, or the built listener's, byte for byte. */
async function serves(p, file, type, dir = JOIN) {
  const r = await get(p);
  assert.equal(r.status, 200, `${p}: status`);
  assert.match(r.headers.get("content-type") || "", type, `${p}: type`);
  const body = Buffer.from(await r.arrayBuffer());
  assert.ok(body.equals(fs.readFileSync(path.join(dir, file))), `${p}: is not ${path.join(dir, file)}`);
  assert.equal(r.headers.get("service-worker-allowed"), null, `${p}: Service-Worker-Allowed`);
  assert.equal(r.headers.get("set-cookie"), null, `${p}: sets a cookie`);
  if (github) return;
  assert.equal(r.headers.get("access-control-allow-origin"), null, `${p}: Access-Control-Allow-Origin`);
  const csp = policy(file.startsWith("discord/") ? "discord/index.html" : "index.html");
  assert.equal(r.headers.get("content-security-policy"), csp, `${p}: content-security-policy`);
  for (const [k, v] of Object.entries(HEADERS)) assert.equal(r.headers.get(k), v, `${p}: ${k}`);
  assert.equal(r.headers.get("x-robots-tag"), "noindex", `${p}: x-robots-tag`);
  // GitHub Pages sends max-age=600 and takes no headers file. Cloudflare must not let a browser
  // keep one file of the page past a deploy.
  assert.ok(revalidates(r.headers.get("cache-control")), `${p}: cache-control ${r.headers.get("cache-control")} allows reuse without revalidation`);
}

/** A 200, or a redirect a browser follows to `to` on the same origin. A Location with no
 * fragment keeps the link's own fragment, so the ticket survives. */
async function reaches(p, to) {
  const r = await get(p);
  if (r.status === 200) return "200";
  assert.ok([301, 302, 307, 308].includes(r.status), `${p}: status ${r.status}`);
  const loc = new URL(r.headers.get("location"), base + p);
  assert.equal(loc.origin, origin, `${p}: leaves the origin`);
  assert.equal(loc.pathname + loc.search, prefix + to, `${p}: goes to ${loc}`);
  assert.equal(loc.hash, "", `${p}: the redirect sets a fragment`);
  return `${r.status} -> ${loc.pathname}${loc.search}`;
}

async function absent(p) {
  const r = await get(p);
  // Any refusal will do: wrangler's local server answers 502 for /_headers where Cloudflare says 404.
  assert.ok(r.status >= 400, `${p}: status ${r.status}, want a refusal`);
}

async function main() {
  await serves("/join/", "index.html", /^text\/html/);
  await serves("/join/?dev", "index.html", /^text\/html/);
  await serves("/join/join.js", "join.js", /javascript/);
  await serves("/join/join.css", "join.css", /^text\/css/);
  await serves("/join/signin.js", "signin.js", /javascript/);
  await serves("/join/icon.png", "icon.png", /^image\/png/);
  if (LISTEN) {
    for (const file of fs.readdirSync(LISTEN)) {
      await serves(`/join/listen/${file}`, file, file.endsWith(".wasm") ? /^application\/wasm/ : /javascript/, LISTEN);
    }
  }
  await serves("/join/discord/", "discord/index.html", /^text\/html/);
  // Discord's redirect carries the code and the state.
  await serves("/join/discord/?code=x&state=y", "discord/index.html", /^text\/html/);
  await serves("/join/discord/callback.js", "discord/callback.js", /javascript/);
  const out = {};
  // The app accepts these spellings of a link, so each must land on the page.
  out["/join/index.html"] = await reaches("/join/index.html", "join/");
  out["/join/index.html?dev"] = await reaches("/join/index.html?dev", "join/?dev");
  out["/join/discord"] = await reaches("/join/discord", "join/discord/");
  out["/join/discord/index.html"] = await reaches("/join/discord/index.html", "join/discord/");
  if (!github) out["/"] = await reaches("/", "join/");
  // Nothing but the page's files and the listener: no test, no tool, no script a service worker could be.
  for (const p of ["/sw.js", "/join/sw.js", "/service-worker.js", "/_headers", "/_redirects", "/stage.sh", "/test/join.test.cjs", "/test/served.cjs", "/deploy/package.json", "/join/join.test.cjs"]) {
    await absent(p);
  }
  console.log(`ok ${base}`, JSON.stringify(out));
}

main().catch((e) => {
  console.error(`FAIL ${base}: ${e.message}`);
  process.exit(1);
});
