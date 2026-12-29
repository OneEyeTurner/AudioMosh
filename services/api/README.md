# The pass service

One Cloudflare Worker with two jobs. It vouches that a Discord account holds an AudioMosh device key, and it keeps a small directory so that Discord friends can find each other's devices. `ARCHITECTURE.md` (Security, Passes) says why there are passes, and `crates/mosh-core/src/pass.rs` documents their bytes. `docs/design/friend-directory.md` is the design of the directory.

`.github/workflows/api-deploy.yml` deploys it from `main` to `https://api.audiomosh.party`, once the owner has given the workflow its token ("Before the first deploy"). It has been live since 2026-12-27. The app pins its public key as key 1 (`pass::SERVICE_KEYS` in `crates/mosh-core/src/pass.rs`).

The service stores one thing, the friend directory ("The friend directory"). A request for a pass stores nothing. It has no KV, D1, queue or log, and it never logs a token, a pass, a Discord id or a key.

## Passes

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

This holds for all three `POST` routes: `/v1/pass`, `/v1/directory` and `/v1/directory/remove`.

The app's Rust side sends no `Origin` header. The one web page that may call is the invite page, at `https://audiomosh.party`. `PAGE_ORIGINS` in `src/index.ts` names it, in code, so that a deploy setting cannot widen the list. A browser sets `Origin` itself, so another site's page cannot claim to be this one.

- The page's preflight (`OPTIONS` that asks for `POST`) gets `204`. It allows that origin, `POST` and the `content-type` header for 86400 s, and no credentials.
- A `POST` from the page gets `access-control-allow-origin` on the answer and on every refusal the Worker gives, so the page can read the error code. The zone's rate limit answers before the Worker, without the header.
- Every answer on the three routes carries `vary: Origin`. No other path sends CORS headers.

## The friend directory

A signed-in device checks in. That files its key for 7 to 8 days, and answers with the listed device keys of its Discord friends. The directory admits nobody: a host still checks a pass against the connection's key and its own friends list.

### What is stored

One row for each listed device, in the SQLite database of one Durable Object (class `Directory`, name `v1`):

| Column | Bytes | What it is |
|---|---|---|
| `device` | 32 | A keyed hash of the device's public key. |
| `account` | 32 | A keyed hash of the Discord user id. |
| `sealed` | 60 | The device's public key, encrypted under a key made from the Discord user id. |
| `expires_ms` | 8 | When the row runs out. |

A second table, `removed`, holds the `device` or `account` hash of each removal for 10 minutes, with the time the request was signed and the time it was applied. A removal of a device that had no row is held in the object's memory for those 10 minutes and writes nothing, so removals signed by keys made for the purpose cannot spend the plan's daily writes. One more value, the check word, says which seed made the hashes.

No Discord id, name, picture, token, pass, friends list, room, address or IP is stored. The service reads a caller's friends list from Discord with the caller's own token, uses it for that one answer and drops it.

All the keys come from `PASS_SIGNING_KEY`, so there is no new secret. When the seed changes, the check word no longer matches, and the object deletes every row. Each device files itself again at its next check-in.

### For how long

A row runs out at the end of the UTC day 7 days after its device last checked in. A second check-in on one day writes nothing. A row past its time is not answered, and an alarm deletes it once a day.

Cloudflare keeps a 30-day history of a SQLite Durable Object for point-in-time recovery, and someone with Editor access to the Worker can export the database as of any moment in it. So a removed or expired row can be recovered for 30 more days by whoever controls the Cloudflare account. It holds two keyed hashes, a sealed key and a date. Without the seed it names nobody.

### `POST /v1/directory`

The check-in. The body and its rules are those of `POST /v1/pass`: `token`, `device_key`, `timestamp_ms` and `signature`. The signature is the device key's over `b"audiomosh-directory-v1"`, the 32 key bytes, the timestamp as a big-endian u64 and the SHA-256 of the token.

The answer is `200`:

```json
{
  "expires_at_ms": 1800662400000,
  "friends": [{ "id": "80351110224678912", "devices": ["<64 hex>", "<64 hex>"] }]
}
```

`expires_at_ms` is when the caller's own row runs out. `friends` holds only friends with a listed device, in order of id, each with its devices in order of their bytes. No time of another account is in the answer.

The request names no account. The service looks up the ids that Discord gives as the caller's friends, and no others. The list is empty, and the device is still filed, when the token lacks `relationships.read`, when Discord answers 403 for the friends list, or when the list is over 1 MiB.

