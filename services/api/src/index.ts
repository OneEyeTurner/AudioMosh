// The pass service: one stateless endpoint that vouches for a Discord account.
//
// POST /v1/pass takes a Discord access token and a proof that the caller holds a device key. It
// asks Discord whose token it is and which application it was issued to, and answers with a pass
// (src/pass.ts) that ties that Discord account to that device key for 7 days.
//
// It stores nothing and logs nothing: no token, pass or Discord id leaves a request's memory.
//
// Its callers are the app, which sends no Origin, and the pages in PAGE_ORIGINS, which a browser
// lets read the answer (CORS).

import {
  PASS_LIFETIME_MS,
  REQUEST_WINDOW_MS,
  U32_MAX,
  U64_MAX,
  fromHex,
  importSigningKey,
  signPass,
  toHex,
  verifyRequest,
} from "./pass.ts";

export interface Env {
  /** The Discord application whose tokens earn a pass. */
  DISCORD_APP_ID: string;
  /** The id of the signing key, a u32 in decimal. The app pins the public key under this id. */
  PASS_KEY_ID: string;
  /** Secret: the Ed25519 signing key's 32-byte seed, in lowercase hex. */
  PASS_SIGNING_KEY: string;
}

/** What a request reaches outside itself, so a test can stand in for Discord and the clock. */
export interface Deps {
  fetch: typeof fetch;
  now: () => number;
}

const DISCORD_ME = "https://discord.com/api/v10/oauth2/@me";
// Discord asks every client to name itself. This names the service and nobody who uses it.
const USER_AGENT = "AudioMosh-PassService (https://audiomosh.party, 1)";
const DISCORD_TIMEOUT_MS = 5000;
const MAX_BODY_BYTES = 2048;
const MAX_TOKEN_CHARS = 512;
// Printable ASCII with no space: safe in a header, and wider than any token Discord issues.
const TOKEN = /^[\x21-\x7e]+$/;
const SNOWFLAKE = /^[1-9][0-9]{0,19}$/;
const DECIMAL = /^(?:0|[1-9][0-9]{0,9})$/;

// The web pages that may ask for a pass. In code, so that a deploy setting cannot widen it.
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
  if (!seed || !(keyId <= U32_MAX) || !SNOWFLAKE.test(env.DISCORD_APP_ID ?? "")) return null;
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

interface PassRequest {
  token: string;
  deviceKey: Uint8Array;
  timestampMs: number;
  signature: Uint8Array;
}

const FIELDS = ["device_key", "signature", "timestamp_ms", "token"];

/**
 * Accepts exactly the four fields, each once and in its one encoding. White space between them is
 * free, and so is their order.
 */
function parseRequest(text: string): PassRequest | null {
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
  if (Object.keys(body).sort().join() !== FIELDS.join()) return null;
  const { token, device_key, timestamp_ms, signature } = body as Record<string, unknown>;
  if (typeof token !== "string" || token.length > MAX_TOKEN_CHARS || !TOKEN.test(token)) return null;
  if (typeof device_key !== "string" || typeof signature !== "string") return null;
  if (typeof timestamp_ms !== "number" || !Number.isSafeInteger(timestamp_ms) || timestamp_ms < 0) return null;
  const deviceKey = fromHex(device_key, 32);
  const signatureBytes = fromHex(signature, 64);
  if (!deviceKey || !signatureBytes) return null;
  return { token, deviceKey, timestampMs: timestamp_ms, signature: signatureBytes };
}

/** Asks Discord whose token this is, and takes the user only if the token is this app's own. */
async function discordUser(token: string, appId: string, deps: Deps): Promise<Result<bigint>> {
  let response: Response;
  let me: unknown;
  try {
    response = await deps.fetch(DISCORD_ME, {
      headers: { authorization: `Bearer ${token}`, "user-agent": USER_AGENT },
      // A redirect would carry the token to wherever it points. "manual" hands the 3xx back, which
      // is refused below like any answer but 200. "error" would need a compatibility flag.
      redirect: "manual",
      signal: AbortSignal.timeout(DISCORD_TIMEOUT_MS),
    });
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
  const userId = (user as { id?: unknown } | null | undefined)?.id;
  if (typeof userId !== "string" || !SNOWFLAKE.test(userId)) return fail("discord_unavailable");
  const id = BigInt(userId);
  return id <= U64_MAX ? ok(id) : fail("discord_unavailable");
}

async function issuePass(request: Request, env: Env, deps: Deps): Promise<Response> {
  const type = request.headers.get("content-type") ?? "";
  if ((type.split(";")[0] ?? "").trim().toLowerCase() !== "application/json") return refuse("unsupported_media_type");
  const config = readConfig(env);
  if (!config) return refuse("misconfigured");

  const body = await readBody(request, MAX_BODY_BYTES);
  if (!body.ok) return refuse(body.error);
  const asked = parseRequest(body.value);
  if (!asked) return refuse("bad_request");

  const now = deps.now();
  if (Math.abs(now - asked.timestampMs) > REQUEST_WINDOW_MS) return refuse("stale_timestamp");
  if (!(await verifyRequest(asked.deviceKey, asked.timestampMs, asked.signature))) return refuse("bad_signature");

  const user = await discordUser(asked.token, config.appId, deps);
  if (!user.ok) return refuse(user.error);

  const expiresAtMs = now + PASS_LIFETIME_MS;
  const pass = await signPass(await importSigningKey(config.seed), {
    keyId: config.keyId,
    discordId: user.value,
    deviceKey: asked.deviceKey,
    issuedAtMs: now,
    expiresAtMs,
  });
  return json({ pass: toHex(pass), expires_at_ms: expiresAtMs }, 200);
}

async function answerPass(request: Request, caller: Caller, env: Env, deps: Deps): Promise<Response> {
  if (request.method !== "POST") {
    const asked = request.headers.get("access-control-request-method");
    if (request.method === "OPTIONS" && asked === "POST" && caller.kind === "page") return preflight(caller.origin);
    return refuse("method_not_allowed", { allow: "POST" });
  }
  // Another site's page is turned away before its body is read, even if it skipped the preflight.
  if (caller.kind === "foreign") return refuse("origin_not_allowed");
  const response = await issuePass(request, env, deps);
  // On a refusal too, so that the page can read why.
  if (caller.kind === "page") response.headers.set("access-control-allow-origin", caller.origin);
  return response;
}

async function passEndpoint(request: Request, env: Env, deps: Deps): Promise<Response> {
  const response = await answerPass(request, callerOf(request.headers.get("origin")), env, deps);
  response.headers.set("vary", "Origin");
  return response;
}

export async function handle(request: Request, env: Env, deps: Deps): Promise<Response> {
  const { pathname } = new URL(request.url);
  if (pathname === "/v1/pass") return passEndpoint(request, env, deps);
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
