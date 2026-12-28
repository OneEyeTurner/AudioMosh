# The pass service

One Cloudflare Worker with one job: it vouches that a Discord account holds an AudioMosh device key. `ARCHITECTURE.md` (Security, Passes) says why, and `crates/mosh-core/src/pass.rs` documents the bytes.

`.github/workflows/api-deploy.yml` deploys it from `main` to `https://api.audiomosh.party`, once the owner has given the workflow its token ("Before the first deploy"). It has been live since 2026-12-27. The app pins its public key as key 1 (`pass::SERVICE_KEYS` in `crates/mosh-core/src/pass.rs`).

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
| 403 | `origin_not_allowed` | A `POST` carries an `Origin` other than the invite page's. It is refused before the body is read. |
| 403 | `wrong_application` | The token was issued to another Discord application. |
| 403 | `missing_scope` | The token lacks the `identify` scope. |
| 405 | `method_not_allowed` | Any method but `POST`, except the invite page's preflight. |
| 413 | `body_too_large` | The body is over 2048 bytes. |
| 415 | `unsupported_media_type` | The content type is not `application/json`. |
| 500 | `misconfigured` | The signing key, key id or application id is missing or malformed. |
| 502 | `discord_unavailable` | Discord failed, timed out after 5 s, or answered something unexpected, a redirect included. |

`GET /healthz` answers `{ "ok": true }`.

### Callers

The app's Rust side sends no `Origin` header. The one web page that may call is the invite page, at `https://audiomosh.party`. `PAGE_ORIGINS` in `src/index.ts` names it, in code, so that a deploy setting cannot widen the list. A browser sets `Origin` itself, so another site's page cannot claim to be this one.

- The page's preflight (`OPTIONS` that asks for `POST`) gets `204`. It allows that origin, `POST` and the `content-type` header for 86400 s, and no credentials.
- A `POST` from the page gets `access-control-allow-origin` on the pass and on every refusal the Worker gives, so the page can read the error code. The zone's rate limit answers before the Worker, without the header.
- Every answer on `/v1/pass` carries `vary: Origin`. No other path sends CORS headers.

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

It prints the seed and the public key, and saves neither. The seed is the secret. The public key and its id go into the app's pinned list, `pass::SERVICE_KEYS`. That is for a test key. Make the production key as "After the first deploy" says, so that nobody sees its seed.

Whoever holds the seed can forge a pass for any Discord id. Keep it out of the repository, chat and logs.

## Before the first deploy

Each step is the owner's, in the Cloudflare, GitHub and Discord dashboards. The token comes last, because it is what lets the service go live.

1. **Limit requests per IP.** The Worker has no storage, so it cannot count requests, and each request that passes the signature check costs one call to Discord from Cloudflare's addresses. So the `audiomosh.party` zone has a rate limiting rule (Security, WAF, Rate limiting rules), made on 2026-12-27: it matches `http.host eq "api.audiomosh.party" and http.request.uri.path eq "/v1/pass"`, counts by IP and Cloudflare data center, and blocks for 10 seconds above 10 requests in 10 seconds. Its id is `8d384db226d4436594588940f257bef2`. Check that it is still there and enabled before a deploy that changes the path. An app asks for a pass once in 7 days. The invite page's preflight is one more request on that path, and the browser caches its answer for at most `max-age`.
2. **Keep the Discord application's redirect URIs to loopback and the invite page.** In the Discord developer portal (OAuth2, Redirects), list only `http://127.0.0.1` and `http://localhost` addresses and exactly `https://audiomosh.party/join/discord/`. The service gives a pass to whoever brings a token of this application, so every listed redirect must be a place where only AudioMosh's own code runs. Never add another site. Add the invite page's address only once the token that publishes `audiomosh.party` is out of reach of pull request jobs (`docs/design/discord-friends.md`, What this costs).
3. **Give the deploy workflow its token.** In Cloudflare (My Profile, API Tokens, Create Custom Token), make a token with two permissions: Account, Workers Scripts, Edit, for the AudioMosh account only; and Zone, Workers Routes, Edit, for the zone `audiomosh.party` only. In the repository on GitHub (Settings, Environments), make the environment `cloudflare-api`, limit its deployment branches to `main`, and only then save the token as its secret `CLOUDFLARE_WORKERS_API_TOKEN`. GitHub makes a missing environment by itself, with no branch rule, the first time the workflow runs, so the environment may be there already: set the rule before the secret. Adding the secret starts nothing, so then run the workflow by hand (Actions, api-deploy, Run workflow, on `main`). Whoever holds this token can deploy a Worker that reads the signing key, which is why it is an environment secret that only a run on `main` can read, and why it is not the Pages token that `storybook-pages.yml` gives to every pull request.

## After the first deploy

**Make the production key so that nobody sees the seed.** The owner did this on 2026-12-27, and key 1 in `pass::SERVICE_KEYS` is its public key. Do not run the command below again on the live service before you read the key change paragraph under Deploy: it overwrites the only copy of the seed, and every pass signed after that fails against the key the app pins. With `--pipe`, `keygen` writes the seed to standard output and the public key to standard error, and Wrangler reads a secret from a pipe. So the seed goes from one process to the other, and the terminal shows only the public key to pin:

```bash
npm ci
npx wrangler login
node scripts/keygen.ts --pipe | CLOUDFLARE_ACCOUNT_ID=c992d675ce2586f55498aabaa0c882a5 npx wrangler secret put PASS_SIGNING_KEY
```

It needs Node 22.18 or newer, and the Worker has to exist. The secret takes effect at once, with no new deploy.

**Show a wrong clock in the app.** A device whose clock is more than 5 minutes from the service's gets `400 stale_timestamp`, and no retry helps. The app must tell the user to set the clock, not that Discord failed.

## Deploy

A push to `main` that changes `services/api/` runs `api-deploy.yml`: it tests the service in one job, and in a second job installs Wrangler without running any package's install script, runs `npx wrangler deploy`, and probes the deployed service. The job does nothing while the `cloudflare-api` environment has no `CLOUDFLARE_WORKERS_API_TOKEN`. The `routes` line in `wrangler.jsonc` attaches `api.audiomosh.party` to the Worker as a custom domain, so the DNS record exists only while the Worker does. A deploy keeps the Worker's secrets. The workflow can also be run by hand from `main` (Actions, api-deploy, Run workflow), for example after the key is set.

To change the key, make a new pair and ship an app release that pins the new public key under a new id beside the old one. Passes signed by the old key keep working until they expire, for as long as the app still pins the old key. The switch itself has no safe procedure yet: `PASS_KEY_ID` changes with a push to `main` and the secret changes at once from the owner's machine, so between the two the service signs with one key under the other's id, and hosts refuse those passes for up to 7 days. Work that out before the first key change.

## Probe

```bash
npm run probe
```

It asks the deployed service five questions that need no Discord account, and fails unless each gets its documented answer: `GET /healthz`, a preflight from `https://audiomosh.party` (`204` that allows it), a preflight from `https://example.com` (no allowed origin), a request for a pass signed by another key (`401 bad_signature`), and a well signed request with a junk token (`401 discord_refused_token`). The deploy workflow runs it after each deploy, so a service that lost its key or its configuration fails the deploy. `--unkeyed` lets a service that has no signing key yet (`500 misconfigured`) pass with a warning. `npm run probe -- http://127.0.0.1:8787` asks a local `npm run dev`, which needs a test `PASS_SIGNING_KEY` in `.dev.vars` or the `--unkeyed` flag.
