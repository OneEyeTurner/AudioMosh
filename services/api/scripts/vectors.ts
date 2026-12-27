// Writes test/vectors/pass.json with the service's own signer. Run with `npm run vectors`.
// Ed25519 signatures are deterministic, so this writes the same file every time, and
// test/pass.test.ts fails if the signer stops producing it. Every key here is a test key.
import { createPrivateKey, createPublicKey, sign } from "node:crypto";
import { writeFileSync } from "node:fs";

import {
  CLOCK_SKEW_MS,
  PASS_LEN,
  PASS_LIFETIME_MS,
  REQUEST_LEN,
  REQUEST_WINDOW_MS,
  U32_MAX,
  U64_MAX,
  fromHex,
  importSigningKey,
  requestMessage,
  signPass,
  toHex,
} from "../src/pass.ts";

const PKCS8_HEADER = Buffer.from("302e020100300506032b657004220420", "hex");

function nodeKey(seed: Uint8Array) {
  const key = createPrivateKey({ key: Buffer.concat([PKCS8_HEADER, seed]), format: "der", type: "pkcs8" });
  const spki = createPublicKey(key).export({ format: "der", type: "spki" });
  return { key, public: new Uint8Array(spki.subarray(-32)) };
}

const serviceSeed = fromHex("11".repeat(32), 32)!;
const deviceSeed = fromHex("22".repeat(32), 32)!;
const service = nodeKey(serviceSeed);
const device = nodeKey(deviceSeed);
const signer = await importSigningKey(serviceSeed);

const timestampMs = 1_800_000_000_000;
const message = requestMessage(device.public, timestampMs);

const passes = [];
for (const [keyId, discordId] of [
  [1, 80351110224678912n],
  [U32_MAX, U64_MAX],
] as const) {
  const fields = {
    keyId,
    discordId,
    deviceKey: device.public,
    issuedAtMs: timestampMs,
    expiresAtMs: timestampMs + PASS_LIFETIME_MS,
  };
  passes.push({
    key_id: keyId,
    discord_id: discordId.toString(),
    issued_at_ms: fields.issuedAtMs,
    expires_at_ms: fields.expiresAtMs,
    bytes: toHex(await signPass(signer, fields)),
  });
}

const vectors = {
  note: "Written by services/api/scripts/vectors.ts. Test keys only.",
  constants: {
    pass_len: PASS_LEN,
    request_len: REQUEST_LEN,
    pass_lifetime_ms: PASS_LIFETIME_MS,
    clock_skew_ms: CLOCK_SKEW_MS,
    request_window_ms: REQUEST_WINDOW_MS,
  },
  service_key: { seed: toHex(serviceSeed), public: toHex(service.public) },
  device_key: { seed: toHex(deviceSeed), public: toHex(device.public) },
  request: {
    timestamp_ms: timestampMs,
    message: toHex(message),
    signature: toHex(sign(null, message, device.key)),
  },
  passes,
};

writeFileSync(new URL("../test/vectors/pass.json", import.meta.url), `${JSON.stringify(vectors, null, 2)}\n`);
