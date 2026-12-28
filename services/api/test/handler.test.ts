import { exports } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

import worker, { type Deps, type Env, handle } from "../src/index.ts";
import {
  PASS_LEN,
  PASS_LIFETIME_MS,
  REQUEST_WINDOW_MS,
  SMALL_ORDER_KEYS,
  fromHex,
  importSigningKey,
  requestMessage,
  toHex,
} from "../src/pass.ts";
import { APP_ID, ME, REDIRECTED_TOKEN } from "./discord.ts";
import vectors from "./vectors/pass.json";

const PAGE = "https://audiomosh.party";
const NOW = vectors.request.timestamp_ms;
const TOKEN = "discord-access-token";
const [VECTOR] = vectors.passes;

const ENV: Env = {
  DISCORD_APP_ID: APP_ID,
  PASS_KEY_ID: String(VECTOR!.key_id),
  PASS_SIGNING_KEY: vectors.service_key.seed,
};

const BODY = {
  token: TOKEN,
  device_key: vectors.device_key.public,
  timestamp_ms: NOW,
  signature: vectors.request.signature,
};

interface Call {
  url: string;
  authorization: string | null;
  userAgent: string | null;
  redirect: string | undefined;
  hasTimeout: boolean;
}

/** A stand-in for Discord that answers every call with `answer` and records what it was asked. */
function discord(answer: () => Response | Promise<Response>) {
  const calls: Call[] = [];
  const deps: Deps = {
    now: () => NOW,
    fetch: async (input, init) => {
      calls.push({
        url: String(input),
        authorization: new Headers(init?.headers).get("authorization"),
        userAgent: new Headers(init?.headers).get("user-agent"),
        redirect: init?.redirect,
        hasTimeout: init?.signal instanceof AbortSignal,
      });
      return answer();
    },
  };
  return { calls, deps };
}

const answers = (body: unknown, status = 200) => discord(() => Response.json(body, { status }));

function post(body: unknown, headers: Record<string, string> = { "content-type": "application/json" }) {
  const raw = typeof body === "string" || body instanceof Uint8Array ? body : JSON.stringify(body);
  return new Request("https://api.audiomosh.party/v1/pass", { method: "POST", headers, body: raw });
}

async function refusal(response: Response) {
  expect(response.headers.get("content-type")).toBe("application/json");
  return [response.status, ((await response.json()) as { error: string }).error];
}