### `POST /v1/directory/remove`

It has two forms, and both answer `200` with `{ "ok": true }`, whether or not a row was there.

- **This device:** `device_key`, `timestamp_ms` and `signature`, signed over `b"audiomosh-directory-remove-v1"`, the key and the timestamp. It needs no token and makes no call to Discord.
- **The whole account:** the same with `token`, and the SHA-256 of the token at the end of the signed message. It removes every row of the token's account.

For 10 minutes a removal then wins over a check-in for that device or account that was signed no later than the removal, or that the Worker got before the removal was applied. Such a check-in gets `409 removed`.

### Refusals

Both routes refuse as `POST /v1/pass` does, with the codes in its table. The device form of a removal calls no Discord, so it gets none of the Discord codes. A missing `DIRECTORY` binding is `500 misconfigured`. A friends request that Discord answers 401 is `401 discord_refused_token`. Any other failure of it, but for the 403 above, is `502 discord_unavailable`, and nothing is filed. Two codes are new:

| Status | Code | When |
|---|---|---|
| 409 | `removed` | A removal of this device or account came after this check-in. Sign a new one. |
| 429 | `slow_down` | The account has checked in, or the device or account has removed, too often. Wait 5 minutes or 30 s. |
| 503 | `directory_unavailable` | The directory's object failed: overloaded, or past a daily limit of the plan. Try again on the next clock. |

### Limits

| Limit | Value |
|---|---|
| Requests per IP | The zone's rate limiting rule, on every path under `/v1/` ("Before the first deploy") |
| Check-ins per account | 4, then one every 5 minutes |
| Removals per device | 4, then one every 30 s |
| Devices per account | 4. A fifth pushes out the one that expires first. |
| Friends looked up | 1,000, the lowest ids first |
| Friends list from Discord | 1 MiB, and 5 s |
| Devices answered | 128, those that expire latest first |

The object counts check-ins and removals in memory, for at most 4,096 accounts and 4,096 devices. A restart of the object forgets the counts.

## Test

```bash
npm ci
npm run typecheck
npm test
```

The tests run inside workerd, the Workers runtime, through `@cloudflare/vitest-plugin`, under the compatibility settings in `wrangler.jsonc`, with a real Durable Object. None calls Discord. Most hand the handler a stand-in for `fetch` and for the clock. The tests under "the entry point, with Discord on the network" hand it nothing: they call the Worker's own `fetch` entry, which calls the runtime's `fetch`, and `vitest.config.ts` gives workerd `test/discord.ts` as its whole network. An option to `fetch` that the runtime refuses fails there.

`test/directory.test.ts` builds the directory's signed messages itself, from the design, so a change to the bytes on the wire fails there.

`test/vectors/pass.json` is shared with the Rust verifier. `test/pass.test.ts` checks that the signer still writes exactly those bytes, and `cargo test -p mosh-core pass` verifies them. After a deliberate change to the layout, change `crates/mosh-core/src/pass.rs` to match, then write the file again with `npm run vectors`. The keys in that file are test keys.

Adding a package with npm 10.9 fails without the `legacy-peer-deps` line in `.npmrc`. `npm ci` works either way.

## Configuration

| Name | Kind | Value |
|---|---|---|
| `DISCORD_APP_ID` | variable in `wrangler.jsonc` | The AudioMosh application's id on Discord. |
| `PASS_KEY_ID` | variable in `wrangler.jsonc` | The signing key's id, a u32. The app pins each public key under its id. |
| `PASS_SIGNING_KEY` | secret | The Ed25519 signing key's 32-byte seed, 64 lowercase hex characters. |
| `DIRECTORY` | Durable Object binding in `wrangler.jsonc` | The friend directory. |

## Make a key pair

```bash
npm run keygen
```

It prints the seed and the public key, and saves neither. The seed is the secret. The public key and its id go into the app's pinned list, `pass::SERVICE_KEYS`. That is for a test key. Make the production key as "After the first deploy" says, so that nobody sees its seed.

Whoever holds the seed can forge a pass for any Discord id. Keep it out of the repository, chat and logs.

## Before the first deploy

Each step is the owner's, in the Cloudflare, GitHub and Discord dashboards. The token comes last, because it is what lets the service go live.

