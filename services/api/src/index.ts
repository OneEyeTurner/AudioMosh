// The pass service: it vouches for a Discord account, and keeps a small directory of devices.
//
// POST /v1/pass takes a Discord access token and a proof that the caller holds a device key. It
// asks Discord whose token it is and which application it was issued to, and answers with a pass
// (src/pass.ts) that ties that Discord account to that device key for 7 days.
//
// POST /v1/directory and /v1/directory/remove are the friend directory (src/directory.ts). It is
// the one thing stored: hashes, a sealed device key and a date. A pass request stores nothing.
//
// Nothing is logged: no token, pass, Discord id or key.
//
// Its callers are the app, which sends no Origin, and the pages in PAGE_ORIGINS, which a browser
// lets read the answer (CORS).

import {
  type Directory,
  type Row,
  type SignedRequest,
  type TokenRequest,
  checkInMessage,
  directoryKeys,
  expiresAt,
  friendIds,
  parseSigned,
  parseSnowflake,
  parseTokenRequest,
  removeMessage,
} from "./directory.ts";
import {
  PASS_LIFETIME_MS,
  REQUEST_WINDOW_MS,
  U32_MAX,
  fromHex,
  importSigningKey,
  requestMessage,
  signPass,
  toHex,
  verifyDevice,
} from "./pass.ts";

export { Directory } from "./directory.ts";

export interface Env {
  /** The Discord application whose tokens earn a pass. */
  DISCORD_APP_ID: string;
  /** The id of the signing key, a u32 in decimal. The app pins the public key under this id. */
  PASS_KEY_ID: string;
  /** Secret: the Ed25519 signing key's 32-byte seed, in lowercase hex. */
  PASS_SIGNING_KEY: string;
  /** The friend directory's Durable Object. */
  DIRECTORY?: DurableObjectNamespace<Directory>;
}

/** What a request reaches outside itself, so a test can stand in for Discord and the clock. */
export interface Deps {
  fetch: typeof fetch;
  now: () => number;
}

const DISCORD_API = "https://discord.com/api/v10";
// Discord asks every client to name itself. This names the service and nobody who uses it.
const USER_AGENT = "AudioMosh-PassService (https://audiomosh.party, 1)";
const DISCORD_TIMEOUT_MS = 5000;
const MAX_BODY_BYTES = 2048;
const MAX_RELATIONSHIPS_BYTES = 1024 * 1024;
const DECIMAL = /^(?:0|[1-9][0-9]{0,9})$/;

// The web pages that may call. In code, so that a deploy setting cannot widen it.
const PAGE_ORIGINS: readonly string[] = ["https://audiomosh.party"];
// A browser may keep a preflight's answer for a day.
const PREFLIGHT_MAX_AGE_S = 86_400;

type Failure =
  | "not_found"
  | "method_not_allowed"
  | "unsupported_media_type"
  | "body_too_large"
  | "bad_request"
  | "stale_timestamp"
  | "bad_signature"
  | "origin_not_allowed"
  | "discord_refused_token"
  | "wrong_application"
  | "missing_scope"
  | "discord_unavailable"
  | "directory_unavailable"
  | "removed"
  | "slow_down"
  | "misconfigured";

const STATUS: Record<Failure, number> = {
  not_found: 404,
  method_not_allowed: 405,
  unsupported_media_type: 415,
  body_too_large: 413,
  bad_request: 400,
  stale_timestamp: 400,
  bad_signature: 401,
  origin_not_allowed: 403,
  discord_refused_token: 401,
  wrong_application: 403,
  missing_scope: 403,
  discord_unavailable: 502,
  directory_unavailable: 503,
  removed: 409,
  slow_down: 429,
  misconfigured: 500,
};

type Result<T> = { ok: true; value: T } | { ok: false; error: Failure };

const ok = <T>(value: T): Result<T> => ({ ok: true, value });
const fail = (error: Failure): Result<never> => ({ ok: false, error });

function json(body: unknown, status: number, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store", ...headers },
  });
}

function refuse(error: Failure, headers?: Record<string, string>): Response {
  return json({ error }, STATUS[error], headers);
}

/** Who sent a request, by its `Origin` header, which a browser sets and no page can forge. */
type Caller = { kind: "no_origin" } | { kind: "page"; origin: string } | { kind: "foreign" };