describe("POST /v1/pass", () => {
  it("signs a 7-day pass for the token's Discord user and the caller's device key", async () => {
    const { calls, deps } = answers(ME);
    const response = await handle(post(BODY), ENV, deps);
    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    // The same bytes as the vector mosh-core verifies.
    expect(await response.json()).toEqual({ pass: VECTOR!.bytes, expires_at_ms: NOW + PASS_LIFETIME_MS });
    expect(calls).toEqual([
      {
        url: "https://discord.com/api/v10/oauth2/@me",
        authorization: `Bearer ${TOKEN}`,
        userAgent: "AudioMosh-PassService (https://audiomosh.party, 1)",
        redirect: "manual",
        hasTimeout: true,
      },
    ]);
  });

  it("accepts the fields in any order and with white space between them", async () => {
    const { deps } = answers(ME);
    const { signature, timestamp_ms, device_key, token } = BODY;
    const body = JSON.stringify({ signature, timestamp_ms, device_key, token }, null, "\t");
    expect((await handle(post(`\r\n ${body}\n`), ENV, deps)).status).toBe(200);
  });

  it("accepts a timestamp at the edge of the window", async () => {
    const { deps } = answers(ME);
    const late = { ...deps, now: () => NOW + REQUEST_WINDOW_MS };
    const early = { ...deps, now: () => NOW - REQUEST_WINDOW_MS };
    expect((await handle(post(BODY), ENV, late)).status).toBe(200);
    expect((await handle(post(BODY), ENV, early)).status).toBe(200);
  });

  it("refuses a token issued to another application", async () => {
    const { deps } = answers({ ...ME, application: { id: "1111111111111111111" } });
    expect(await refusal(await handle(post(BODY), ENV, deps))).toEqual([403, "wrong_application"]);
  });

  it("refuses a token without the identify scope", async () => {
    const { deps } = answers({ application: ME.application, scopes: ["relationships.read"] });
    expect(await refusal(await handle(post(BODY), ENV, deps))).toEqual([403, "missing_scope"]);
  });

  it("refuses a token Discord refuses", async () => {
    const { deps } = answers({ message: "401: Unauthorized", code: 0 }, 401);
    expect(await refusal(await handle(post(BODY), ENV, deps))).toEqual([401, "discord_refused_token"]);
  });

  it.each([
    ["an error from Discord", () => Response.json({ message: "oops" }, { status: 500 })],
    ["a rate limit from Discord", () => Response.json({ retry_after: 1 }, { status: 429 })],
    ["an answer that is not JSON", () => new Response("<html>", { status: 200 })],
    ["a redirect from Discord", () => new Response(null, { status: 302, headers: { location: "https://x.invalid/" } })],
    ["an answer with no application", () => Response.json({ scopes: ["identify"], user: ME.user })],
    ["an application id that is a number", () => Response.json({ ...ME, application: { id: Number(APP_ID) } })],
    ["no scopes", () => Response.json({ application: ME.application, user: ME.user })],
    ["scopes that are a boolean", () => Response.json({ ...ME, scopes: true })],
    ["scopes that are a string", () => Response.json({ ...ME, scopes: "identify" })],
    ["a user id that is no snowflake", () => Response.json({ ...ME, user: { id: "-1" } })],
    ["a user id past u64", () => Response.json({ ...ME, user: { id: "18446744073709551616" } })],
    ["a user id that is a number", () => Response.json({ ...ME, user: { id: 80351110224678912 } })],
    ["no user", () => Response.json({ application: ME.application, scopes: ME.scopes })],
    [
      "a timeout or a network failure",
      () => Promise.reject(new DOMException("The operation timed out", "TimeoutError")),
    ],
  ])("gives no pass after %s", async (_name, answer) => {
    const { deps } = discord(answer);
    expect(await refusal(await handle(post(BODY), ENV, deps))).toEqual([502, "discord_unavailable"]);
  });

  describe("never asks Discord when", () => {
    async function refused(request: Request, env = ENV, now = NOW) {
      const { calls, deps } = answers(ME);
      const result = await refusal(await handle(request, env, { ...deps, now: () => now }));
      expect(calls).toEqual([]);
      return result;
    }

    it("the signature is by another key", async () => {
      const other = (await crypto.subtle.generateKey("Ed25519", false, ["sign"])) as CryptoKeyPair;
      const message = requestMessage(fromHex(BODY.device_key, 32)!, NOW);
      const signature = toHex(new Uint8Array(await crypto.subtle.sign("Ed25519", other.privateKey, message)));
      expect(await refused(post({ ...BODY, signature }))).toEqual([401, "bad_signature"]);
    });

    it("the signature is over another timestamp", async () => {
      expect(await refused(post({ ...BODY, timestamp_ms: NOW + 1 }))).toEqual([401, "bad_signature"]);
    });

    it("the signature is over another device key", async () => {
      const device_key = vectors.service_key.public;
      expect(await refused(post({ ...BODY, device_key }))).toEqual([401, "bad_signature"]);
    });

    it("the device key is no point on the curve", async () => {
      const device_key = "02".repeat(32);
      expect(await refused(post({ ...BODY, device_key }))).toEqual([401, "bad_signature"]);
    });

    // R the identity and S zero: the runtime takes this signature under the identity key for any
    // message, and under the other keys of small order for some.
    const IDENTITY_SIGNATURE = `01${"00".repeat(63)}`;

    it("the device key is the identity point, whose signature anyone can write", async () => {
      const device_key = `01${"00".repeat(31)}`;
      const message = requestMessage(fromHex(device_key, 32)!, NOW);
      const key = await crypto.subtle.importKey("raw", fromHex(device_key, 32)!, "Ed25519", false, ["verify"]);
      expect(await crypto.subtle.verify("Ed25519", key, fromHex(IDENTITY_SIGNATURE, 64)!, message)).toBe(true);
      expect(await refused(post({ ...BODY, device_key, signature: IDENTITY_SIGNATURE }))).toEqual([
        401,
        "bad_signature",
      ]);
    });

    it.each([...SMALL_ORDER_KEYS])("the device key has small order: %s", async (device_key) => {
      // Whatever signature the runtime would take: the key is refused before it is asked.
      for (const signature of [IDENTITY_SIGNATURE, `${device_key}${"00".repeat(32)}`]) {
        for (let ms = NOW; ms < NOW + 64; ms++) {
          expect(await refused(post({ ...BODY, device_key, timestamp_ms: ms, signature }), ENV, ms)).toEqual([
            401,
            "bad_signature",
          ]);
        }
      }
    });

    it("the timestamp is too old or too new, though signed", async () => {
      expect(await refused(post(BODY), ENV, NOW + REQUEST_WINDOW_MS + 1)).toEqual([400, "stale_timestamp"]);
      expect(await refused(post(BODY), ENV, NOW - REQUEST_WINDOW_MS - 1)).toEqual([400, "stale_timestamp"]);
    });

    it.each([
      ["not JSON", "{"],
      ["an array", "[]"],
      ["null", "null"],
      ["empty", ""],
      ["invalid UTF-8", new Uint8Array([0x22, 0xff, 0x22])],
      ["a missing field", { token: TOKEN, device_key: BODY.device_key, timestamp_ms: NOW }],
      ["an extra field", { ...BODY, discord_id: "1" }],
      ["an empty token", { ...BODY, token: "" }],
      ["a token with a line break", { ...BODY, token: "a\r\nx-evil: 1" }],
      ["a token with a space", { ...BODY, token: "a b" }],
      ["a token past the limit", { ...BODY, token: "a".repeat(513) }],
      ["a token that is a number", { ...BODY, token: 1 }],
      ["an uppercase device key", { ...BODY, device_key: BODY.device_key.toUpperCase() }],
      ["a short device key", { ...BODY, device_key: BODY.device_key.slice(2) }],
      ["a long signature", { ...BODY, signature: `${BODY.signature}00` }],
      ["a signature in base64", { ...BODY, signature: btoa("x".repeat(64)) }],
      ["a timestamp as a string", { ...BODY, timestamp_ms: String(NOW) }],
      ["a fractional timestamp", { ...BODY, timestamp_ms: NOW + 0.5 }],
      ["a negative timestamp", { ...BODY, timestamp_ms: -1 }],
      ["a timestamp past 2^53", { ...BODY, timestamp_ms: 2 ** 60 }],
      ["a timestamp with an exponent", JSON.stringify(BODY).replace(String(NOW), "1.8e12")],
      ["a timestamp with a fraction of zero", JSON.stringify(BODY).replace(String(NOW), `${NOW}.0`)],
      ["a field given twice", JSON.stringify(BODY).replace("{", `{"token":"another-token",`)],
      ["a field given twice with one value", JSON.stringify(BODY).replace("{", `{"token":"${TOKEN}",`)],
      ["a string with an escape", JSON.stringify(BODY).replace(TOKEN, TOKEN.replace("d", "\\u0064"))],
    ])("the body is %s", async (_name, body) => {
      expect(await refused(post(body))).toEqual([400, "bad_request"]);
    });

    it("the body is larger than the limit", async () => {
      const big = JSON.stringify({ ...BODY, token: "a".repeat(4096) });
      expect(await refused(post(big))).toEqual([413, "body_too_large"]);
      // A sender that states no length, or a false one, is cut off as it streams.
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(big.slice(0, 1500)));
          controller.enqueue(new TextEncoder().encode(big.slice(1500)));
          controller.close();
        },
      });
      const streamed = new Request("https://api.audiomosh.party/v1/pass", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: stream,
      });
      expect(await refused(streamed)).toEqual([413, "body_too_large"]);
    });

    it("the body is not sent as JSON", async () => {
      expect(await refused(post(BODY, { "content-type": "text/plain" }))).toEqual([415, "unsupported_media_type"]);
      expect(await refused(post(BODY, {}))).toEqual([415, "unsupported_media_type"]);
    });

    it.each(["GET", "PUT", "DELETE", "OPTIONS"])("the method is %s", async (method) => {
      const { calls, deps } = answers(ME);
      const response = await handle(new Request("https://api.audiomosh.party/v1/pass", { method }), ENV, deps);
      expect(response.headers.get("allow")).toBe("POST");
      expect(await refusal(response)).toEqual([405, "method_not_allowed"]);
      expect(calls).toEqual([]);
    });

    it.each([
      ["no signing key", { PASS_SIGNING_KEY: "" }],
      ["a signing key of the wrong length", { PASS_SIGNING_KEY: "11".repeat(31) }],
      ["a key id that is no u32", { PASS_KEY_ID: "4294967296" }],
      ["a key id that is no number", { PASS_KEY_ID: "one" }],
      ["no application id", { DISCORD_APP_ID: "" }],
    ])("the service has %s", async (_name, change) => {
      expect(await refused(post(BODY), { ...ENV, ...change })).toEqual([500, "misconfigured"]);
    });
  });

  it("answers with nothing but the error", async () => {
    const { deps } = answers({ ...ME, application: { id: "1111111111111111111" } });
    const text = await (await handle(post(BODY), ENV, deps)).text();
    expect(text).toBe('{"error":"wrong_application"}');
  });
});

