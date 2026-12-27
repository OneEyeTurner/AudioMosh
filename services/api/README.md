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

The request message is `b"audiomosh-pass-request-v1"`, the 32 key bytes, then the timestamp as a big-endian u64 (`mosh_core::pass::request_message`). The timestamp must be within 5 minutes of the service's clock.

The answer is `200` with `{ "pass": "<284 lowercase hex characters>", "expires_at_ms": <number> }`. A pass lasts 7 days.

Every refusal is `{ "error": "<code>" }`:

| Status | Code | When |
|---|---|---|
| 400 | `bad_request` | The body is not exactly the four fields in their encodings. |
| 400 | `stale_timestamp` | The timestamp is more than 5 minutes from the service's clock. |
| 401 | `bad_signature` | The signature is not the device key's over this request. |
| 401 | `discord_refused_token` | Discord answered 401 for the token. |
| 403 | `wrong_application` | The token was issued to another Discord application. |
| 403 | `missing_scope` | The token lacks the `identify` scope. |
| 405 | `method_not_allowed` | Any method but `POST`. |
| 413 | `body_too_large` | The body is over 2048 bytes. |
| 415 | `unsupported_media_type` | The content type is not `application/json`. |
| 500 | `misconfigured` | The signing key, key id or application id is missing or malformed. |
| 502 | `discord_unavailable` | Discord failed, timed out after 5 s, or answered something unexpected. |

`GET /healthz` answers `{ "ok": true }`. The service sends no CORS headers, because its caller is the app's Rust side and never a web page.

## Test

```bash
npm ci
npm run typecheck
npm test
```

The tests run inside workerd, the Workers runtime, through `@cloudflare/vitest-plugin`. None calls Discord: each test hands the handler a stand-in for `fetch` and for the clock.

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

It prints the seed and the public key, and saves neither. The seed is the secret. The public key and its id go into the app's pinned list, which a later change adds.

Whoever holds the seed can forge a pass for any Discord id. Keep it out of the repository, chat and logs.

## Deploy

No part of this has been run. The steps, for when the owner decides to deploy:

1. In `wrangler.jsonc`, uncomment the `routes` line. It attaches `api.audiomosh.party` to the Worker as a custom domain, so the DNS record exists only while the Worker does.
2. Set the secret. Wrangler asks for the value, so it stays out of the shell history:

   ```bash
   npx wrangler secret put PASS_SIGNING_KEY
   ```

3. Deploy:

   ```bash
   npx wrangler deploy
   ```

4. Check `https://api.audiomosh.party/healthz`.

To change the key, make a new pair, ship an app release that pins the new public key under a new id beside the old one, then set the new secret and raise `PASS_KEY_ID` in one deploy. Passes signed by the old key keep working until they expire, for as long as the app still pins the old key.
