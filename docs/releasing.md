# Releasing AudioMosh

Installed apps update from the newest published release of this repo. Publishing a release ships it to every friend within 6 hours, so go through this list each time. `ARCHITECTURE.md` (Updates) explains the design.

There are two channels:

- **AudioMosh** updates from published `vX.Y.Z` releases. You make each one by hand, as below.
- **AudioMosh Dev** updates from the rolling `dev` prerelease, which every push to `main` replaces on its own. See [The dev channel](#the-dev-channel).

## Once: the signing key

Done for key ID `ED428D4D81E6C6E4`: the secrets exist and its public key is in `tauri.conf.json`. Repeat only to replace the key, and read "A lost or leaked key" first.

1. Generate the key pair on your own machine and choose a password:
   `npm --prefix app run tauri signer generate -- -w ~/.tauri/audiomosh.key`
2. Store the private key and its password as repo secrets, without pasting them anywhere else:
   `gh secret set TAURI_SIGNING_PRIVATE_KEY --repo OneEyeTurner/AudioMosh < ~/.tauri/audiomosh.key`
   `gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo OneEyeTurner/AudioMosh` (it prompts for the value)
3. Back up `~/.tauri/audiomosh.key` and the password offline, for example in a password manager and on a USB stick. If the key is lost, every friend has to reinstall by hand.
4. Put the contents of `~/.tauri/audiomosh.key.pub` in `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`, and merge that through a PR. The public key is not secret. `tauri.dev.conf.json` sets no key of its own, so AudioMosh Dev uses the same one.

The workflows refuse to build while the secret is missing or the public key is still the placeholder. Only the sign job of `bundle.yml` receives the key.

## Each release

1. Set the new version in `[workspace.package]` of the root `Cargo.toml`, and in `app/package.json` to match. The app reports the Cargo version. Merge to `main`.
2. Optional dry run: run the release workflow on `main` with `os=all` (`gh workflow run release.yml --ref main -f os=all`). The run's `AudioMosh-prod` artifact holds what a tag would attach, `latest.json` included.
3. Tag `main` and push the tag: `git tag vX.Y.Z` then `git push origin vX.Y.Z`. The tag must match the Cargo version.
4. Wait for the workflow. It fails if any updater file is unsigned, signed by another key, or signed for another version.
5. Open the draft release and check that it holds:
   - `AudioMosh_X.Y.Z_amd64.AppImage` and its `.sig`
   - `AudioMosh_X.Y.Z_x64-setup.exe` and its `.sig`
   - `AudioMosh_X.Y.Z_aarch64.dmg`
   - `AudioMosh_X.Y.Z_aarch64.app.tar.gz` and its `.sig`
   - `latest.json`, whose `version` is `X.Y.Z` and whose URLs point at `releases/download/vX.Y.Z/`
6. Smoke-test the draft's files by hand if the change is risky. The apps cannot see a draft.
7. Publish. Leave "Set as the latest release" on and "Set as a pre-release" off. Publishing is the moment friends get the update.
8. Confirm the live manifest: `curl -sL https://github.com/OneEyeTurner/AudioMosh/releases/latest/download/latest.json | jq .version`

A tag with a hyphen, such as `v0.3.0-rc.1`, makes a draft prerelease. Publishing it reaches nobody, because the apps read only the latest release.

## The dev channel

Every push to `main` runs `dev.yml`. It builds AudioMosh Dev version `X.Y.(Z+1)-dev.N`, where `X.Y.Z` is the Cargo version and `N` the run number. It moves the `dev` tag to that commit and replaces the files of the `dev` prerelease. Installed dev builds check every 30 minutes, download in the background, then offer the restart. To get a build right after it publishes, open Settings with the gear and choose **Check for updates**. A newer push cancels a dev build still in progress.

- **Opting in.** A friend installs AudioMosh Dev once from the `dev` prerelease on the Releases page (`https://github.com/OneEyeTurner/AudioMosh/releases/tag/dev`). It installs beside AudioMosh, with its own name, settings and identity, and updates itself from then on. To leave, uninstall it.
- **Rooms.** A dev build carries the protocol version (ALPN) that `main` has. Once `main` changes it, dev builds and releases cannot join each other's rooms, so testers stay on dev together until the next release.
- **Never latest.** The `dev` release is always a prerelease and never marked latest, so AudioMosh never sees it. `dev.yml` checks this after each publish. If it ever fails, open the newest `vX.Y.Z` release and set it as the latest.
- **Branches.** Running `dev.yml` on any other branch (`gh workflow run dev.yml --ref <branch> -f os=all`) builds, signs and verifies, and leaves the result as the `AudioMosh-dev` artifact. Only `main` moves the tag or touches the release.
- **A bad dev build.** Push the fix to `main`. The updater never downgrades, so a revert gets a new, higher dev version like any other push. Re-running an older run cannot replace a newer dev build: the publish refuses.
- **Versions.** Dev builds need a plain `X.Y.Z` in `Cargo.toml`. With a prerelease version there, such as `0.3.0-rc.1`, `dev.yml` stops at its prepare job until `main` is back on `X.Y.Z`.

## A bad release

Turn it back into a draft or mark it as a pre-release. `releases/latest` then serves the previous release, and apps that have not updated yet see nothing newer. Apps that already updated stay on the bad version, because the updater never downgrades. Fix forward with a higher version. An app that had already downloaded the bad version, and is waiting for the user to restart, can still install it.

## A lost or leaked key

See `ARCHITECTURE.md` (Updates, Key custody). In short: a lost key means friends reinstall by hand once. A leaked key means securing the GitHub account, generating a new key pair, and publishing an update signed with the old key that carries the new public key.
