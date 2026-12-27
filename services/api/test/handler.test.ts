import { exports } from "cloudflare:workers";
import { describe, expect, it } from "vitest";

import { type Deps, type Env, handle } from "../src/index.ts";
import { PASS_LIFETIME_MS, REQUEST_WINDOW_MS, fromHex, requestMessage, toHex } from "../src/pass.ts";
import vectors from "./vectors/pass.json";

const NOW = vectors.request.timestamp_ms;
const APP_ID = "1579251998383939636";
const TOKEN = "discord-access-token";
const [VECTOR] = vectors.passes;

const ENV: Env = {
  DISCORD_APP_ID: APP_ID,
  PASS_KEY_ID: String(VECTOR!.key_id),
  PASS_SIGNING_KEY: vectors.service_key.seed,
};

/** What Discord answers for a token of this app with the `identify` scope. */
const ME = {
  application: { id: APP_ID, name: "AudioMosh" },
  scopes: ["identify", "relationships.read"],
  expires: "2027-01-03T00:00:00+00:00",
  user: { id: VECTOR!.discord_id, username: "bix" },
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
        redirect: "error",
        hasTimeout: true,
      },
    ]);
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
    ["an answer with no application", () => Response.json({ scopes: ["identify"], user: ME.user })],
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

    it("the device key is arbitrary bytes", async () => {
      const device_key = `02${"00".repeat(31)}`;
      expect(await refused(post({ ...BODY, device_key }))).toEqual([401, "bad_signature"]);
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
