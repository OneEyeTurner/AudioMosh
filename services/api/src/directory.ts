// The friend directory: what one device files so that its account's Discord friends can find it.
// docs/design/friend-directory.md says what is stored, for how long and who may read it.
//
// The Worker (src/index.ts) holds the seed, so it hashes, seals and opens. The `Directory` object
// stores what it is given and never sees a Discord id, a token or a device key.

import { DurableObject } from "cloudflare:workers";

import { PASS_LIFETIME_MS, U64_MAX, fromHex, toHex } from "./pass.ts";

/** The most friends looked up for one check-in, as `friends::MAX_FRIENDS` in mosh-core. */
export const MAX_FRIENDS = 1000;
/** The most devices one account keeps. */
export const MAX_DEVICES = 4;
/** The most devices one check-in is answered with. */
export const MAX_ANSWERED = 128;
/** How long a removal is remembered: twice the window of a signed request. */
export const REMOVED_MS = 10 * 60 * 1000;

const DAY_MS = 24 * 60 * 60 * 1000;
const MAX_TOKEN_CHARS = 512;
// Printable ASCII with no space: safe in a header, and wider than any token Discord issues.
const TOKEN = /^[\x21-\x7e]+$/;
const SNOWFLAKE = /^[1-9][0-9]{0,19}$/;
const RELATIONSHIP_FRIEND = 1;

const encoder = new TextEncoder();

/** A Discord user id as Discord writes it: a decimal string that fits a u64 and is not zero. */
export function parseSnowflake(value: unknown): bigint | null {
  if (typeof value !== "string" || !SNOWFLAKE.test(value)) return null;
  const id = BigInt(value);
  return id <= U64_MAX ? id : null;
}

/** A request a device signed. `token` is null when the body holds none. */
export interface SignedRequest {
  token: string | null;
  deviceKey: Uint8Array;
  timestampMs: number;
  signature: Uint8Array;
}

export type TokenRequest = SignedRequest & { token: string };

const FIELDS = ["device_key", "signature", "timestamp_ms"].join();
const FIELDS_WITH_TOKEN = ["device_key", "signature", "timestamp_ms", "token"].join();

/**
 * Accepts exactly `device_key`, `signature`, `timestamp_ms` and perhaps `token`, each once and in
 * its one encoding. White space between them is free, and so is their order.
 */
export function parseSigned(text: string): SignedRequest | null {
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof body !== "object" || body === null || Array.isArray(body)) return null;
  // Writing the parsed body again gives each key once, a number in plain digits and a string with
  // no escape. No field holds white space, so a body that differs said one of them another way.
  if (JSON.stringify(body) !== text.replace(/\s/g, "")) return null;
  const fields = Object.keys(body).sort().join();
  if (fields !== FIELDS && fields !== FIELDS_WITH_TOKEN) return null;
  const { token = null, device_key, timestamp_ms, signature } = body as Record<string, unknown>;
  if (fields === FIELDS_WITH_TOKEN) {
    if (typeof token !== "string" || token.length > MAX_TOKEN_CHARS || !TOKEN.test(token)) return null;
  }
  if (typeof device_key !== "string" || typeof signature !== "string") return null;
  if (typeof timestamp_ms !== "number" || !Number.isSafeInteger(timestamp_ms) || timestamp_ms < 0) return null;
  const deviceKey = fromHex(device_key, 32);
  const signatureBytes = fromHex(signature, 64);
  if (!deviceKey || !signatureBytes) return null;
  return { token: token as string | null, deviceKey, timestampMs: timestamp_ms, signature: signatureBytes };
}

/** `parseSigned` for a request that must carry a token. */
export function parseTokenRequest(text: string): TokenRequest | null {
  const asked = parseSigned(text);
  return asked && asked.token !== null ? { ...asked, token: asked.token } : null;
}

function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

function u64(value: bigint): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, value);
  return out;
}

const tokenHash = async (token: string) => new Uint8Array(await crypto.subtle.digest("SHA-256", encoder.encode(token)));

/** The message a device signs to check in: its key, the time and the token it sends. */
export async function checkInMessage({ deviceKey, timestampMs, token }: TokenRequest): Promise<Uint8Array> {
  const domain = encoder.encode("audiomosh-directory-v1");
  return concat(domain, deviceKey, u64(BigInt(timestampMs)), await tokenHash(token));
}