function callerOf(origin: string | null): Caller {
  if (origin === null) return { kind: "no_origin" };
  return PAGE_ORIGINS.includes(origin) ? { kind: "page", origin } : { kind: "foreign" };
}

function preflight(origin: string): Response {
  return new Response(null, {
    status: 204,
    headers: {
      "access-control-allow-origin": origin,
      "access-control-allow-methods": "POST",
      "access-control-allow-headers": "content-type",
      "access-control-max-age": String(PREFLIGHT_MAX_AGE_S),
    },
  });
}

interface Config {
  appId: string;
  keyId: number;
  seed: Uint8Array;
}

function readConfig(env: Env): Config | null {
  const seed = fromHex(env.PASS_SIGNING_KEY ?? "", 32);
  const keyId = DECIMAL.test(env.PASS_KEY_ID ?? "") ? Number(env.PASS_KEY_ID) : NaN;
  if (!seed || !(keyId <= U32_MAX) || parseSnowflake(env.DISCORD_APP_ID) === null) return null;
  return { appId: env.DISCORD_APP_ID, keyId, seed };
}

/** Reads the body, and stops reading once it passes `limit` bytes. */
async function readBody(request: Request, limit: number): Promise<Result<string>> {
  if (Number(request.headers.get("content-length") ?? 0) > limit) return fail("body_too_large");
  if (!request.body) return fail("bad_request");
  const reader = request.body.getReader();
  const body = new Uint8Array(limit);
  let length = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (length + value.length > limit) {
      await reader.cancel();
      return fail("body_too_large");
    }
    body.set(value, length);
    length += value.length;
  }
  try {
    return ok(new TextDecoder("utf-8", { fatal: true }).decode(body.subarray(0, length)));
  } catch {
    return fail("bad_request");
  }
}

const PIECE_BYTES = 64 * 1024;

/**
 * Reads a response's text, and stops reading once it passes `limit` bytes, which gives null. It
 * reads in large pieces: taking a long list in the stream's own small ones costs far more CPU.
 */
async function readCapped(stream: ReadableStream<Uint8Array>, limit: number): Promise<string | null> {
  const reader = stream.getReader({ mode: "byob" });
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let text = "";
  let length = 0;
  for (;;) {
    const { done, value } = await reader.readAtLeast(PIECE_BYTES, new Uint8Array(PIECE_BYTES));
    if (value) {
      length += value.byteLength;
      if (length > limit) {
        await reader.cancel();
        return null;
      }
      text += decoder.decode(value, { stream: true });
    }
    if (done) return text + decoder.decode();
  }
}

/** A read from Discord with the caller's own token. */
function discordGet(path: string, token: string, deps: Deps): Promise<Response> {
  return deps.fetch(`${DISCORD_API}${path}`, {
    headers: { authorization: `Bearer ${token}`, "user-agent": USER_AGENT },
    // A redirect would carry the token to wherever it points. "manual" hands the 3xx back, which
    // is refused like any answer but 200. "error" would need a compatibility flag.
    redirect: "manual",
    signal: AbortSignal.timeout(DISCORD_TIMEOUT_MS),
  });
}

interface DiscordUser {
  id: bigint;
  scopes: unknown[];
}

/** Asks Discord whose token this is, and takes the user only if the token is this app's own. */
async function discordUser(token: string, appId: string, deps: Deps): Promise<Result<DiscordUser>> {
  let response: Response;
  let me: unknown;
  try {
    response = await discordGet("/oauth2/@me", token, deps);
    if (response.status === 401) return fail("discord_refused_token");
    if (response.status !== 200) return fail("discord_unavailable");
    me = await response.json();
  } catch {
    return fail("discord_unavailable");
  }
  if (typeof me !== "object" || me === null) return fail("discord_unavailable");
  const { application, scopes, user } = me as Record<string, unknown>;
  const applicationId = (application as { id?: unknown } | null | undefined)?.id;
  if (typeof applicationId !== "string" || !Array.isArray(scopes)) return fail("discord_unavailable");
  if (applicationId !== appId) return fail("wrong_application");
  if (!scopes.includes("identify")) return fail("missing_scope");
  const id = parseSnowflake((user as { id?: unknown } | null | undefined)?.id);
  return id === null ? fail("discord_unavailable") : ok({ id, scopes });
}

/**
 * The caller's friends on Discord. None when Discord withholds the list, or when it is over the
 * size cap.
 */
