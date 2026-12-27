// Asks a deployed pass service the three questions that need no Discord account, and fails unless
// each gets its documented answer. Run with `npm run probe`, or `npm run probe -- <origin>`.
//
//   GET  /healthz                                  200 {"ok":true}
//   POST /v1/pass, signed by another key           401 bad_signature
//   POST /v1/pass, well signed, with a junk token  401 discord_refused_token
//
// The device key is made here and thrown away, and the token is the word "junk". With `--unkeyed`,
// a service that has no signing key yet (500 misconfigured) passes with a warning: the first deploy
// comes before the key.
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
  const response = await fetch(origin + path, { ...init, redirect: "manual", signal: AbortSignal.timeout(15_000) });
  const text = await response.text();
  try {
    return { status: response.status, body: JSON.parse(text) };
  } catch {
    return { status: response.status, body: text.slice(0, 200) };
  }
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

const noKey = JSON.stringify({ status: 500, body: { error: "misconfigured" } });
let failed = false;
for (const [name, got, want] of checks) {
  const answer = JSON.stringify(got);
  if (answer === JSON.stringify(want)) {
    console.log(`ok       ${name}: ${answer}`);
  } else if (unkeyed && answer === noKey) {
    console.log(`::warning::${name}: the service has no PASS_SIGNING_KEY yet (${answer})`);
  } else {
    console.log(`REFUSED  ${name}: got ${answer}, want ${JSON.stringify(want)}`);
    failed = true;
  }
}
process.exit(failed ? 1 : 0);