function preflight(origin: string | null, method = "POST") {
  const headers = new Headers({ "access-control-request-method": method });
  if (origin !== null) headers.set("origin", origin);
  return new Request("https://api.audiomosh.party/v1/pass", { method: "OPTIONS", headers });
}

const postFrom = (origin: string, body: unknown = BODY) => post(body, { "content-type": "application/json", origin });

const corsHeaders = (response: Response) =>
  Object.fromEntries([...response.headers].filter(([name]) => name.startsWith("access-control-")));

const PREFLIGHT_ALLOWS = {
  "access-control-allow-origin": PAGE,
  "access-control-allow-methods": "POST",
  "access-control-allow-headers": "content-type",
  "access-control-max-age": "86400",
};

describe("a browser on /v1/pass", () => {
  it("lets the invite page's preflight through, with no body and no signing key", async () => {
    for (const env of [ENV, { ...ENV, PASS_SIGNING_KEY: "" }]) {
      const { calls, deps } = answers(ME);
      const response = await handle(preflight(PAGE), env, deps);
      expect(response.status).toBe(204);
      expect(await response.text()).toBe("");
      expect(corsHeaders(response)).toEqual(PREFLIGHT_ALLOWS);
      expect(response.headers.get("vary")).toBe("Origin");
      expect(calls).toEqual([]);
    }
  });

  it.each([
    ["no origin", null, "POST"],
    ["another site", "https://example.com", "POST"],
    ["the origin `null`", "null", "POST"],
    ["a longer host", "https://audiomosh.party.evil.example", "POST"],
    ["plain http", "http://audiomosh.party", "POST"],
    ["another letter case", "https://AUDIOMOSH.party", "POST"],
    ["a trailing slash", `${PAGE}/`, "POST"],
    ["the invite page asking for PUT", PAGE, "PUT"],
  ])("refuses a preflight from %s", async (_name, origin, method) => {
    const { deps } = answers(ME);
    const response = await handle(preflight(origin, method), ENV, deps);
    expect(corsHeaders(response)).toEqual({});
    expect(response.headers.get("allow")).toBe("POST");
    expect(response.headers.get("vary")).toBe("Origin");
    expect(await refusal(response)).toEqual([405, "method_not_allowed"]);
  });

  it("gives the invite page the same pass, and lets it read the answer", async () => {
    const { deps } = answers(ME);
    const response = await handle(postFrom(PAGE), ENV, deps);
    expect(response.status).toBe(200);
    expect(corsHeaders(response)).toEqual({ "access-control-allow-origin": PAGE });
    expect(response.headers.get("vary")).toBe("Origin");
    expect(await response.json()).toEqual({ pass: VECTOR!.bytes, expires_at_ms: NOW + PASS_LIFETIME_MS });
  });

  it.each([
    ["bad_request", 400, "{", ENV, ME, 200],
    ["bad_signature", 401, { ...BODY, timestamp_ms: NOW + 1 }, ENV, ME, 200],
    ["discord_refused_token", 401, BODY, ENV, { message: "401: Unauthorized" }, 401],
    ["misconfigured", 500, BODY, { ...ENV, PASS_SIGNING_KEY: "" }, ME, 200],
  ])("lets the invite page read a %s refusal", async (error, status, body, env, discordBody, discordStatus) => {
    const { deps } = answers(discordBody, discordStatus);
    const response = await handle(postFrom(PAGE, body), env, deps);
    expect(corsHeaders(response)).toEqual({ "access-control-allow-origin": PAGE });
    expect(response.headers.get("vary")).toBe("Origin");
    expect(await refusal(response)).toEqual([status, error]);
  });

  it.each(["https://example.com", "null", `${PAGE}.evil.example`, ""])(
    "turns away a request from the origin %j before reading it or asking Discord",
    async (origin) => {
      const { calls, deps } = answers(ME);
      const request = postFrom(origin);
      const response = await handle(request, ENV, deps);
      expect(corsHeaders(response)).toEqual({});
      expect(response.headers.get("vary")).toBe("Origin");
      expect(await refusal(response)).toEqual([403, "origin_not_allowed"]);
      expect(request.bodyUsed).toBe(false);
      expect(calls).toEqual([]);
    },
  );

  it("gets no CORS header without an origin, as the app asks", async () => {
    const { deps } = answers(ME);
    const response = await handle(post(BODY), ENV, deps);
    expect(response.status).toBe(200);
    expect(corsHeaders(response)).toEqual({});
    expect(response.headers.get("vary")).toBe("Origin");
  });

  it("gets no CORS header outside /v1/pass", async () => {
    const { deps } = answers(ME);
    for (const path of ["/healthz", "/"]) {
      const request = new Request(`https://api.audiomosh.party${path}`, { headers: { origin: PAGE } });
      const response = await handle(request, ENV, deps);
      expect(corsHeaders(response)).toEqual({});
      expect(response.headers.get("vary")).toBeNull();
    }
  });
});