async function discordFriends(token: string, deps: Deps): Promise<Result<bigint[]>> {
  try {
    const response = await discordGet("/users/@me/relationships", token, deps);
    if (response.status === 401) return fail("discord_refused_token");
    if (response.status === 403) return ok([]);
    if (response.status !== 200 || !response.body) return fail("discord_unavailable");
    const list = await readCapped(response.body, MAX_RELATIONSHIPS_BYTES);
    if (list === null) return ok([]);
    const friends = friendIds(list);
    return friends ? ok(friends) : fail("discord_unavailable");
  } catch {
    return fail("discord_unavailable");
  }
}

interface Signed<T> {
  asked: T;
  config: Config;
  now: number;
}

/** What every POST checks before it reaches Discord or the directory, in this order. */
async function readSigned<T extends SignedRequest>(
  request: Request,
  env: Env,
  deps: Deps,
  parse: (text: string) => T | null,
  message: (asked: T) => Uint8Array | Promise<Uint8Array>,
): Promise<Result<Signed<T>>> {
  const type = request.headers.get("content-type") ?? "";
  if ((type.split(";")[0] ?? "").trim().toLowerCase() !== "application/json") return fail("unsupported_media_type");
  const config = readConfig(env);
  if (!config) return fail("misconfigured");

  const body = await readBody(request, MAX_BODY_BYTES);
  if (!body.ok) return fail(body.error);
  const asked = parse(body.value);
  if (!asked) return fail("bad_request");

  const now = deps.now();
  if (Math.abs(now - asked.timestampMs) > REQUEST_WINDOW_MS) return fail("stale_timestamp");
  if (!(await verifyDevice(asked.deviceKey, await message(asked), asked.signature))) return fail("bad_signature");
  return ok({ asked, config, now });
}

async function issuePass(request: Request, env: Env, deps: Deps): Promise<Response> {
  const signed = await readSigned(request, env, deps, parseTokenRequest, ({ deviceKey, timestampMs }) =>
    requestMessage(deviceKey, timestampMs),
  );
  if (!signed.ok) return refuse(signed.error);
  const { asked, config, now } = signed.value;

  const user = await discordUser(asked.token, config.appId, deps);
  if (!user.ok) return refuse(user.error);

  const expiresAtMs = now + PASS_LIFETIME_MS;
  const pass = await signPass(await importSigningKey(config.seed), {
    keyId: config.keyId,
    discordId: user.value.id,
    deviceKey: asked.deviceKey,
    issuedAtMs: now,
    expiresAtMs,
  });
  return json({ pass: toHex(pass), expires_at_ms: expiresAtMs }, 200);
}

/** The one directory object. */
const directoryOf = (namespace: DurableObjectNamespace<Directory>) => namespace.getByName("v1");

/** Files the caller's device, and answers with the listed devices of its Discord friends. */
async function checkIn(request: Request, env: Env, deps: Deps): Promise<Response> {
  if (!env.DIRECTORY) return refuse("misconfigured");
  const signed = await readSigned<TokenRequest>(request, env, deps, parseTokenRequest, checkInMessage);
  if (!signed.ok) return refuse(signed.error);
  const { asked, config, now } = signed.value;

  const user = await discordUser(asked.token, config.appId, deps);
  if (!user.ok) return refuse(user.error);

  const keys = await directoryKeys(config.seed);
  const account = await keys.account(user.value.id);
  const directory = directoryOf(env.DIRECTORY);
  // Before the friends list is read, so that a refusal costs one call to Discord and no more.
  if (!(await directory.admitCheckIn(account, now))) return refuse("slow_down");

  const friends = user.value.scopes.includes("relationships.read")
    ? await discordFriends(asked.token, deps)
    : ok<bigint[]>([]);
  if (!friends.ok) return refuse(friends.error);

  const hashed = await Promise.all(friends.value.map(async (id) => [toHex(await keys.account(id)), id] as const));
  const ids = new Map(hashed);
  const row = { account, device: await keys.device(asked.deviceKey), expiresMs: expiresAt(now) };
  const rows: Row[] | null = await directory.checkIn({
    ...row,
    sealed: await keys.seal(user.value.id, row, asked.deviceKey),
    check: keys.check,
    signedMs: asked.timestampMs,
    receivedMs: now,
    friends: [...ids.keys()],
  });
  if (!rows) return refuse("removed");

  const listed = new Map<bigint, string[]>();
  for (const found of rows) {
    const id = ids.get(toHex(found.account));
    if (id === undefined) continue;
    const deviceKey = await keys.open(id, found);
    if (!deviceKey) continue;
    listed.set(id, [...(listed.get(id) ?? []), toHex(deviceKey)]);
  }
  // In an order that says nothing of when anyone checked in: friends by id, devices by their bytes.
  const answer = [...listed]
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([id, devices]) => ({ id: String(id), devices: devices.sort() }));
  return json({ expires_at_ms: row.expiresMs, friends: answer }, 200);
}

