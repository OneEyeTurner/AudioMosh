// The friend directory as its callers see it, inside workerd with its real Durable Object. The
// messages a device signs are built here from docs/design/friend-directory.md and not taken from
// src/, so a change to the bytes on the wire fails these tests.
import { reset, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { beforeEach, describe, expect, it } from "vitest";

import { checkInMessage, removeMessage } from "../src/directory.ts";
import worker, { type Env, handle } from "../src/index.ts";
import { SMALL_ORDER_KEYS, fromHex, requestMessage, toHex } from "../src/pass.ts";
import { type Account, APP_ID, FRIEND_ID, ME, REDIRECTED_TOKEN, discord as newDiscord, relationship } from "./discord.ts";
import shared from "./vectors/directory.json";
import vectors from "./vectors/pass.json";

const PAGE = "https://audiomosh.party";
const HOUR = 60 * 60 * 1000;
const DAY = 24 * HOUR;
const MINUTE = 60 * 1000;
/** Noon UTC, so that a test can step a few hours either way within the day. */
const NOON = Date.UTC(2027, 0, 15, 12);
/** A check-in on the day of `ms` runs out as this day's UTC midnight begins. */
const runsOut = (ms: number) => Date.UTC(1970, 0, 1) + (Math.floor(ms / DAY) + 8) * DAY;

const ENV: Env = {
  DISCORD_APP_ID: APP_ID,
  PASS_KEY_ID: "1",
  PASS_SIGNING_KEY: vectors.service_key.seed,
  DIRECTORY: env.DIRECTORY,
};
const OTHER_SEED = "07".repeat(32);

let discord: ReturnType<typeof newDiscord>;
let clock: number;

beforeEach(async () => {
  await reset();
  discord = newDiscord();
  clock = NOON;
});

const encoder = new TextEncoder();

function bytes(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, part) => n + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

function u64(value: number | bigint): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(value));
  return out;
}

const sha256 = async (text: string) => new Uint8Array(await crypto.subtle.digest("SHA-256", encoder.encode(text)));

interface Device {
  key: string;
  sign: (message: Uint8Array) => Promise<string>;
}

