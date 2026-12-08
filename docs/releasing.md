# Releasing AudioMosh

Installed apps update from the newest published release of this repo. Publishing a release ships it to every friend within 6 hours, so go through this list each time. `ARCHITECTURE.md` (Updates) explains the design.

There are two channels:

- **AudioMosh** updates from published `vX.Y.Z` releases. You make each one by hand, as below.
- **AudioMosh Dev** came from the rolling `dev` prerelease, which every push to `main` replaces on its own. Its builds from the move on no longer update. See [The dev channel](#the-dev-channel).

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
9. Put the new tag in `downgrade/LAST_STABLE` and merge that through a PR. From then on, CI loads the files each build writes with that release's code (ARCHITECTURE.md, Persisted files). In the same PR: if the release renamed a loader or changed its arguments, fix `downgrade/last-stable/`. For each file the release reads that has no fixture yet: give the file one constant for its name, used by its path; add a fixture test beside its writer that hands the real writer's bytes to `files::downgrade_fixture` (app) or `downgrade::fixture` (engine) under that name; create `downgrade/fixtures/<name>` empty and fill it with `MOSH_WRITE_FIXTURES=1 cargo test` and that test; add its module in `downgrade/last-stable/`; and add its line to `loaders` in `downgrade/check.sh`. Then run `downgrade/check.sh`.

A tag with a hyphen, such as `v0.3.0-rc.1`, makes a draft prerelease. Publishing it reaches nobody, because the apps read only the latest release.

## The dev channel

Every push to `main` runs `dev.yml`. It builds AudioMosh Dev version `X.Y.(Z+1)-dev.N`, where `X.Y.Z` is the Cargo version and `N` the run number. It moves the `dev` tag to that commit and replaces the files of the `dev` prerelease. AudioMosh Dev installs from before the move check every 5 minutes, take the next build, and stop there: builds from the move on never update. A newer push cancels a dev build still in progress.

- **Opting in.** AudioMosh Dev takes no new testers: its builds no longer update (see The move). A new tester installs AudioMosh and waits for Get dev builds in Settings, Updates. A tester who has AudioMosh Dev can uninstall it once they move.
- **The move.** AudioMosh Dev is becoming a setting in AudioMosh. Its last builds no longer update, and tell testers once to install AudioMosh and turn on Get dev builds. Installs from before the move that have not updated yet still read `dev/latest.json`, so that file only ever names AudioMosh Dev builds (`dev.audiomosh.dev`). AudioMosh's own dev builds will use another manifest on the same release, so an AudioMosh build never installs over AudioMosh Dev.
- **Rooms.** A dev build carries the protocol version (ALPN) that `main` has. Once `main` changes it, dev builds and releases cannot join each other's rooms, so testers stay on dev together until the next release.
- **Never latest.** The `dev` release is always a prerelease and never marked latest, so AudioMosh never sees it. `dev.yml` checks this after each publish. If it ever fails, open the newest `vX.Y.Z` release and set it as the latest.
- **Branches.** Running `dev.yml` on any other branch (`gh workflow run dev.yml --ref <branch> -f os=all`) builds, signs and verifies, and leaves the result as the `AudioMosh-dev` artifact. Only `main` moves the tag or touches the release.
- **A bad dev build.** Push the fix to `main`. The updater never downgrades, so a revert gets a new, higher dev version like any other push. Until Get dev builds ships, a fix reaches only AudioMosh Dev installs from before the move that have not updated yet. Re-running an older run cannot replace a newer dev build: the publish refuses.
- **Versions.** Dev builds need a plain `X.Y.Z` in `Cargo.toml`. With a prerelease version there, such as `0.3.0-rc.1`, `dev.yml` stops at its prepare job until `main` is back on `X.Y.Z`.

## Proof galleries

Every PR gets one comment from `github-actions[bot]` that shows what it ships: per journey of the verify skill (A hosts and shares, B joins, C queues, D shows what's playing), the lobby and room screenshots, a GIF of the whole journey, and a spectrogram and waveform of the tone the other side recorded, with its frequency, RMS and purity. Journey E, an app's own volume, has no window: it shows a chart of the level a friend hears at each app volume, and a spectrogram. A before and after table puts main's newest room screenshots, and E's chart, beside the PR's. Each new push edits the same comment. A push with `[skip ci]` makes no run, and the run of the commit before it publishes nothing because the PR has moved on, so the comment waits for the next push that runs CI. The `proof` job in `ci.yml` makes it after `build app` and is not a required check, so a red proof never blocks a merge; read its checks before merging. `.claude/skills/verify/SKILL.md` (In CI) explains the run and the security checks.

- **Where the files live.** On the orphan branch `proof`: `pr-<N>/<short sha>/` for a PR, `main/<short sha>/` for a push to `main`, and `main/LATEST` names main's newest. The comment embeds them through `raw.githubusercontent.com`. Each folder holds `proof.json`, a manifest of about 2.5 KB with the PR, commit, each journey's result and numbers, and every file with a caption. Read that instead of the images.
- **Why a branch.** `gh pr comment --attach` would let GitHub host the files, but it refuses the job's `GITHUB_TOKEN` ("attaching files requires write access to the repository", even with `contents: write`), and the repo uses no personal token.
- **Size limits.** Each publish replaces the branch with one parentless commit, so it has no history to grow. It keeps the newest gallery of each open PR, the last 3 of `main`, the one `main/LATEST` names and every `main` gallery an open PR shows as its before. Of every other gallery, an open PR's older ones and a closed PR's, it keeps only the images a PR body links, at most 24 files and 16 MB per body (`.github/scripts/proof-keep.cjs`). So the images pasted into a PR's `## Show and tell` outlive later pushes and the merge, and the comments of a closed PR lose the rest. Every open PR's body counts, a fork's too. A closed PR's body is read once, into `pr-<N>/KEPT`. While any body cannot be read, the publish prunes nothing. Those kept files grow the branch with each merged PR; the script's `shortcut:` note says when to move them. GitHub caches images it has shown for a while. A gallery is at most about 21 MB (four GIFs of up to 5 MB). A normal `git clone` fetches the branch too; `git clone --single-branch` skips it.
- **Show and tell.** Each PR declares in its body the gallery files that show its change, and the `show-and-tell` check fails a PR that changes app or engine code without one. `.claude/skills/verify/SKILL.md` (Show and tell) has the format and how to paste the images.
- **Forks.** A PR from a fork runs the journeys but publishes nothing. Its gallery is the run's `proof` artifact.
- **Never commit to `proof`.** The next publish replaces it.

## A bad release

Turn it back into a draft or mark it as a pre-release. `releases/latest` then serves the previous release, and apps that have not updated yet see nothing newer. Apps that already updated stay on the bad version, because the updater never downgrades. Fix forward with a higher version. An app that had already downloaded the bad version, and is waiting for the user to restart, can still install it.

## A lost or leaked key

See `ARCHITECTURE.md` (Updates, Key custody). In short: a lost key means friends reinstall by hand once. A leaked key means securing the GitHub account, generating a new key pair, and publishing an update signed with the old key that carries the new public key.
