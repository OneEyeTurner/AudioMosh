# Discord Social SDK spike

Throwaway code for `docs/design/discord-friends.md`. It answers one question: can Rust load Discord's Social SDK, sign in, and read friends' status? Nothing here is part of the workspace, the app, the release or CI.

The SDK is not in this repo and must never be: its terms forbid redistributing it. Download the C++ SDK from the Developer Portal (the AudioMosh application, Games, Social SDK, Downloads) and unzip it somewhere outside the repo.

## Once, in the Developer Portal

On the AudioMosh application's OAuth2 page:

1. Add the redirect `http://127.0.0.1/callback`.
2. Turn on **Public Client**, so the token exchange needs no secret.

## Run on a Mac

This is the proof the design waits for: does the SDK return friends' status?

Before you run it: Discord shows the larger consent screen. It lists six permissions as one bundle: access your profile information; manage your friends list and blocked users; access your friends list and their online status; update your activity status; send and receive game invites; update your profile with your application activity. The program only reads. It calls nothing that changes a friend, an invite or your activity. It does open a live connection to Discord as you while it runs; whether that alone shows you as online to friends has not been checked, so it matters only if you are set to invisible. Afterwards you can remove the grant in Discord under User Settings, Authorized Apps, AudioMosh, Deauthorize.

1. Install the tools once, if they are missing: `xcode-select --install` (bindgen needs its libclang) and Rust from <https://rustup.rs>.
2. Download the SDK: <https://discord.com/developers/applications>, the AudioMosh application, Games, Social SDK, Downloads, the C++ archive. Unzip it outside the repo, for example to `~/Downloads/discord_social_sdk`. By Discord's docs that folder holds `include/cdiscord.h` and `lib/release/libdiscord_partner_sdk.dylib`; if the build finds neither, it says where it looked.
3. Open Discord and sign in, so the consent screen appears there.
4. In the repo, `cd prototypes/discord-sdk-spike`, then run:

```bash
xattr -dr com.apple.quarantine ~/Downloads/discord_social_sdk
DISCORD_SDK_DIR=~/Downloads/discord_social_sdk cargo run -- --status
```

The first line lets macOS load a library that came from a browser. If macOS still says the library "cannot be opened because Apple could not verify it", open System Settings, Privacy & Security, choose Open Anyway, and run the second line again. If the program stops at once with `Library not loaded`, run it with `DYLD_LIBRARY_PATH=~/Downloads/discord_social_sdk/lib/release` in front, and paste what `otool -L target/debug/discord-sdk-spike` prints.

A good result ends with `SPIKE OK` and looks like this, with one line per friend who is not offline:

```text
SDK 1.11.25943 (...)
client made; presence scopes: openid sdk.social_layer_presence
opening Discord or a browser to sign in...
authorized, redirect http://127.0.0.1/callback
token: 30 chars, expires in 604800 s, scopes: openid sdk.social_layer_presence
token accepted, connecting
status: Ready (error 0, detail 0)
signed in
  friend 1: online (0), AudioMosh activity: no
  friend 2: idle (3), AudioMosh activity: no
relationships 41: friends 38, not offline 2, in AudioMosh 0
servers: 12
SPIKE OK
```

The proof is the `friend` lines: each carries a status other than offline, and they match what Discord's own friends list shows at that moment. `in AudioMosh 0` is expected until a friend runs a build that sets an activity. More `status:` lines with error 0 before `Ready` are fine. A friend shown as `unknown (7)` is one whose status had not arrived.

A good result holds no token, no name and no id, so it is safe to paste. A line that starts with `FAIL`, a status line with a nonzero error, or `TIMEOUT` is a bad result. After a status line with a nonzero error the program keeps waiting for up to ten minutes: press Ctrl-C. A `FAIL` line carries Discord's own error text, which nobody has seen yet, so read it over before you paste it.

## Options

`DISCORD_SDK_DIR` is the unzipped `discord_social_sdk` folder, or one flat folder that holds `cdiscord.h` and the library (`libdiscord_partner_sdk.dylib` on macOS, `libdiscord_partner_sdk.so` on Linux, `discord_partner_sdk.lib` on Windows, where `discord_partner_sdk.dll` must also be on `PATH`).

With no flag it prints the counts only: friends, how many are not offline, how many are in AudioMosh, and how many servers you are in. `--status` adds a line per friend who is not offline, with their Discord status and whether they have an AudioMosh activity. The SDK shows no other app's activity. `--names` prints names: yours, and each friend's on the `--status` lines. Without it no name is printed. The program waits five seconds after it connects before it reads, because status can arrive after the friends list. It never prints a token.

`--load-only` stops after loading the SDK. `--device` asks the SDK for a sign-in by code; with no Discord running and no display it shows no code. `SPIKE_TOKEN_FILE=<file>` skips sign-in and uses the access token in that file. `SPIKE_LOG=1` adds the SDK's own log lines; those include the sign-in URL, so do not paste them anywhere public.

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
- On 2026-12-27 the `--status` mode and the macOS build script were checked on Linux against a stand-in library with made-up friends. They have not been built on macOS or run against the real SDK.

Not yet run with the SDK: the sign-in itself, the friends list and presence. Those need a real Discord account to approve that screen.
