// Asks a deployed pass service the five questions that need no Discord account, and fails unless
// each gets its documented answer. Run with `npm run probe`, or `npm run probe -- <origin>`.
//
//   GET  /healthz                                  200 {"ok":true}
//   OPTIONS /v1/pass from https://audiomosh.party  204, which allows that origin
//   OPTIONS /v1/pass from https://example.com      405, which allows no origin
//   POST /v1/pass, signed by another key           401 bad_signature
//   POST /v1/pass, well signed, with a junk token  401 discord_refused_token
//
// The device key is made here and thrown away, and the token is the word "junk". With `--unkeyed`,
// a service that answers 500 misconfigured passes with a warning: the first deploy comes before the
// key. When Discord itself fails, the service answers 502 discord_unavailable to the junk token,
// which is a warning too, since the service did its part.
import { generateKeyPairSync, sign } from "node:crypto";

import { requestMessage, toHex } from "../src/pass.ts";

const args = process.argv.slice(2);
const unkeyed = args.includes("--unkeyed");
const origin = args.find((arg) => !arg.startsWith("--")) ?? "https://api.audiomosh.party";

function device() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = new Uint8Array(publicKey.export({ format: "der", type: "spki" }).subarray(-32));
  return { raw, privateKey };
}

type Answer = { status: number; body: unknown };

async function ask(path: string, init?: RequestInit): Promise<Answer> {
  const response = await fetch(new URL(path, origin), { ...init, redirect: "manual", signal: AbortSignal.timeout(15_000) });
  const text = await response.text();
  try {
    return { status: response.status, body: JSON.parse(text) };
  } catch {
    return { status: response.status, body: text.slice(0, 200) };
  }
}

/** A browser's preflight: the status, and the origin the answer allows. */
async function preflight(from: string): Promise<Answer> {
  const response = await fetch(new URL("/v1/pass", origin), {
    method: "OPTIONS",
    headers: { origin: from, "access-control-request-method": "POST", "access-control-request-headers": "content-type" },
    redirect: "manual",
    signal: AbortSignal.timeout(15_000),
  });
  await response.body?.cancel();
  return { status: response.status, body: { allows: response.headers.get("access-control-allow-origin") } };
}

function askForPass(signer: ReturnType<typeof device>, named: Uint8Array): Promise<Answer> {
  const timestampMs = Date.now();
  const signature = sign(null, requestMessage(named, timestampMs), signer.privateKey);
  return ask("/v1/pass", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      token: "junk",
      device_key: toHex(named),
      timestamp_ms: timestampMs,
      signature: toHex(new Uint8Array(signature)),
    }),
  });
}

const mine = device();
const checks: [string, Answer, Answer][] = [
  ["GET /healthz", await ask("/healthz"), { status: 200, body: { ok: true } }],
  [
    "a preflight from the invite page",
    await preflight("https://audiomosh.party"),
    { status: 204, body: { allows: "https://audiomosh.party" } },
  ],
  ["a preflight from another site", await preflight("https://example.com"), { status: 405, body: { allows: null } }],
  [
    "a request signed by another key",
    await askForPass(device(), mine.raw),
    { status: 401, body: { error: "bad_signature" } },
  ],
  [
    "a junk token, well signed",
    await askForPass(mine, mine.raw),
    { status: 401, body: { error: "discord_refused_token" } },
  ],
];

const noConfig = JSON.stringify({ status: 500, body: { error: "misconfigured" } });
const noDiscord = JSON.stringify({ status: 502, body: { error: "discord_unavailable" } });
let failed = false;
for (const [name, got, want] of checks) {
  const answer = JSON.stringify(got);
  if (answer === JSON.stringify(want)) {
    console.log(`ok       ${name}: ${answer}`);
  } else if (unkeyed && answer === noConfig) {
    console.log(`::warning::${name}: no PASS_SIGNING_KEY yet, or it, PASS_KEY_ID or DISCORD_APP_ID is malformed (${answer})`);
  } else if (want.status === 401 && name.startsWith("a junk token") && answer === noDiscord) {
    console.log(`::warning::${name}: Discord did not answer the service (${answer})`);
  } else {
    console.log(`REFUSED  ${name}: got ${answer}, want ${JSON.stringify(want)}`);
    failed = true;
  }
}
process.exit(failed ? 1 : 0);
