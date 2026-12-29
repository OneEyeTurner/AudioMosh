// The pass and the request proof, byte for byte as crates/mosh-core/src/pass.rs reads them. That
// file documents both layouts. test/vectors/pass.json holds both sides to the same bytes.

const encoder = new TextEncoder();
const PASS_DOMAIN = encoder.encode("audiomosh-pass-v1");
const REQUEST_DOMAIN = encoder.encode("audiomosh-pass-request-v1");
const VERSION = 1;
const SIGNED_LEN = 78;

export const PASS_LEN = 142;
export const REQUEST_LEN = 65;
export const PASS_LIFETIME_MS = 7 * 24 * 60 * 60 * 1000;
export const CLOCK_SKEW_MS = 5 * 60 * 1000;
/** How far a request's timestamp may be from the service's clock, either way. */
export const REQUEST_WINDOW_MS = 5 * 60 * 1000;

export const U32_MAX = 0xffff_ffff;
export const U64_MAX = 0xffff_ffff_ffff_ffffn;

export interface PassFields {
  /** A u32. */
  keyId: number;
  /** A u64. */
  discordId: bigint;
  /** 32 bytes. */
  deviceKey: Uint8Array;
  issuedAtMs: number;
  expiresAtMs: number;
}

const HEX = /^(?:[0-9a-f]{2})*$/;

/** Reads lowercase hex of exactly `length` bytes. Anything else is `null`. */
export function fromHex(text: string, length: number): Uint8Array | null {
  if (text.length !== length * 2 || !HEX.test(text)) return null;
  const out = new Uint8Array(length);
  for (let i = 0; i < length; i++) out[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
  return out;
}

// A table, because a check-in writes 1,000 hashes in hex and a callback a byte costs real CPU.
const HEX_OF_BYTE = Array.from({ length: 256 }, (_, byte) => byte.toString(16).padStart(2, "0"));

export function toHex(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i++) text += HEX_OF_BYTE[bytes[i]!];
  return text;
}

/** The message a device signs to ask for a pass. */
export function requestMessage(deviceKey: Uint8Array, timestampMs: number): Uint8Array {
  const out = new Uint8Array(REQUEST_LEN);
  out.set(REQUEST_DOMAIN, 0);
  out.set(deviceKey, 25);
  new DataView(out.buffer).setBigUint64(57, BigInt(timestampMs));
  return out;
}

/**
 * Every encoding of a curve point of order 1, 2, 4 or 8. Some signature verifies under such a key
 * for anyone, so a pass for one would bind an account to a key nobody has to hold.
 * crates/mosh-core/src/pass.rs refuses the same keys in a pass.
 */
export const SMALL_ORDER_KEYS: ReadonlySet<string> = new Set([
  // The eight points, each in its canonical encoding.
  "0100000000000000000000000000000000000000000000000000000000000000",
  "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
  "0000000000000000000000000000000000000000000000000000000000000000",
  "0000000000000000000000000000000000000000000000000000000000000080",
  "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
  "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
  "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
  "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
  // The same points written with the sign bit on an x of zero, or with a y of p or more.
  "0100000000000000000000000000000000000000000000000000000000000080",
  "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
  "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
  "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
  "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
  "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
]);

/**
 * Whether `signature` is the device's own over `message`. A key that is no key, or one of
 * `SMALL_ORDER_KEYS`, is `false`.
 */
export async function verifyDevice(deviceKey: Uint8Array, message: Uint8Array, signature: Uint8Array): Promise<boolean> {
  if (SMALL_ORDER_KEYS.has(toHex(deviceKey))) return false;
  try {
    const key = await crypto.subtle.importKey("raw", deviceKey, "Ed25519", false, ["verify"]);
    return await crypto.subtle.verify("Ed25519", key, signature, message);
  } catch {
    return false;
  }
}

/** `verifyDevice` over the request for a pass. */
export function verifyRequest(deviceKey: Uint8Array, timestampMs: number, signature: Uint8Array): Promise<boolean> {
  return verifyDevice(deviceKey, requestMessage(deviceKey, timestampMs), signature);
}

// PKCS #8 for an Ed25519 private key is this fixed header and then the 32-byte seed (RFC 8410).
const PKCS8_HEADER = fromHex("302e020100300506032b657004220420", 16)!;

/** Imports the service's signing key from its 32-byte seed. */
export function importSigningKey(seed: Uint8Array): Promise<CryptoKey> {
  const pkcs8 = new Uint8Array(PKCS8_HEADER.length + seed.length);
  pkcs8.set(PKCS8_HEADER, 0);
  pkcs8.set(seed, PKCS8_HEADER.length);
  return crypto.subtle.importKey("pkcs8", pkcs8, "Ed25519", false, ["sign"]);
}

/** Encodes and signs a pass. */
export async function signPass(key: CryptoKey, fields: PassFields): Promise<Uint8Array> {
  const out = new Uint8Array(PASS_LEN);
  const view = new DataView(out.buffer);
  out.set(PASS_DOMAIN, 0);
  out[17] = VERSION;
  view.setUint32(18, fields.keyId);
  view.setBigUint64(22, fields.discordId);
  out.set(fields.deviceKey, 30);
  view.setBigUint64(62, BigInt(fields.issuedAtMs));
  view.setBigUint64(70, BigInt(fields.expiresAtMs));
  const signature = await crypto.subtle.sign("Ed25519", key, out.subarray(0, SIGNED_LEN));
  out.set(new Uint8Array(signature), SIGNED_LEN);
  return out;
}