/** The message a device signs to remove itself, or with a token, every device of the account. */
export async function removeMessage({ deviceKey, timestampMs, token }: SignedRequest): Promise<Uint8Array> {
  const domain = encoder.encode("audiomosh-directory-remove-v1");
  const tail = token === null ? new Uint8Array() : await tokenHash(token);
  return concat(domain, deviceKey, u64(BigInt(timestampMs)), tail);
}

/** When a check-in at `nowMs` runs out: the end of the UTC day a pass's lifetime later. */
export function expiresAt(nowMs: number): number {
  return (Math.floor((nowMs + PASS_LIFETIME_MS) / DAY_MS) + 1) * DAY_MS;
}

/**
 * The friends in Discord's answer to `GET /users/@me/relationships`, each once, the lowest ids
 * first, at most `MAX_FRIENDS`. Null when the text is not a JSON array. An entry that does not
 * read is left out. `parse_relationships` in mosh-core takes the same ones.
 */
export function friendIds(text: string): bigint[] | null {
  let entries: unknown;
  try {
    entries = JSON.parse(text);
  } catch {
    return null;
  }
  if (!Array.isArray(entries)) return null;
  const ids = new Set<bigint>();
  for (const entry of entries as unknown[]) {
    const { type, user } = (entry ?? {}) as { type?: unknown; user?: unknown };
    if (type !== RELATIONSHIP_FRIEND) continue;
    const id = parseSnowflake((user as { id?: unknown } | null | undefined)?.id);
    if (id !== null) ids.add(id);
  }
  return [...ids].sort((a, b) => (a < b ? -1 : 1)).slice(0, MAX_FRIENDS);
}

/** One listed device as the object stores it. */
export interface Row {
  account: Uint8Array;
  device: Uint8Array;
  sealed: Uint8Array;
  expiresMs: number;
}

const NONCE_LEN = 12;

/** What a row's seal covers besides the key, so that a row moved or re-dated does not open. */
const sealedFor = ({ account, device, expiresMs }: Omit<Row, "sealed">) =>
  concat(account, device, u64(BigInt(expiresMs)));

