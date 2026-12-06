# Releasing AudioMosh

Installed apps update from the newest published release of this repo. Publishing a release ships it to every friend within 6 hours, so go through this list each time. `ARCHITECTURE.md` (Updates) explains the design.

## Once: the signing key

1. Generate the key pair on your own machine and choose a password:
   `npm --prefix app run tauri signer generate -- -w ~/.tauri/audiomosh.key`
2. Store the private key and its password as repo secrets, without pasting them anywhere else:
   `gh secret set TAURI_SIGNING_PRIVATE_KEY --repo OneEyeTurner/AudioMosh < ~/.tauri/audiomosh.key`
   `gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo OneEyeTurner/AudioMosh` (it prompts for the value)
3. Back up `~/.tauri/audiomosh.key` and the password offline, for example in a password manager and on a USB stick. If the key is lost, every friend has to reinstall by hand.
4. Put the contents of `~/.tauri/audiomosh.key.pub` in `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`, and merge that through a PR. The public key is not secret.

The release workflow refuses to build while the secret is missing or the public key is still the placeholder.

## Each release

1. Set the new version in `[workspace.package]` of the root `Cargo.toml`, and in `app/package.json` to match. The app reports the Cargo version. Merge to `main`.
2. Optional dry run: run the release workflow on `main` with `os=all` (`gh workflow run release.yml --ref main -f os=all`). The run's `latest-json` artifact shows the manifest it would publish.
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

## A bad release

Turn it back into a draft or mark it as a pre-release. `releases/latest` then serves the previous release, and apps that have not updated yet see nothing newer. Apps that already updated stay on the bad version, because the updater never downgrades. Fix forward with a higher version.

## A lost or leaked key

See `ARCHITECTURE.md` (Updates, Key custody). In short: a lost key means friends reinstall by hand once. A leaked key means securing the GitHub account, generating a new key pair, and publishing an update signed with the old key that carries the new public key.
