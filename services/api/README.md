# The pass service

One Cloudflare Worker with one job: it vouches that a Discord account holds an AudioMosh device key. `ARCHITECTURE.md` (Security, Passes) says why, and `crates/mosh-core/src/pass.rs` documents the bytes.

**Nothing is deployed.** This folder holds the code and its tests. No Worker, DNS record or secret exists yet, the app pins no key, and no CI job deploys.

The service stores nothing: it has no KV, D1, queue or log. It never logs a token, a pass or a Discord id.

## The endpoint

`POST /v1/pass` with `content-type: application/json` and a body of at most 2048 bytes:

```json
{
  "token": "<Discord access token issued to the AudioMosh application>",
  "device_key": "<the device's Ed25519 public key, 64 lowercase hex characters>",
  "timestamp_ms": 1800000000000,
  "signature": "<the device key's signature over the request message, 128 lowercase hex characters>"
}
```

The body holds each of the four fields once, in any order, with any white space between them. The timestamp is written in plain digits (`1800000000000`, never `1.8e12` or `1800000000000.0`), and no string uses a `\` escape.

The request message is `b"audiomosh-pass-request-v1"`, the 32 key bytes, then the timestamp as a big-endian u64 (`mosh_core::pass::request_message`). The timestamp must be within 5 minutes of the service's clock.

The device key must be one that somebody has to hold: the service refuses the 14 encodings of a curve point of small order (`SMALL_ORDER_KEYS` in `src/pass.ts`) with `bad_signature`, because a signature anyone can write verifies under them.

The answer is `200` with `{ "pass": "<284 lowercase hex characters>", "expires_at_ms": <number> }`. A pass lasts 7 days.

Every refusal is `{ "error": "<code>" }`:

| Status | Code | When |
|---|---|---|
| 400 | `bad_request` | The body is not exactly the four fields, each once and in its one encoding. |
| 400 | `stale_timestamp` | The timestamp is more than 5 minutes from the service's clock. |
| 401 | `bad_signature` | The signature is not the device key's over this request, or the device key is no curve point or has small order. |
| 401 | `discord_refused_token` | Discord answered 401 for the token. |
| 403 | `wrong_application` | The token was issued to another Discord application. |
| 403 | `missing_scope` | The token lacks the `identify` scope. |
| 405 | `method_not_allowed` | Any method but `POST`. |
| 413 | `body_too_large` | The body is over 2048 bytes. |
| 415 | `unsupported_media_type` | The content type is not `application/json`. |
| 500 | `misconfigured` | The signing key, key id or application id is missing or malformed. |
| 502 | `discord_unavailable` | Discord failed, timed out after 5 s, or answered something unexpected, a redirect included. |

`GET /healthz` answers `{ "ok": true }`. The service sends no CORS headers, because its caller is the app's Rust side and never a web page.

## Test

```bash
npm ci
npm run typecheck
npm test
```

The tests run inside workerd, the Workers runtime, through `@cloudflare/vitest-plugin`, under the compatibility settings in `wrangler.jsonc`. None calls Discord. Most hand the handler a stand-in for `fetch` and for the clock. The tests under "the entry point, with Discord on the network" hand it nothing: they call the Worker's own `fetch` entry, which calls the runtime's `fetch`, and `vitest.config.ts` gives workerd `test/discord.ts` as its whole network. An option to `fetch` that the runtime refuses fails there.

`test/vectors/pass.json` is shared with the Rust verifier. `test/pass.test.ts` checks that the signer still writes exactly those bytes, and `cargo test -p mosh-core pass` verifies them. After a deliberate change to the layout, change `crates/mosh-core/src/pass.rs` to match, then write the file again with `npm run vectors`. The keys in that file are test keys.

Adding a package with npm 10.9 fails without the `legacy-peer-deps` line in `.npmrc`. `npm ci` works either way.

## Configuration

| Name | Kind | Value |
|---|---|---|
| `DISCORD_APP_ID` | variable in `wrangler.jsonc` | The AudioMosh application's id on Discord. |
| `PASS_KEY_ID` | variable in `wrangler.jsonc` | The signing key's id, a u32. The app pins each public key under its id. |
| `PASS_SIGNING_KEY` | secret | The Ed25519 signing key's 32-byte seed, 64 lowercase hex characters. |

## Make a key pair

```bash
npm run keygen
```

It prints the seed and the public key, and saves neither. The seed is the secret. The public key and its id go into the app's pinned list, which a later change adds. That is for a test key. Make the production key as "Before the first deploy" says, so that nobody sees its seed.

Whoever holds the seed can forge a pass for any Discord id. Keep it out of the repository, chat and logs.

## Before the first deploy

None of this has been done. Each step is the owner's, in the Cloudflare and Discord dashboards.

1. **Limit requests per IP.** The Worker has no storage, so it cannot count requests, and each request that passes the signature check costs one call to Discord from Cloudflare's addresses. In the `audiomosh.party` zone, add a rate limiting rule (Security, WAF, Rate limiting rules) that matches `http.host eq "api.audiomosh.party" and http.request.uri.path eq "/v1/pass"`, counts by IP, and blocks above a low rate such as 10 requests in 10 seconds. An app asks for a pass once in 7 days.
2. **Keep the Discord application's redirect URIs to loopback only.** In the Discord developer portal (OAuth2, Redirects), list only `http://127.0.0.1` and `http://localhost` addresses. The service gives a pass to whoever brings a token of this application, so a redirect URI on a web site would let that site collect a token and take a pass for the account.
3. **Make the production key so that nobody sees the seed.** With `--pipe`, `keygen` writes the seed to standard output and the public key to standard error, and Wrangler reads a secret from a pipe. So the seed goes from one process to the other, and the terminal shows only the public key to pin:

   ```bash
   node scripts/keygen.ts --pipe | npx wrangler secret put PASS_SIGNING_KEY
   ```

   This replaces step 2 under Deploy. The command has not been run against Cloudflare.
4. **Show a wrong clock in the app.** A device whose clock is more than 5 minutes from the service's gets `400 stale_timestamp`, and no retry helps. The app must tell the user to set the clock, not that Discord failed.

## Deploy

No part of this has been run. The steps, for when the owner decides to deploy:

1. In `wrangler.jsonc`, uncomment the `routes` line. It attaches `api.audiomosh.party` to the Worker as a custom domain, so the DNS record exists only while the Worker does.
2. Set the secret, as "Before the first deploy" says for the production key. For a key that already exists, Wrangler asks for the value, so it stays out of the shell history:

   ```bash
   npx wrangler secret put PASS_SIGNING_KEY
   ```

3. Deploy:

   ```bash
   npx wrangler deploy
   ```

4. Check `https://api.audiomosh.party/healthz`.

To change the key, make a new pair, ship an app release that pins the new public key under a new id beside the old one, then set the new secret and raise `PASS_KEY_ID` in one deploy. Passes signed by the old key keep working until they expire, for as long as the app still pins the old key.
