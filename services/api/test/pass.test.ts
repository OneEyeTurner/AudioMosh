import { describe, expect, it } from "vitest";

import {
  CLOCK_SKEW_MS,
  PASS_LEN,
  PASS_LIFETIME_MS,
  REQUEST_LEN,
  REQUEST_WINDOW_MS,
  fromHex,
  importSigningKey,
  requestMessage,
  signPass,
  toHex,
  verifyRequest,
} from "../src/pass.ts";
import vectors from "./vectors/pass.json";

// crates/mosh-core/src/pass.rs reads the same file: it verifies these passes and builds this
// request. A layout change on either side fails one of the two test runs.
describe("the vectors shared with mosh-core", () => {
  const deviceKey = fromHex(vectors.device_key.public, 32)!;

  it("has this service's constants", () => {
    expect(vectors.constants).toEqual({
      pass_len: PASS_LEN,
      request_len: REQUEST_LEN,
      pass_lifetime_ms: PASS_LIFETIME_MS,
      clock_skew_ms: CLOCK_SKEW_MS,
      request_window_ms: REQUEST_WINDOW_MS,
    });
  });

  it("holds the passes the signer writes", async () => {
    const key = await importSigningKey(fromHex(vectors.service_key.seed, 32)!);
    expect(vectors.passes.length).toBeGreaterThan(0);
    for (const vector of vectors.passes) {
      const pass = await signPass(key, {
        keyId: vector.key_id,
        discordId: BigInt(vector.discord_id),
        deviceKey,
        issuedAtMs: vector.issued_at_ms,
        expiresAtMs: vector.expires_at_ms,
      });
      expect(toHex(pass)).toBe(vector.bytes);
    }
  });

  it("holds the request a device signs", async () => {
    const { timestamp_ms, message, signature } = vectors.request;
    expect(toHex(requestMessage(deviceKey, timestamp_ms))).toBe(message);
    expect(await verifyRequest(deviceKey, timestamp_ms, fromHex(signature, 64)!)).toBe(true);
    expect(await verifyRequest(deviceKey, timestamp_ms + 1, fromHex(signature, 64)!)).toBe(false);
  });
});

describe("fromHex", () => {
  it("reads only lowercase hex of the exact length", () => {
    expect(fromHex("00ff", 2)).toEqual(new Uint8Array([0, 255]));
    expect(fromHex("00FF", 2)).toBeNull();
    expect(fromHex("00ff", 3)).toBeNull();
    expect(fromHex("00f", 2)).toBeNull();
    expect(fromHex("0x00", 2)).toBeNull();
  });
});