async function hmacKey(raw: Uint8Array): Promise<CryptoKey> {
  return crypto.subtle.importKey("raw", raw, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
}

const hmac = async (key: CryptoKey, ...parts: Uint8Array[]) =>
  new Uint8Array(await crypto.subtle.sign("HMAC", key, concat(...parts)));

/** Everything the directory derives from the pass signing seed. */
export async function directoryKeys(seed: Uint8Array) {
  const k = await hmacKey(await hmac(await hmacKey(seed), encoder.encode("audiomosh-directory-v1")));
  const device = encoder.encode("device");
  const seal = encoder.encode("seal");
  const aesKey = async (id: bigint, usage: "encrypt" | "decrypt") =>
    crypto.subtle.importKey("raw", await hmac(k, seal, u64(id)), "AES-GCM", false, [usage]);
  return {
    /** Changes with the seed, which is how the object learns that its rows are another seed's. */
    check: toHex(await hmac(k, encoder.encode("check"))),
    // One buffer, not `concat`: a check-in makes this hash once for each of 1,000 friends.
    async account(id: bigint): Promise<Uint8Array> {
      const message = new Uint8Array(15);
      message.set(encoder.encode("account"));
      new DataView(message.buffer).setBigUint64(7, id);
      return new Uint8Array(await crypto.subtle.sign("HMAC", k, message));
    },
    device: (deviceKey: Uint8Array) => hmac(k, device, deviceKey),
    /** The device key under a key made from the account's id: the nonce and then the ciphertext. */
    async seal(id: bigint, row: Omit<Row, "sealed">, deviceKey: Uint8Array): Promise<Uint8Array> {
      const iv = crypto.getRandomValues(new Uint8Array(NONCE_LEN));
      const algorithm = { name: "AES-GCM", iv, additionalData: sealedFor(row) };
      return concat(iv, new Uint8Array(await crypto.subtle.encrypt(algorithm, await aesKey(id, "encrypt"), deviceKey)));
    },
    /** The device key in `row`, or null when the row was not sealed for this id as it stands. */
    async open(id: bigint, row: Row): Promise<Uint8Array | null> {
      const algorithm = { name: "AES-GCM", iv: row.sealed.subarray(0, NONCE_LEN), additionalData: sealedFor(row) };
      try {
        const sealed = row.sealed.subarray(NONCE_LEN);
        return new Uint8Array(await crypto.subtle.decrypt(algorithm, await aesKey(id, "decrypt"), sealed));
      } catch {
        return null;
      }
    },
  };
}

const LIMITER_ENTRIES = 4096;

/** A token bucket a key, in memory: `burst` at once, then one every `refillMs`. */
class Limiter {
  private readonly buckets = new Map<string, { tokens: number; atMs: number }>();
  private readonly burst: number;
  private readonly refillMs: number;

  constructor(burst: number, refillMs: number) {
    this.burst = burst;
    this.refillMs = refillMs;
  }

  take(key: string, nowMs: number): boolean {
    const last = this.buckets.get(key);
    const tokens = last
      ? Math.min(this.burst, last.tokens + Math.max(0, nowMs - last.atMs) / this.refillMs)
      : this.burst;
    const allowed = tokens >= 1;
    // Set again at the end of the map, so the entry dropped is the one unused the longest.
    this.buckets.delete(key);
    this.buckets.set(key, { tokens: allowed ? tokens - 1 : tokens, atMs: nowMs });
    if (this.buckets.size > LIMITER_ENTRIES) this.buckets.delete(this.buckets.keys().next().value!);
    return allowed;
  }
}

export interface CheckIn extends Row {
  /** `directoryKeys().check` of the seed that made these hashes. */
  check: string;
  /** The request's own timestamp, by the device's clock. */
  signedMs: number;
  /** When the Worker got the request. */
  receivedMs: number;
  /** The account hashes to look up, in hex. */
  friends: string[];
}

export interface Removal {
  check: string;
  kind: "device" | "account";
  hash: Uint8Array;
  /** The request's own timestamp, by the device's clock. */
  signedMs: number;
  /** When the Worker applied it. */
  atMs: number;
}

type StoredRow = { account: ArrayBuffer; device: ArrayBuffer; sealed: ArrayBuffer; expires_ms: number };

export class Directory extends DurableObject<unknown> {
  private check: string | undefined;
  private readonly checkIns = new Limiter(4, 5 * 60 * 1000);
  private readonly removals = new Limiter(4, 30 * 1000);
  // Removals of a device that had no row. Kept here and not in a table, so that removals signed
  // by keys minted for the purpose write nothing. A check-in still in flight for such a device
  // finds its removal here, since the object stays in memory while requests reach it.
  private readonly unlisted = new Map<string, { signedMs: number; atMs: number }>();

  constructor(ctx: DurableObjectState, env: unknown) {
    super(ctx, env);
    ctx.storage.sql.exec(`
      CREATE TABLE IF NOT EXISTS devices (
        device BLOB PRIMARY KEY, account BLOB NOT NULL, sealed BLOB NOT NULL, expires_ms INTEGER NOT NULL
      ) WITHOUT ROWID;
      CREATE INDEX IF NOT EXISTS devices_account ON devices (account);
      CREATE TABLE IF NOT EXISTS removed (
        hash BLOB PRIMARY KEY, signed_ms INTEGER NOT NULL, at_ms INTEGER NOT NULL
      ) WITHOUT ROWID;
    `);
  }

  admitCheckIn(account: Uint8Array, nowMs: number): boolean {
    return this.checkIns.take(toHex(account), nowMs);
  }

  /** `hash` is the device's, or for a removal of a whole account, the account's. */
  admitRemoval(hash: Uint8Array, nowMs: number): boolean {
    return this.removals.take(toHex(hash), nowMs);
  }

  /**
   * Files the device and answers its friends' rows that are in date, at most `MAX_ANSWERED`, the
   * latest to expire first. Null, and nothing filed, when a removal came after this check-in.
   */
  async checkIn(asked: CheckIn): Promise<Row[] | null> {
    this.open(asked.check);
    const sql = this.ctx.storage.sql;
    const { account, device, sealed, expiresMs, signedMs, receivedMs } = asked;
    // Signed no later than the removal was, or already here when it was applied. The first is by
    // the device's clock and catches a replay. The second is by ours and catches a check-in that
    // waited on Discord, whatever its device's clock says.
    const removed = sql.exec(
      "SELECT 1 FROM removed WHERE hash IN (?, ?) AND (signed_ms >= ? OR at_ms >= ?) LIMIT 1",
      account,
      device,
      signedMs,
      receivedMs,
    );
    if (removed.toArray().length > 0) return null;
    const unlisted = this.unlisted.get(toHex(device));
    if (unlisted && receivedMs - unlisted.atMs < REMOVED_MS) {
      if (unlisted.signedMs >= signedMs || unlisted.atMs >= receivedMs) return null;
    }

    // A second check-in on one UTC day changes neither column, and writes nothing.
    const filed = sql.exec(
      `INSERT INTO devices (device, account, sealed, expires_ms) VALUES (?, ?, ?, ?)
       ON CONFLICT (device) DO UPDATE
       SET account = excluded.account, sealed = excluded.sealed, expires_ms = excluded.expires_ms
       WHERE account <> excluded.account OR expires_ms <> excluded.expires_ms`,
      device,
      account,
      sealed,
      expiresMs,
    );
    const wrote = filed.rowsWritten > 0;
    if (wrote) {
      sql.exec(
        `DELETE FROM devices WHERE device IN (
           SELECT device FROM devices WHERE account = ? AND device <> ?
           ORDER BY expires_ms DESC, device LIMIT -1 OFFSET ?)`,
        account,
        device,
        MAX_DEVICES - 1,
      );
    }

    const rows = sql
      .exec<StoredRow>(
        `SELECT account, device, sealed, expires_ms FROM devices
         WHERE account IN (SELECT unhex(value) FROM json_each(?)) AND expires_ms > ?
         ORDER BY expires_ms DESC, device LIMIT ?`,
        JSON.stringify(asked.friends),
        receivedMs,
        MAX_ANSWERED,
      )
      .toArray()
      .map((row) => ({
        account: new Uint8Array(row.account),
        device: new Uint8Array(row.device),
        sealed: new Uint8Array(row.sealed),
        expiresMs: row.expires_ms,
      }));
    if (wrote) await this.wakeWithin(DAY_MS);
    return rows;
  }

  /** Deletes a device's row, or an account's rows, and holds off older check-ins for them. */
  async remove({ check, kind, hash, signedMs, atMs }: Removal): Promise<void> {
    this.open(check);
    const sql = this.ctx.storage.sql;
    const deleted = sql.exec(`DELETE FROM devices WHERE ${kind} = ?`, hash).rowsWritten > 0;
    if (kind === "device" && !deleted) {
      const key = toHex(hash);
      const last = this.unlisted.get(key);
      this.unlisted.delete(key);
      this.unlisted.set(key, {
        signedMs: Math.max(signedMs, last?.signedMs ?? 0),
        atMs: Math.max(atMs, last?.atMs ?? 0),
      });
      if (this.unlisted.size > LIMITER_ENTRIES) this.unlisted.delete(this.unlisted.keys().next().value!);
      return;
    }
    sql.exec(
      `INSERT INTO removed (hash, signed_ms, at_ms) VALUES (?, ?, ?)
       ON CONFLICT (hash) DO UPDATE
       SET signed_ms = max(signed_ms, excluded.signed_ms), at_ms = max(at_ms, excluded.at_ms)`,
      hash,
      signedMs,
      atMs,
    );
    await this.wakeWithin(REMOVED_MS);
  }

  /** Deletes what has run out, and wakes again while anything is left to run out. */
  override async alarm(): Promise<void> {
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    sql.exec("DELETE FROM devices WHERE expires_ms <= ?", now);
    sql.exec("DELETE FROM removed WHERE at_ms <= ?", now - REMOVED_MS);
    const left = sql
      .exec<{ oldest: number | null; devices: number }>(
        "SELECT (SELECT min(at_ms) FROM removed) AS oldest, EXISTS (SELECT 1 FROM devices) AS devices",
      )
      .one();
    const wakes = [left.oldest === null ? null : left.oldest + REMOVED_MS, left.devices ? now + DAY_MS : null];
    const next = wakes.filter((at) => at !== null);
    if (next.length > 0) await this.ctx.storage.setAlarm(Math.min(...next));
  }

  /**
   * Empties the tables when `check` is not the stored word: the seed changed, so no row would be
   * found again, and whoever holds the old seed could still open them.
   */
  private open(check: string): void {
    if (this.check === check) return;
    const { kv, sql } = this.ctx.storage;
    if (kv.get("check") !== check) {
      sql.exec("DELETE FROM devices; DELETE FROM removed");
      kv.put("check", check);
    }
    this.check = check;
  }

  private async wakeWithin(ms: number): Promise<void> {
    const at = Date.now() + ms;
    const set = await this.ctx.storage.getAlarm();
    if (set === null || set > at) await this.ctx.storage.setAlarm(at);
  }
}