async function newDevice(): Promise<Device> {
  const pair = (await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"])) as CryptoKeyPair;
  const raw = new Uint8Array((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  return {
    key: toHex(raw),
    sign: async (message) => toHex(new Uint8Array(await crypto.subtle.sign("Ed25519", pair.privateKey, message))),
  };
}

async function checkInBody(device: Device, token: string, timestamp_ms = clock) {
  const message = bytes(
    encoder.encode("audiomosh-directory-v1"),
    fromHex(device.key, 32)!,
    u64(timestamp_ms),
    await sha256(token),
  );
  return { token, device_key: device.key, timestamp_ms, signature: await device.sign(message) };
}

async function removeBody(device: Device, token?: string, timestamp_ms = clock) {
  const tail = token === undefined ? new Uint8Array() : await sha256(token);
  const message = bytes(
    encoder.encode("audiomosh-directory-remove-v1"),
    fromHex(device.key, 32)!,
    u64(timestamp_ms),
    tail,
  );
  return { ...(token === undefined ? {} : { token }), device_key: device.key, timestamp_ms, signature: await device.sign(message) };
}

function request(path: string, body: unknown, headers: Record<string, string> = {}) {
  return new Request(`https://api.audiomosh.party${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", ...headers },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });
}

const send = (path: string, body: unknown, change: Partial<Env> = {}) =>
  handle(request(path, body), { ...ENV, ...change }, { fetch: discord.fetch, now: () => clock });

interface Answer {
  expires_at_ms: number;
  friends: { id: string; devices: string[] }[];
}

async function checkIn(who: Account, device: Device, change: Partial<Env> = {}): Promise<Answer> {
  const response = await send("/v1/directory", await checkInBody(device, who.token), change);
  expect(response.status).toBe(200);
  return response.json();
}

/** What `who` sees, checked in from a device of its own. */
const seenBy = async (who: Account, change: Partial<Env> = {}) =>
  (await checkIn(who, await newDevice(), change)).friends;

const listing = (who: Account, ...devices: Device[]) => ({ id: who.id, devices: devices.map((d) => d.key).sort() });

async function remove(device: Device, who?: Account) {
  const response = await send("/v1/directory/remove", await removeBody(device, who?.token));
  expect(response.status).toBe(200);
  expect(await response.json()).toEqual({ ok: true });
}

async function refusal(response: Response) {
  expect(response.headers.get("content-type")).toBe("application/json");
  return [response.status, ((await response.json()) as { error: string }).error];
}

/** Two accounts that are friends on Discord, with a device each. */
async function pair() {
  const ada = discord.account();
  const bix = discord.account();
  discord.befriend(ada, bix);
  return { ada, bix, adaDevice: await newDevice(), bixDevice: await newDevice() };
}

/** The object's tables, for what the service promises about what it keeps. */
function stored<T>(read: (sql: SqlStorage) => T): Promise<T> {
  return runInDurableObject(env.DIRECTORY.getByName("v1"), (_object, state) => read(state.storage.sql));
}

/** Every row, its blobs in hex: `toEqual` does not look inside an ArrayBuffer. */
const storedRows = () =>
  stored((sql) =>
    sql
      .exec("SELECT * FROM devices")
      .toArray()
      .map((row) =>
        Object.fromEntries(
          Object.entries(row).map(([column, v]) => [column, v instanceof ArrayBuffer ? toHex(new Uint8Array(v)) : String(v)]),
        ),
      ),
  );
const relationshipCalls = () => discord.calls.filter((c) => c.path === "/users/@me/relationships").length;
const runAlarm = () => runDurableObjectAlarm(env.DIRECTORY.getByName("v1"));

describe("the vectors shared with mosh-core", () => {
  const signed = {
    deviceKey: fromHex(shared.device_key, 32)!,
    timestampMs: shared.timestamp_ms,
    signature: new Uint8Array(64),
  };

  it("signs the bytes mosh-core signs", async () => {
    expect(toHex(await checkInMessage({ ...signed, token: shared.token }))).toBe(shared.check_in_message);
    expect(toHex(await removeMessage({ ...signed, token: null }))).toBe(shared.remove_device_message);
    expect(toHex(await removeMessage({ ...signed, token: shared.token }))).toBe(shared.remove_account_message);
  });

  it("answers in the shape mosh-core parses", async () => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    const answer = await checkIn(bix, await newDevice());
    const sample = JSON.parse(shared.answer.body) as Answer;
    expect(Object.keys(answer)).toEqual(Object.keys(sample));
    expect(Object.keys(answer.friends[0]!)).toEqual(Object.keys(sample.friends[0]!));
    expect(answer.friends).toEqual([listing(ada, adaDevice)]);
  });
});

describe("POST /v1/directory", () => {
  it("files the caller's device, and a friend's check-in reads it", async () => {
    const { ada, bix, adaDevice, bixDevice } = await pair();
    expect(await checkIn(ada, adaDevice)).toEqual({ expires_at_ms: runsOut(NOON), friends: [] });
    expect((await checkIn(bix, bixDevice)).friends).toEqual([listing(ada, adaDevice)]);
    expect((await checkIn(ada, adaDevice)).friends).toEqual([listing(bix, bixDevice)]);
  });

  it("asks Discord about the caller's own token, with a timeout and no redirect", async () => {
    const ada = discord.account();
    await checkIn(ada, await newDevice());
    const call = { token: ada.token, redirect: "manual", hasTimeout: true };
    expect(discord.calls).toEqual([
      { path: "/oauth2/@me", ...call },
      { path: "/users/@me/relationships", ...call },
    ]);
  });

  it("answers a caller with nothing about anyone who is not its Discord friend", async () => {
    const ada = discord.account();
    await checkIn(ada, await newDevice());
    // Blocked, and requests either way, are not friends.
    const cy = discord.account({ friends: [2, 3, 4].map((type) => relationship(ada.id, type)) });
    expect(await seenBy(cy)).toEqual([]);
    expect(await seenBy(discord.account())).toEqual([]);
  });

  it.each(["id", "discord_id", "friends"])("has no place for a caller to name %s", async (field) => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    discord.calls.length = 0;
    const body = { ...(await checkInBody(await newDevice(), bix.token)), [field]: ada.id };
    expect(await refusal(await send("/v1/directory", body))).toEqual([400, "bad_request"]);
    expect(discord.calls).toEqual([]);
  });

  it("answers an expiry rounded to the end of a UTC day, 7 to 8 days out", async () => {
    const ada = discord.account();
    const device = await newDevice();
    const midnight = NOON - 12 * HOUR;
    for (const at of [midnight, midnight + DAY - 1]) {
      clock = at;
      expect((await checkIn(ada, device)).expires_at_ms).toBe(midnight + 8 * DAY);
    }
  });

  it("names friends by id and devices by their bytes, and says nothing of when", async () => {
    const [ada, bix, cy] = [discord.account(), discord.account(), discord.account()];
    discord.befriend(cy, bix, ada);
    const devices = await Promise.all([newDevice(), newDevice(), newDevice()]);
    const sorted = [...devices].sort((a, b) => (a.key < b.key ? -1 : 1));
    // Filed in the reverse order of the answer, a day apart.
    await checkIn(bix, await newDevice());
    for (const device of [...sorted].reverse()) {
      clock += DAY;
      await checkIn(ada, device);
    }
    const { friends } = await checkIn(cy, await newDevice());
    expect(friends.map((f) => Object.keys(f))).toEqual([
      ["id", "devices"],
      ["id", "devices"],
    ]);
    expect(friends.map((f) => f.id)).toEqual([ada.id, bix.id]);
    expect(friends[0]!.devices).toEqual(sorted.map((d) => d.key));
  });

  describe("refuses, and files nothing,", () => {
    // `token-1` and `token-2` are good tokens in each of these, so only the named fault refuses.
    beforeEach(async () => void (await pair()));

    async function refused(body: unknown, change: Partial<Env> = {}) {
      const result = await refusal(await send("/v1/directory", body, change));
      expect(await storedRows()).toEqual([]);
      return { result, asked: discord.calls.map((c) => c.path) };
    }

    it.each([
      ["a token of another application", { appId: "1111111111111111111" }, 403, "wrong_application"],
      ["a token without identify", { scopes: ["relationships.read"] }, 403, "missing_scope"],
    ])("%s", async (_name, change, status, error) => {
      const who = discord.account(change);
      const { result, asked } = await refused(await checkInBody(await newDevice(), who.token));
      expect(result).toEqual([status, error]);
      expect(asked).toEqual(["/oauth2/@me"]);
    });

    it("a token Discord refuses", async () => {
      const { result } = await refused(await checkInBody(await newDevice(), "nobody"));
      expect(result).toEqual([401, "discord_refused_token"]);
    });

    it("a signature by another key", async () => {
      const body = await checkInBody(await newDevice(), "token-1");
      const signature = (await checkInBody(await newDevice(), "token-1")).signature;
      expect(await refused({ ...body, signature })).toEqual({ result: [401, "bad_signature"], asked: [] });
    });

    it("a check-in signed for one token and sent with another", async () => {
      const body = await checkInBody(await newDevice(), "token-1");
      expect(await refused({ ...body, token: "token-2" })).toEqual({ result: [401, "bad_signature"], asked: [] });
    });

    it("a request for a pass", async () => {
      const device = await newDevice();
      const signature = await device.sign(requestMessage(fromHex(device.key, 32)!, clock));
      const body = { token: "token-1", device_key: device.key, timestamp_ms: clock, signature };
      expect(await refused(body)).toEqual({ result: [401, "bad_signature"], asked: [] });
    });

    it.each([
      ["a removal of this device", undefined],
      ["a removal of the account", "token-1"],
    ])("%s", async (_name, token) => {
      const body = await removeBody(await newDevice(), token);
      expect(await refused({ ...body, token: "token-1" })).toEqual({ result: [401, "bad_signature"], asked: [] });
    });

    it("a device key of small order", async () => {
      const [device_key] = SMALL_ORDER_KEYS;
      const body = { token: "token-1", device_key, timestamp_ms: clock, signature: `01${"00".repeat(63)}` };
      expect(await refused(body)).toEqual({ result: [401, "bad_signature"], asked: [] });
    });

    it.each([-5 * MINUTE - 1, 5 * MINUTE + 1])("a timestamp %d ms from the clock", async (off) => {
      const body = await checkInBody(await newDevice(), "token-1", clock + off);
      expect(await refused(body)).toEqual({ result: [400, "stale_timestamp"], asked: [] });
    });

    it("no token at all", async () => {
      expect(await refused(await removeBody(await newDevice()))).toEqual({ result: [400, "bad_request"], asked: [] });
    });

    it("a body over the limit", async () => {
      const body = await checkInBody(await newDevice(), "a".repeat(4096));
      expect((await refused(body)).result).toEqual([413, "body_too_large"]);
    });

    it.each([
      ["no signing key", { PASS_SIGNING_KEY: "" }],
      ["no directory bound", { DIRECTORY: undefined }],
    ])("the service has %s", async (_name, change) => {
      const body = await checkInBody(await newDevice(), "token-1");
      expect(await refused(body, change)).toEqual({ result: [500, "misconfigured"], asked: [] });
    });

    it.each([
      ["an error from Discord", () => Response.json({ message: "oops" }, { status: 500 }), 502, "discord_unavailable"],
      ["a rate limit from Discord", () => Response.json({}, { status: 429 }), 502, "discord_unavailable"],
      ["a redirect", () => new Response(null, { status: 302, headers: { location: "https://x.invalid/" } }), 502, "discord_unavailable"],
      ["an answer that is no list", () => Response.json({ friends: [] }), 502, "discord_unavailable"],
      ["an answer that is not JSON", () => new Response("<html>"), 502, "discord_unavailable"],
      ["a timeout", () => Promise.reject(new DOMException("timed out", "TimeoutError")), 502, "discord_unavailable"],
      ["a refused token", () => new Response(null, { status: 401 }), 401, "discord_refused_token"],
    ])("when the friends request meets %s", async (_name, answer, status, error) => {
      const who = discord.account();
      discord.meanwhile.set(who.token, answer);
      expect((await refused(await checkInBody(await newDevice(), who.token))).result).toEqual([status, error]);
    });
  });

  describe("files the device and answers no friends", () => {
    async function filedButAnsweredNothing(who: Account, friend: Account) {
      const friendDevice = await newDevice();
      await checkIn(friend, friendDevice);
      discord.calls.length = 0;
      const device = await newDevice();
      expect((await checkIn(who, device)).friends).toEqual([]);
      const read = relationshipCalls();
      expect(await seenBy(friend)).toEqual([listing(who, device)]);
      return read;
    }

    it("when the token may not read the friends list, which it then never asks for", async () => {
      const who = discord.account({ scopes: ["identify"] });
      const friend = discord.account();
      discord.befriend(who, friend);
      expect(await filedButAnsweredNothing(who, friend)).toBe(0);
    });

    it("when Discord forbids the friends list", async () => {
      const [who, friend] = [discord.account(), discord.account()];
      discord.befriend(who, friend);
      discord.meanwhile.set(who.token, () => new Response(null, { status: 403 }));
      await filedButAnsweredNothing(who, friend);
    });

    /** A friends list of exactly `size` bytes, sent in pieces with no length stated. */
    function listOf(friend: Account, size: number) {
      const list = JSON.stringify([relationship(friend.id)]);
      const whole = encoder.encode(list + " ".repeat(size - list.length));
      return () =>
        new Response(
          new ReadableStream({
            // A byte stream, as `fetch` gives.
            type: "bytes",
            start(controller: ReadableByteStreamController) {
              for (let at = 0; at < whole.length; at += 65536) controller.enqueue(whole.slice(at, at + 65536));
              controller.close();
            },
          }),
        );
    }

    it("when the friends list is over 1 MiB, and reads one of exactly 1 MiB", async () => {
      const [who, friend] = [discord.account(), discord.account()];
      discord.befriend(who, friend);
      discord.meanwhile.set(who.token, listOf(friend, 1024 * 1024 + 1));
      await filedButAnsweredNothing(who, friend);
      discord.meanwhile.set(who.token, listOf(friend, 1024 * 1024));
      expect((await seenBy(who)).map((f) => f.id)).toEqual([friend.id]);
    });
  });

  it("looks up 1000 friends, the lowest ids first", async () => {
    const who = discord.account();
    const [last, first] = [discord.account({ id: "900000000000000000" }), discord.account({ id: "5" })];
    const [firstDevice, lastDevice] = [await newDevice(), await newDevice()];
    await checkIn(last, lastDevice);
    await checkIn(first, firstDevice);
    // 999 accounts between them that never signed in, listed from the highest id down.
    const others = Array.from({ length: 999 }, (_, i) => relationship(String(200000000000000000n + BigInt(i))));
    who.friends = [relationship(last.id), ...others.slice(1).reverse(), relationship(first.id)];
    expect((await seenBy(who)).map((f) => f.id)).toEqual([first.id, last.id]);
    who.friends.push(others[0]!);
    expect((await seenBy(who)).map((f) => f.id)).toEqual([first.id]);
  });

  it("answers at most 128 devices, those that expire latest first", async () => {
    const reader = discord.account();
    const friends = Array.from({ length: 33 }, () => discord.account());
    discord.befriend(reader, ...friends);
    const [early, ...late] = friends;
    for (const friend of [early!, ...late]) {
      for (let i = 0; i < 4; i++) await checkIn(friend, await newDevice());
      if (friend === early) clock += DAY;
    }
    const seen = await seenBy(reader);
    expect(seen.map((f) => f.id)).toEqual(late.map((f) => f.id));
    expect(seen.flatMap((f) => f.devices)).toHaveLength(128);
  });

  it("keeps 4 devices an account, and pushes out the one that expires first", async () => {
    const { ada, bix } = await pair();
    const devices = await Promise.all(Array.from({ length: 5 }, newDevice));
    for (const device of devices) {
      await checkIn(ada, device);
      clock += DAY;
    }
    expect(await seenBy(bix)).toEqual([listing(ada, ...devices.slice(1))]);
  });

  it("keeps the device that just checked in when all 5 expire on one day", async () => {
    const { ada, bix } = await pair();
    for (let i = 0; i < 6; i++) {
      // A minute before midnight, then five minutes apart, which refills the limit.
      clock = NOON + i * 5 * MINUTE;
      const device = await newDevice();
      await checkIn(ada, device);
      const [seen] = await seenBy(bix);
      expect(seen!.devices).toHaveLength(Math.min(i + 1, 4));
      expect(seen!.devices).toContain(device.key);
    }
  });

  it("lists a device under one account: the last to check in with it", async () => {
    const [ada, bix, dee, eve] = Array.from({ length: 4 }, () => discord.account());
    discord.befriend(ada!, bix!);
    discord.befriend(dee!, eve!);
    const device = await newDevice();
    await checkIn(ada!, device);
    await checkIn(dee!, device);
    expect(await seenBy(bix!)).toEqual([]);
    expect(await seenBy(eve!)).toEqual([listing(dee!, device)]);
  });

  it("does not answer a row past its expiry", async () => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    clock = runsOut(NOON) - 1;
    expect(await seenBy(bix)).toEqual([listing(ada, adaDevice)]);
    clock = runsOut(NOON);
    expect(await seenBy(bix)).toEqual([]);
  });

  it("limits an account to 4 check-ins and then one every 5 minutes, before it reads any friends", async () => {
    const ada = discord.account();
    const bix = discord.account();
    for (let i = 0; i < 4; i++) await checkIn(ada, await newDevice());
    const fifth = async () => send("/v1/directory", await checkInBody(await newDevice(), ada.token));
    discord.calls.length = 0;
    expect(await refusal(await fifth())).toEqual([429, "slow_down"]);
    expect(discord.calls.map((c) => c.path)).toEqual(["/oauth2/@me"]);
    await checkIn(bix, await newDevice());
    clock += 5 * MINUTE - 1;
    expect(await refusal(await fifth())).toEqual([429, "slow_down"]);
    clock += 1;
    expect((await fifth()).status).toBe(200);
  });

  it("lists nobody for a pass request alone", async () => {
    const { ada, bix, adaDevice } = await pair();
    const signature = await adaDevice.sign(requestMessage(fromHex(adaDevice.key, 32)!, clock));
    const body = { token: ada.token, device_key: adaDevice.key, timestamp_ms: clock, signature };
    expect((await send("/v1/pass", body)).status).toBe(200);
    expect(await seenBy(bix)).toEqual([]);
  });
});

describe("what the directory stores", () => {
  it("is two hashes, a sealed key and a date: no id, key or token", async () => {
    const ada = discord.account();
    const device = await newDevice();
    await checkIn(ada, device);
    const [row, ...rest] = await storedRows();
    expect(rest).toEqual([]);
    expect(Object.keys(row!).sort()).toEqual(["account", "device", "expires_ms", "sealed"]);
    const hex = [row!.device!, row!.account!, row!.sealed!];
    expect(hex.map((h) => h.length / 2)).toEqual([32, 32, 60]);
    const secrets = [device.key, toHex(u64(BigInt(ada.id))), toHex(encoder.encode(ada.token))];
    for (const secret of secrets) expect(hex.join("|")).not.toContain(secret);
  });

  it("writes nothing for a second check-in on one UTC day", async () => {
    const ada = discord.account();
    const device = await newDevice();
    await checkIn(ada, device);
    const first = await storedRows();
    clock += 6 * HOUR;
    await checkIn(ada, device);
    // A rewrite would seal under a new nonce.
    expect(await storedRows()).toEqual(first);
    clock += 6 * HOUR;
    await checkIn(ada, device);
    expect(await storedRows()).not.toEqual(first);
  });

  it.each([
    ["with a later date", "UPDATE devices SET expires_ms = expires_ms + 86400000 WHERE account = ?1"],
    ["under another device hash", "UPDATE devices SET device = zeroblob(32) WHERE account = ?1"],
    ["under another account", "UPDATE devices SET account = ?2 WHERE account = ?1"],
  ])("does not open a row written back %s", async (_name, tamper) => {
    const [ada, bix, cy] = [discord.account(), discord.account(), discord.account()];
    discord.befriend(bix, ada, cy);
    const [adaDevice, cyDevice] = [await newDevice(), await newDevice()];
    await checkIn(ada, adaDevice);
    const [adaRow] = await storedRows();
    await checkIn(cy, cyDevice);
    const cyRow = (await storedRows()).find((row) => row.account !== adaRow!.account);
    const accounts = [adaRow!.account!, cyRow!.account!].map((hex) => fromHex(hex, 32)!);
    await stored((sql) => sql.exec(tamper, ...accounts.slice(0, tamper.includes("?2") ? 2 : 1)));
    expect(await seenBy(bix)).toEqual([listing(cy, cyDevice)]);
  });

  it("is emptied when the signing seed changes", async () => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    await checkIn(bix, await newDevice(), { PASS_SIGNING_KEY: OTHER_SEED });
    expect(await storedRows()).toHaveLength(1);
    expect(await seenBy(bix)).toEqual([]);
  });

  it("is deleted by the alarm once it expires, and not before", async () => {
    const ada = discord.account();
    const bix = discord.account();
    clock = Date.now() - 30 * DAY;
    await checkIn(ada, await newDevice());
    clock = Date.now();
    await checkIn(bix, await newDevice());
    expect(await storedRows()).toHaveLength(2);
    expect(await runAlarm()).toBe(true);
    expect(await storedRows()).toHaveLength(1);
    // The alarm is set again while a row is left.
    expect(await runAlarm()).toBe(true);
  });

  it("forgets a removal after 10 minutes", async () => {
    const removals = () => stored((sql) => sql.exec("SELECT * FROM removed").toArray().length);
    const { ada, bix, adaDevice, bixDevice } = await pair();
    clock = Date.now() - 11 * MINUTE;
    await checkIn(ada, adaDevice);
    await remove(adaDevice);
    clock = Date.now();
    await checkIn(bix, bixDevice);
    await remove(bixDevice);
    expect(await removals()).toBe(2);
    await runAlarm();
    expect(await removals()).toBe(1);
  });
});

describe("POST /v1/directory/remove", () => {
  it("removes this device with no token and no call to Discord", async () => {
    const { ada, bix, adaDevice } = await pair();
    const second = await newDevice();
    await checkIn(ada, adaDevice);
    await checkIn(ada, second);
    discord.calls.length = 0;
    await remove(adaDevice);
    // The same answer for a device that was never listed.
    await remove(await newDevice());
    expect(discord.calls).toEqual([]);
    expect(await seenBy(bix)).toEqual([listing(ada, second)]);
  });

  it("removes nothing for a key that did not sign", async () => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    const forged = { ...(await removeBody(await newDevice())), device_key: adaDevice.key };
    expect(await refusal(await send("/v1/directory/remove", forged))).toEqual([401, "bad_signature"]);
    expect(await seenBy(bix)).toEqual([listing(ada, adaDevice)]);
  });

  it("removes every device of the account, one that another key filed too", async () => {
    const [ada, bix, cy] = [discord.account(), discord.account(), discord.account()];
    discord.befriend(bix, ada, cy);
    const [mine, thiefs, cyDevice] = [await newDevice(), await newDevice(), await newDevice()];
    await checkIn(ada, mine);
    await checkIn(ada, thiefs);
    await checkIn(cy, cyDevice);
    await remove(mine, ada);
    expect(await seenBy(bix)).toEqual([listing(cy, cyDevice)]);
  });

  it.each([
    ["a signature without the token", async (d: Device, token: string) => ({ ...(await removeBody(d)), token }), 401, "bad_signature"],
    ["a check-in's signature", (d: Device, token: string) => checkInBody(d, token), 401, "bad_signature"],
    ["a signature over another token", async (d: Device, token: string) => ({ ...(await removeBody(d, "token-9")), token }), 401, "bad_signature"],
    ["a token Discord refuses", (d: Device) => removeBody(d, "nobody"), 401, "discord_refused_token"],
    ["a timestamp out of the window", (d: Device, token: string) => removeBody(d, token, clock - 6 * MINUTE), 400, "stale_timestamp"],
  ])("keeps the account's rows after %s", async (_name, body, status, error) => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    const response = await send("/v1/directory/remove", await body(adaDevice, ada.token));
    expect(await refusal(response)).toEqual([status, error]);
    expect(await seenBy(bix)).toEqual([listing(ada, adaDevice)]);
  });

  it("keeps the account's rows after a token of another application", async () => {
    const { ada, bix, adaDevice } = await pair();
    await checkIn(ada, adaDevice);
    ada.appId = "1111111111111111111";
    const response = await send("/v1/directory/remove", await removeBody(adaDevice, ada.token));
    expect(await refusal(response)).toEqual([403, "wrong_application"]);
    expect(await seenBy(bix)).toEqual([listing(ada, adaDevice)]);
  });

  describe.each([
    ["of this device", false],
    ["of the account", true],
  ])("a removal %s", (_name, whole) => {
    it("beats a check-in signed before it, and a replay of that check-in", async () => {
      const { ada, bix, adaDevice } = await pair();
      const older = await checkInBody(adaDevice, ada.token);
      expect((await send("/v1/directory", older)).status).toBe(200);
      clock += MINUTE;
      await remove(adaDevice, whole ? ada : undefined);
      clock += MINUTE;
      expect(await refusal(await send("/v1/directory", older))).toEqual([409, "removed"]);
      expect(await seenBy(bix)).toEqual([]);
      await checkIn(ada, adaDevice);
      expect(await seenBy(bix)).toEqual([listing(ada, adaDevice)]);
    });

    it.each([
      ["right", 0],
      ["4 minutes ahead", 4 * MINUTE],
    ])("beats a check-in waiting on Discord from a device whose clock is %s", async (_clock, ahead) => {
      const { ada, bix, adaDevice } = await pair();
      const other = whole ? await newDevice() : adaDevice;
      let asked!: () => void;
      let answer!: (response: Response) => void;
      const waiting = new Promise<void>((resolve) => (asked = resolve));
      discord.meanwhile.set(ada.token, () => {
        asked();
        return new Promise<Response>((resolve) => (answer = resolve));
      });
      const inFlight = send("/v1/directory", await checkInBody(adaDevice, ada.token, clock + ahead));
      await waiting;
      clock += 1;
      await remove(other, whole ? ada : undefined);
      answer(Response.json(ada.friends));
      expect(await refusal(await inFlight)).toEqual([409, "removed"]);
      discord.meanwhile.clear();
      expect(await seenBy(bix)).toEqual([]);
    });
  });

  it("beats a check-in that arrives while the removal itself waits on Discord", async () => {
    const { ada, bix, adaDevice } = await pair();
    const gate = () => {
      let open!: () => void;
      const opened = new Promise<void>((resolve) => (open = resolve));
      return { open, opened };
    };
    const removalAsked = gate();
    const removalAnswered = gate();
    const slow: typeof fetch = async (input, init) => {
      removalAsked.open();
      await removalAnswered.opened;
      return discord.fetch(input, init);
    };
    const removal = handle(request("/v1/directory/remove", await removeBody(await newDevice(), ada.token)), ENV, {
      fetch: slow,
      now: () => clock,
    });
    await removalAsked.opened;

    clock += 1;
    const checkInAsked = gate();
    const checkInAnswered = gate();
    discord.meanwhile.set(ada.token, async () => {
      checkInAsked.open();
      await checkInAnswered.opened;
      return Response.json(ada.friends);
    });
    const inFlight = send("/v1/directory", await checkInBody(adaDevice, ada.token));
    await checkInAsked.opened;

    clock += 1;
    removalAnswered.open();
    expect((await removal).status).toBe(200);
    checkInAnswered.open();
    expect(await refusal(await inFlight)).toEqual([409, "removed"]);
    discord.meanwhile.clear();
    expect(await seenBy(bix)).toEqual([]);
  });

  it("writes nothing for a removal of a device that was never listed", async () => {
    for (let i = 0; i < 8; i++) await remove(await newDevice());
    expect(await stored((sql) => sql.exec("SELECT count(*) AS n FROM removed").one().n)).toBe(0);
  });

  it("still refuses an older check-in of a device that was never listed", async () => {
    const { ada, adaDevice } = await pair();
    const older = await checkInBody(adaDevice, ada.token);
    await remove(adaDevice);
    expect(await refusal(await send("/v1/directory", older))).toEqual([409, "removed"]);
    clock += 1;
    await checkIn(ada, adaDevice);
  });

  it("limits an account to 4 removals and then one every 30 s, whatever key signs", async () => {
    const { ada } = await pair();
    for (let i = 0; i < 4; i++) await remove(await newDevice(), ada);
    const again = async () => send("/v1/directory/remove", await removeBody(await newDevice(), ada.token));
    expect(await refusal(await again())).toEqual([429, "slow_down"]);
    clock += 30 * 1000;
    expect((await again()).status).toBe(200);
  });

  it("answers 503 in JSON when the object fails", async () => {
    const { ada, adaDevice } = await pair();
    const broken = { getByName: () => ({ admitCheckIn: () => Promise.reject(new Error("over the limit")) }) };
    const response = await send("/v1/directory", await checkInBody(adaDevice, ada.token), {
      DIRECTORY: broken as unknown as Env["DIRECTORY"],
    });
    expect(await refusal(response)).toEqual([503, "directory_unavailable"]);
  });

  it("limits a device to 4 removals and then one every 30 s", async () => {
    const device = await newDevice();
    for (let i = 0; i < 4; i++) await remove(device);
    const again = async () => send("/v1/directory/remove", await removeBody(device));
    expect(await refusal(await again())).toEqual([429, "slow_down"]);
    await remove(await newDevice());
    clock += 30 * 1000;
    expect((await again()).status).toBe(200);
  });
});

describe.each(["/v1/directory", "/v1/directory/remove"])("a browser on %s", (path) => {
  const corsHeaders = (response: Response) =>
    Object.fromEntries([...response.headers].filter(([name]) => name.startsWith("access-control-")));

  const preflight = (origin: string) =>
    new Request(`https://api.audiomosh.party${path}`, {
      method: "OPTIONS",
      headers: { origin, "access-control-request-method": "POST" },
    });

  const serve = (asked: Request) => handle(asked, ENV, { fetch: discord.fetch, now: () => clock });

  async function body() {
    const who = discord.account();
    const device = await newDevice();
    return path === "/v1/directory" ? checkInBody(device, who.token) : removeBody(device, who.token);
  }

  it("lets the invite page's preflight through", async () => {
    const response = await serve(preflight(PAGE));
    expect(response.status).toBe(204);
    expect(corsHeaders(response)).toEqual({
      "access-control-allow-origin": PAGE,
      "access-control-allow-methods": "POST",
      "access-control-allow-headers": "content-type",
      "access-control-max-age": "86400",
    });
    expect(response.headers.get("vary")).toBe("Origin");
  });

  it("lets the invite page read an answer and a refusal", async () => {
    for (const [sent, status] of [
      [await body(), 200],
      ["{", 400],
    ] as const) {
      const response = await serve(request(path, sent, { origin: PAGE }));
      expect(response.status).toBe(status);
      expect(corsHeaders(response)).toEqual({ "access-control-allow-origin": PAGE });
      expect(response.headers.get("vary")).toBe("Origin");
    }
  });

  it("turns away another site before reading its request", async () => {
    const asked = request(path, await body(), { origin: "https://example.com" });
    const response = await serve(asked);
    expect(corsHeaders(response)).toEqual({});
    expect(await refusal(response)).toEqual([403, "origin_not_allowed"]);
    expect(asked.bodyUsed).toBe(false);
    expect(discord.calls).toEqual([]);
    expect((await serve(preflight("https://example.com"))).status).toBe(405);
  });

  it("gets no CORS header without an origin, as the app asks", async () => {
    const response = await serve(request(path, await body()));
    expect(response.status).toBe(200);
    expect(corsHeaders(response)).toEqual({});
    expect(response.headers.get("vary")).toBe("Origin");
  });

  it("takes only POST with a JSON body", async () => {
    const got = await serve(new Request(`https://api.audiomosh.party${path}`));
    expect(got.headers.get("allow")).toBe("POST");
    expect(await refusal(got)).toEqual([405, "method_not_allowed"]);
    const typed = request(path, await body(), { "content-type": "text/plain" });
    expect(await refusal(await serve(typed))).toEqual([415, "unsupported_media_type"]);
  });
});

// No stand-in for `fetch` or the clock: the Worker's own entry, and Discord only as the network
// workerd is given (test/discord.ts).
describe("the directory's entry point, with Discord on the network", () => {
  async function ask(token: string) {
    const body = await checkInBody(await newDevice(), token, Date.now());
    return worker.fetch(request("/v1/directory", body), ENV);
  }

  it("files a check-in, and reads a friend's from the list Discord gives", async () => {
    clock = Date.now();
    const friend = discord.account({ id: FRIEND_ID, friends: [relationship(ME.user.id)] });
    const device = await newDevice();
    await checkIn(friend, device);
    const response = await ask("discord-access-token");
    expect(response.status).toBe(200);
    expect(((await response.json()) as Answer).friends).toEqual([listing(friend, device)]);
  });

  it("does not follow a redirect from Discord", async () => {
    expect(await refusal(await ask(REDIRECTED_TOKEN))).toEqual([502, "discord_unavailable"]);
  });
});
