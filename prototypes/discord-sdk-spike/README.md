# Discord Social SDK spike

Throwaway code for `docs/design/discord-friends.md`. It answers one question: can Rust on Linux load Discord's Social SDK, sign in, and read the friends list? Nothing here is part of the workspace, the app, the release or CI.

The SDK is not in this repo and must never be: its terms forbid redistributing it. Download the C++ SDK from the Developer Portal (the AudioMosh application, Games, Social SDK, Downloads) and unzip it somewhere outside the repo.

## Once, in the Developer Portal

On the AudioMosh application's OAuth2 page:

1. Add the redirect `http://127.0.0.1/callback`.
2. Turn on **Public Client**, so the token exchange needs no secret.

## Run

`DISCORD_SDK_DIR` is a folder that holds `cdiscord.h` and `libdiscord_partner_sdk.so`.

```bash
DISCORD_SDK_DIR=/path/to/sdk cargo run
```

It opens Discord, or a browser when Discord is not running, and asks you to approve AudioMosh. Then it prints who signed in, how many friends you have, how many are online and how many are in AudioMosh, and how many servers you are in. It ends with `SPIKE OK`. It never prints a token.

`cargo run -- --load-only` stops after loading the SDK. `--names` also prints the first three friends' names. `--device` asks the SDK for a sign-in by code; with no Discord running and no display it shows no code. `SPIKE_TOKEN_FILE=<file>` skips sign-in and uses the access token in that file. `SPIKE_LOG=1` adds the SDK's own log lines; those include the sign-in URL, so do not paste them anywhere public.

## Found so far

On 2026-12-27, in a Linux container with no Discord and no browser, with SDK 1.11.25943:

- The library loads and links from Rust through bindgen over `cdiscord.h`. It needs glibc 2.29 and links PulseAudio, ALSA and X11.
- With no Discord running it starts a loopback web server and tries to open a browser at `discord.com/oauth2/authorize` with the scopes `openid sdk.social_layer_presence`.
- The debug library is 213 MB, 37 MB stripped. A release must ship the release library.

- The SDK talks to `gaming-sdk.com`, and posts usage analytics to a `science` endpoint there beside each request.
- Sign-in by code needs **Public Client** on: without it Discord answers `invalid_client`. With it, `discord.com/api/v10/oauth2/device/authorize` returns a code to approve at `discord.com/activate`.
- The consent screen for `openid sdk.social_layer_presence` asks for more than the feature needs. It lists: access your profile information; manage your Discord friends list and blocked users; access your friends list and their online status; update your activity status; send and receive game invites; update your profile with your application activity. The scope is one bundle, so none of these can be left out. The owner declined it on 2026-12-27.

- Plain sign-in, with no SDK, works end to end. A sign-in by code for the scope `identify` shows one permission ("Access your username, avatar, and banner"). With that token, `GET /users/@me` returns the id, username, display name and avatar, and `GET /oauth2/@me` names the application the token was issued to, which is the check a pass service needs. The friends list answers 401. The SDK accepts the token, connects, then disconnects with error 4004. The token was revoked afterwards (HTTP 200).
- The friends list reads without the SDK. A sign-in for `identify relationships.read` shows two permissions ("Access your username, avatar, and banner" and "See your friends, pending friend requests, and blocked users"). With that token, `GET /users/@me/relationships` answers 200 with one entry per friend: `id`, `type`, `nickname`, `since` and a `user` with id, username, display name and avatar. It carries no online status and no activity. The SDK refuses this token too (disconnects with 4004). The token was revoked afterwards (HTTP 200).
- These tests used sign-in by code. The app would use the browser flow with PKCE, which has not been run.
- Discord's docs say `relationships.read` needs Discord's approval. It works for this application today; whether it stays granted, and for users other than the owner, is not known.

Not yet run with the SDK: the sign-in itself, the friends list and presence. Those need a real Discord account to approve that screen.