// No stand-in here: the Worker's own `fetch` entry, the runtime's `fetch` and clock, and Discord
// only as the network workerd is given (test/discord.ts).
describe("the entry point, with Discord on the network", () => {
  const deviceKey = fromHex(vectors.device_key.public, 32)!;

  async function ask(token: string) {
    const timestamp_ms = Date.now();
    const key = await importSigningKey(fromHex(vectors.device_key.seed, 32)!);
    const signature = await crypto.subtle.sign("Ed25519", key, requestMessage(deviceKey, timestamp_ms));
    const body = { ...BODY, token, timestamp_ms, signature: toHex(new Uint8Array(signature)) };
    return { timestamp_ms, response: await worker.fetch(post(body), ENV) };
  }

  it("signs a pass that the pinned service key verifies", async () => {
    const { timestamp_ms, response } = await ask(TOKEN);
    expect(response.status).toBe(200);
    const { pass, expires_at_ms } = (await response.json()) as { pass: string; expires_at_ms: number };
    const bytes = fromHex(pass, PASS_LEN)!;
    const view = new DataView(bytes.buffer);
    expect(view.getUint32(18)).toBe(VECTOR!.key_id);
    expect(view.getBigUint64(22)).toBe(BigInt(ME.user.id));
    expect(toHex(bytes.subarray(30, 62))).toBe(vectors.device_key.public);
    const issuedAtMs = Number(view.getBigUint64(62));
    expect(issuedAtMs).toBeGreaterThanOrEqual(timestamp_ms);
    expect(issuedAtMs).toBeLessThanOrEqual(Date.now());
    expect(Number(view.getBigUint64(70))).toBe(issuedAtMs + PASS_LIFETIME_MS);
    expect(expires_at_ms).toBe(issuedAtMs + PASS_LIFETIME_MS);
    const service = await crypto.subtle.importKey("raw", fromHex(vectors.service_key.public, 32)!, "Ed25519", false, [
      "verify",
    ]);
    expect(await crypto.subtle.verify("Ed25519", service, bytes.subarray(78), bytes.subarray(0, 78))).toBe(true);
  });

  it("answers the invite page's preflight", async () => {
    const response = await worker.fetch(preflight(PAGE), ENV);
    expect(response.status).toBe(204);
    expect(corsHeaders(response)).toEqual(PREFLIGHT_ALLOWS);
  });

  it("does not follow a redirect from Discord, which would carry the token along", async () => {
    const { response } = await ask(REDIRECTED_TOKEN);
    expect(await refusal(response)).toEqual([502, "discord_unavailable"]);
  });
});

describe("the deployed entry point", () => {
  it("answers /healthz", async () => {
    const response = await exports.default.fetch("https://api.audiomosh.party/healthz");
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ ok: true });
  });

  it("answers 404 elsewhere", async () => {
    const response = await exports.default.fetch("https://api.audiomosh.party/");
    expect(await refusal(response)).toEqual([404, "not_found"]);
  });

  it("signs nothing while it has no signing key", async () => {
    const response = await exports.default.fetch(post(BODY));
    expect(await refusal(response)).toEqual([500, "misconfigured"]);
  });
});