/** Removes the caller's device, or with a token every device of the account. */
async function removeListing(request: Request, env: Env, deps: Deps): Promise<Response> {
  if (!env.DIRECTORY) return refuse("misconfigured");
  const signed = await readSigned(request, env, deps, parseSigned, removeMessage);
  if (!signed.ok) return refuse(signed.error);
  const { asked, config, now } = signed.value;

  const keys = await directoryKeys(config.seed);
  const device = await keys.device(asked.deviceKey);
  const directory = directoryOf(env.DIRECTORY);
  if (!(await directory.admitRemoval(device, now))) return refuse("slow_down");

  let target: { kind: "device" | "account"; hash: Uint8Array } = { kind: "device", hash: device };
  if (asked.token !== null) {
    const user = await discordUser(asked.token, config.appId, deps);
    if (!user.ok) return refuse(user.error);
    target = { kind: "account", hash: await keys.account(user.value.id) };
    // Each of these writes a row, and a new key passes the device's limit, so the account has one too.
    if (!(await directory.admitRemoval(target.hash, now))) return refuse("slow_down");
  }
  // The clock is read again: a check-in that arrived while Discord answered is older than this.
  await directory.remove({ ...target, check: keys.check, signedMs: asked.timestampMs, atMs: deps.now() });
  return json({ ok: true }, 200);
}

type Endpoint = (request: Request, env: Env, deps: Deps) => Promise<Response>;

/**
 * A directory route whose object failed (overloaded, or past a daily limit of the plan) answers
 * like any refusal, so that a page can read it. Nothing of the failure is passed on or logged.
 */
const withDirectory =
  (serve: Endpoint): Endpoint =>
  async (request, env, deps) => {
    try {
      return await serve(request, env, deps);
    } catch {
      return refuse("directory_unavailable");
    }
  };

async function answerPost(serve: Endpoint, request: Request, caller: Caller, env: Env, deps: Deps): Promise<Response> {
  if (request.method !== "POST") {
    const asked = request.headers.get("access-control-request-method");
    if (request.method === "OPTIONS" && asked === "POST" && caller.kind === "page") return preflight(caller.origin);
    return refuse("method_not_allowed", { allow: "POST" });
  }
  // Another site's page is turned away before its body is read, even if it skipped the preflight.
  if (caller.kind === "foreign") return refuse("origin_not_allowed");
  const response = await serve(request, env, deps);
  // On a refusal too, so that the page can read why.
  if (caller.kind === "page") response.headers.set("access-control-allow-origin", caller.origin);
  return response;
}

/** A POST route with the CORS rules: every one of its answers varies by origin. */
async function postEndpoint(serve: Endpoint, request: Request, env: Env, deps: Deps): Promise<Response> {
  const response = await answerPost(serve, request, callerOf(request.headers.get("origin")), env, deps);
  response.headers.set("vary", "Origin");
  return response;
}

export async function handle(request: Request, env: Env, deps: Deps): Promise<Response> {
  const { pathname } = new URL(request.url);
  if (pathname === "/v1/pass") return postEndpoint(issuePass, request, env, deps);
  if (pathname === "/v1/directory") return postEndpoint(withDirectory(checkIn), request, env, deps);
  if (pathname === "/v1/directory/remove") return postEndpoint(withDirectory(removeListing), request, env, deps);
  if (pathname === "/healthz") {
    if (request.method !== "GET") return refuse("method_not_allowed", { allow: "GET" });
    return json({ ok: true }, 200);
  }
  return refuse("not_found");
}

export default {
  fetch: (request: Request, env: Env) =>
    handle(request, env, { fetch: (input, init) => fetch(input, init), now: Date.now }),
} satisfies ExportedHandler<Env>;