1. **Limit requests per IP.** The Worker does not count requests per IP, and each request that passes the signature check can cost a call to Discord from Cloudflare's addresses. So the `audiomosh.party` zone has a rate limiting rule (Security, WAF, Rate limiting rules), made on 2026-12-27: it counts by IP and Cloudflare data center, and blocks for 10 seconds above 10 requests in 10 seconds. Its id is `8d384db226d4436594588940f257bef2`. It must match every path under `/v1/`: `http.host eq "api.audiomosh.party" and starts_with(http.request.uri.path, "/v1/")`. It was made with `http.request.uri.path eq "/v1/pass"`, so widen it before the directory deploys. Check that it is still there and enabled before a deploy that changes a path. An app asks for a pass once in 7 days. The invite page's sign-in is a pass and a check-in, each with a preflight, whose answer the browser caches for at most `max-age`; its sign out is one removal.
2. **Keep the Discord application's redirect URIs to loopback and the invite page.** In the Discord developer portal (OAuth2, Redirects), list only `http://127.0.0.1` and `http://localhost` addresses and exactly `https://audiomosh.party/join/discord/`. The service gives a pass to whoever brings a token of this application, so every listed redirect must be a place where only AudioMosh's own code runs. Never add another site. Add the invite page's address only once the owner has decided about the token that publishes `audiomosh.party` (`docs/design/discord-friends.md`, What this costs).
3. **Claim a workers.dev subdomain.** The Cloudflare account needs one before a Worker with a Durable Object deploys, although `workers_dev` stays false. Without it the deploy fails with error 10063.
4. **Give the deploy workflow its token.** In Cloudflare (My Profile, API Tokens, Create Custom Token), make a token with two permissions: Account, Workers Scripts, Edit, for the AudioMosh account only; and Zone, Workers Routes, Edit, for the zone `audiomosh.party` only. In the repository on GitHub (Settings, Environments), make the environment `cloudflare-api`, limit its deployment branches to `main`, and only then save the token as its secret `CLOUDFLARE_WORKERS_API_TOKEN`. GitHub makes a missing environment by itself, with no branch rule, the first time the workflow runs, so the environment may be there already: set the rule before the secret. Adding the secret starts nothing, so then run the workflow by hand (Actions, api-deploy, Run workflow, on `main`). Whoever holds this token can deploy a Worker that reads the signing key, which is why it is an environment secret that only a run on `main` can read, and why it is not the Pages token that `storybook-pages.yml` gives to every pull request.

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

A deploy makes the directory's Durable Object from `wrangler.jsonc`, with nothing to make by hand.

A push to `main` that changes `services/api/` runs `api-deploy.yml`: it tests the service in one job, and in a second job installs Wrangler without running any package's install script, runs `npx wrangler deploy`, and probes the deployed service. The job does nothing while the `cloudflare-api` environment has no `CLOUDFLARE_WORKERS_API_TOKEN`. The `routes` line in `wrangler.jsonc` attaches `api.audiomosh.party` to the Worker as a custom domain, so the DNS record exists only while the Worker does. A deploy keeps the Worker's secrets. The workflow can also be run by hand from `main` (Actions, api-deploy, Run workflow), for example after the key is set.

To change the key, make a new pair and ship an app release that pins the new public key under a new id beside the old one. Passes signed by the old key keep working until they expire, for as long as the app still pins the old key. The switch itself has no safe procedure yet: `PASS_KEY_ID` changes with a push to `main` and the secret changes at once from the owner's machine, so between the two the service signs with one key under the other's id, and hosts refuse those passes for up to 7 days. Work that out before the first key change. A new seed also empties the friend directory.

## Probe

```bash
npm run probe
```

It asks the deployed service eight questions that need no Discord account, and fails unless each gets its documented answer: `GET /healthz`, a preflight from `https://audiomosh.party` (`204` that allows it), a preflight from `https://example.com` (no allowed origin), a request for a pass signed by another key (`401 bad_signature`), a well signed request with a junk token (`401 discord_refused_token`), a check-in with a junk token (`401 discord_refused_token`), a removal signed by another key (`401 bad_signature`), and a removal for a device made on the spot (`200`). The last one reaches the Durable Object, so it fails when the object is missing. It leaves one entry in `removed` for 10 minutes. The deploy workflow runs it after each deploy, so a service that lost its key or its configuration fails the deploy. `--unkeyed` lets a service that has no signing key yet (`500 misconfigured`) pass with a warning. `npm run probe -- http://127.0.0.1:8787` asks a local `npm run dev`, which needs a test `PASS_SIGNING_KEY` in `.dev.vars` or the `--unkeyed` flag.
