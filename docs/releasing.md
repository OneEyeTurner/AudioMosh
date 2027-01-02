# Releasing AudioMosh

Installed apps update from the newest published release of this repo. Publishing a release ships it to every friend within 6 hours, so go through this list each time. `ARCHITECTURE.md` (Updates) explains the design.

There are two channels:

- **Stable**, the default, updates from published `vX.Y.Z` releases. You make each one by hand, as below.
- **Dev**, for testers who tick **Get dev builds (from main)** in Settings, About, Updates, updates from the rolling `dev` prerelease, which every push to `main` replaces on its own. See [The dev channel](#the-dev-channel).

Both are the one app, AudioMosh. Unticking the box offers "Go back to stable X.Y.Z", the newest release.

## Once: the signing key

Done for key ID `ED428D4D81E6C6E4`: the secrets exist and its public key is in `tauri.conf.json`. Repeat only to replace the key, and read "A lost or leaked key" first.

1. Generate the key pair on your own machine and choose a password:
   `npm --prefix app run tauri signer generate -- -w ~/.tauri/audiomosh.key`
2. Store the private key and its password as repo secrets, without pasting them anywhere else:
   `gh secret set TAURI_SIGNING_PRIVATE_KEY --repo OneEyeTurner/AudioMosh < ~/.tauri/audiomosh.key`
   `gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo OneEyeTurner/AudioMosh` (it prompts for the value)
3. Back up `~/.tauri/audiomosh.key` and the password offline, for example in a password manager and on a USB stick. If the key is lost, every friend has to reinstall by hand.
4. Put the contents of `~/.tauri/audiomosh.key.pub` in `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`, and merge that through a PR. The public key is not secret. Both channels use it.

The workflows refuse to build while the secret is missing or the public key is still the placeholder. Only the sign job of `bundle.yml` receives the key.

## Each release

1. Set the new version in `[workspace.package]` of the root `Cargo.toml`, and in `app/package.json` to match. The app reports the Cargo version. Run `cargo update -p mosh-core` in `web/listener` and in `web/player`, whose lockfiles name the version; the invite page's test fails until you do. Merge to `main`.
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

Every push to `main` runs `dev.yml`. It builds AudioMosh version `X.Y.(Z+1)-dev.N`, where `X.Y.Z` is the Cargo version and `N` the run number. It builds in two halves, so a macOS runner that never arrives holds nothing up: Linux and Windows, and the Mac build. When Linux and Windows are signed and verified, it moves the `dev` tag to that commit, uploads the new files and then `update.json` to the `dev` prerelease, and deletes the older files of the same platforms. AudioMosh on the dev channel checks `update.json` every 5 minutes, downloads a new build in the background and asks to restart. A dev build in progress on `main` finishes, and the newest push waiting behind it builds next.

- **The Mac build.** The publish takes the Mac build along when it is already signed, which is the usual case. Otherwise the Mac build joins the same version when it finishes (`publish-mac`). Each platform has a manifest of its own on the release, `update-windows-x86_64.json`, `update-linux-x86_64.json` and `update-darwin-aarch64.json`, and AudioMosh reads its own first. It moves when that platform's build is published and never waits on another. So when the Mac build fails, is cancelled or gets no runner, AudioMosh on a Mac reads the last Mac build's manifest: it is up to date, or it updates to that build. It sees no error, except that a check in the seconds while a manifest is being replaced can fail once, and the next check, 5 minutes later, passes. The last Mac build's files stay on the release, and the release notes say which build they are from. A Mac build that finishes after a later push has published still goes out, into the Mac's manifest alone. To bring a missing Mac build in by hand, re-run the failed jobs of the newest dev run.
- **`update.json`.** Dev builds from before the platforms had their own manifests read only `update.json`, so every publish still writes it, and AudioMosh falls back to it when its own manifest is missing. It has one version for every platform, and an app refuses a file signed for another version, so it names the Mac only when the Mac file is of its version. Without the Mac build it has no `darwin-aarch64` entry. Such an older Mac build then stays as it is: its check fails without a banner, and Settings, About, Updates says "The check failed: None of the fallback platforms … were found in the response `platforms` object." It updates when a Mac build joins `update.json`'s version, which the build of the newest push does when it finishes, and from then on it reads the Mac's own manifest. The dry run of all this is `.github/scripts/test-dev-publish.sh`.
- **A red dev run.** A run whose Mac build was cancelled shows as failed or cancelled even though Linux and Windows went out. Read the `publish` job: if it passed, testers on Linux and Windows have the build. A new dev version never goes out without both Windows and Linux.
- **Opting in.** A tester installs AudioMosh from the newest release and ticks Get dev builds. The help under the box says dev builds may not join rooms of friends on stable.
- **Going back.** Unticking the box checks the newest release at once, and the banner offers "Go back to stable X.Y.Z" with the usual restart. It installs a release older than the dev build only in this case, and never below the release the dev build grew from, so a replayed old manifest cannot roll anyone back. Everything a dev build writes loads in that release (`ARCHITECTURE.md`, Persisted files).
- **The move.** AudioMosh Dev, the separate app testers used before, is retired. Its builds from `0.3.1-dev.44` on show a notice to install AudioMosh and tick Get dev builds, say that settings and the identity key don't carry over, and no longer update. Older installs still read `dev/latest.json`, so that file and the `AudioMosh_Dev_` files stay on AudioMosh Dev's last build for good. `publish-dev.sh` never writes them, and refuses to publish until `latest.json` names a build from `0.3.1-dev.44` on (`FROZEN_MIN`). An AudioMosh build never installs over AudioMosh Dev (`ARCHITECTURE.md`, The move, says why per OS). A tester who has AudioMosh Dev can uninstall it once they move.
- **If the notice build is missing.** The PR that made dev builds AudioMosh had to merge after `latest.json` held `0.3.1-dev.44` or later. If it did not, every dev publish fails on `FROZEN_MIN`, and main can no longer build AudioMosh Dev. Revert that PR on `main`, let one dev run finish (no merges to `main` until it publishes), check `latest.json` with `gh api repos/OneEyeTurner/AudioMosh/releases/tags/dev`, then land the PR again.
- **Never re-run an old dev run.** A run from before that PR uses the old `publish-dev.sh`, which deletes every file but its own build's, `update.json` and AudioMosh's dev builds included. The dev channel then finds no manifest until the next push to `main`.
- **Rooms.** A dev build carries the protocol version (ALPN) that `main` has. Once `main` changes it, dev builds and releases cannot join each other's rooms, so testers stay on dev together until the next release.
- **Never latest.** The `dev` release is always a prerelease and never marked latest, so the stable channel never sees it. `dev.yml` checks this after each publish. If it ever fails, open the newest `vX.Y.Z` release and set it as the latest.
- **Branches.** Running `dev.yml` on any other branch (`gh workflow run dev.yml --ref <branch> -f os=all`) builds, signs and verifies, and leaves the result as two artifacts, `AudioMosh-dev-linux-windows` and `AudioMosh-dev-macos-latest`, each with its own `update.json`. Only `main` moves the tag or touches the release.
- **A bad dev build.** Push the fix to `main`. A dev build never goes to an older dev build, so a revert gets a new, higher dev version like any other push. A tester stuck on a bad build can untick the box to go back to stable. Re-running an older run cannot replace a newer dev build: the publish refuses.
- **Versions.** Dev builds need a plain `X.Y.Z` in `Cargo.toml`. With a prerelease version there, such as `0.3.0-rc.1`, `dev.yml` stops at its prepare job until `main` is back on `X.Y.Z`.

## Proof galleries

Every PR gets one comment from `github-actions[bot]` that shows what it ships, per journey of the verify skill, A to T: A hosts and shares, B joins, C queues a file, D shows what's playing, E an app's own volume does not reach friends, F the room presses Next, G the stage bars and visuals follow a beat, H a personal queue in Open mode then a free stage, I aliens talk, J the app offers the keys, K the macOS Discord reminder, L a friend's live share shows how far it has played, M the app hands the room to a `mosh` peer, N on-stage marks, O temperament and feelings, P a queue wins the vote in Elected mode then falls to the next vote, Q a friend on 0.4.0, R a Multi stage, S round robin turns follow the song, and T saucers. `.claude/skills/verify/SKILL.md` describes each. A journey that runs the app shows its screenshots and a GIF of the whole journey, and one that records a tone shows a spectrogram and waveform of the tone the other side recorded, with its frequency, RMS and purity. Journeys E and F run two `mosh` peers and no app, so they have no window: E shows a chart of the level a friend hears at each app volume, and a spectrogram, and F a timeline of the presses. A before and after table puts main's newest room screenshots, and E's chart, beside the PR's. Each new push edits the same comment. A PR into `main` that changes only `docs/design/` gets none ([When CI waits for a runner](#when-ci-waits-for-a-runner)). A push with `[skip ci]` makes no run, and the run of the commit before it publishes nothing because the PR has moved on, so the comment waits for the next push that runs CI. The `proof` job in `ci.yml` makes it after `build app` and is not a required check, so a red proof never blocks a merge; read its checks before merging. As soon as the journeys end, the comment shows their result and each journey's pass or fail; the images replace that note once they are scanned and published, about ten minutes later. If the note stays, the run says which step failed, and its `proof` artifact holds the gallery. `.claude/skills/verify/SKILL.md` (In CI) explains the run and the security checks.

- **Where the files live.** On the orphan branch `proof`: `pr-<N>/<short sha>/` for a PR, `main/<short sha>/` for a push to `main`, and `main/LATEST` names main's newest. The comment embeds them through `raw.githubusercontent.com`. Each folder holds `proof.json`, a manifest of about 2.5 KB with the PR, commit, each journey's result and numbers, and every file with a caption. Read that instead of the images.
- **Why a branch.** `gh pr comment --attach` would let GitHub host the files, but it refuses the job's `GITHUB_TOKEN` ("attaching files requires write access to the repository", even with `contents: write`), and the repo uses no personal token.
- **Size limits.** Each publish replaces the branch with one parentless commit, so it has no history to grow. It keeps the newest gallery of each open PR, the last 3 of `main`, the one `main/LATEST` names and every `main` gallery an open PR shows as its before. Of every other gallery, an open PR's older ones and a closed PR's, it keeps only the images a PR body links, at most 24 files and 16 MB per body (`.github/scripts/proof-keep.cjs`). So the images pasted into a PR's `## Show and tell` outlive later pushes and the merge, and the comments of a closed PR lose the rest. Every open PR's body counts, a fork's too. For 48 hours after a PR closes, its body is read at each publish, and it also keeps the files its `show` block names in its newest gallery and in the `main` gallery that one compares against, within the same caps. So a PR that merged before its gallery published, or before its author pasted the images, keeps the shots it declared until then. After that its body is read once, into `pr-<N>/KEPT`. While any body cannot be read, the publish prunes nothing. Those kept files grow the branch with each merged PR. A publish does not pay for that: it fetches the branch's trees and the few small files the pruning reads, about 130 KiB, and no image (`stubs` in `proof.sh`), so two publishers that race cost each other seconds. GitHub caches images it has shown for a while. Each GIF is at most 5 MB (`GIF_MAX` in `ci.sh`), and the number of GIFs grows with the journeys: main's gallery at b748cb3 holds 160 files and 99.6 MB, 54.4 MB of it in 20 GIFs. A normal `git clone` fetches the branch too; `git clone --single-branch` skips it.
- **Show and tell.** Each PR declares in its body the gallery files that show its change, and the `show-and-tell` check fails a PR that changes app or engine code without one. `.claude/skills/verify/SKILL.md` (Show and tell) has the format and how to paste the images.
- **Forks.** A PR from a fork runs the journeys but publishes nothing. Its gallery is the run's `proof` artifact.
- **Never commit to `proof`.** The next publish replaces it.

## When CI waits for a runner

The account runs at most 20 hosted jobs at once, the limit of its GitHub plan. A push to a PR starts 9 jobs, or 10 when it tests macOS. When several PRs push within minutes of each other, more than 20 jobs are due, and the rest wait for a runner. On 2026-12-09, with 13 PRs open, the required jobs of a push finished a median 20.6 minutes after it. In the hours when nothing waited, they finished after 8.4 minutes.

The wait is longest on `ubuntu-latest`. GitHub starts a job on a runner label with few waiting jobs before a job on a label with many, and 7 of the 10 jobs ask for `ubuntu-latest`. Giving a job another label changes the order of the queue, not its length. Only fewer jobs or a higher limit shortens it.

Of the 20, at most 5 may be macOS jobs ([GitHub's limits](https://docs.github.com/en/actions/reference/limits), Free plan). On 2026-12-29 six sessions pushed PRs, each push ran `rust (macos-latest)`, and the Mac build of two dev runs on `main` (52451278247, 52461581029) waited 15 minutes without a runner and was cancelled. GitHub documents no such 15-minute limit for a hosted runner, so that number is what those runs show and may change.

So a PR runs `rust (macos-latest)` only when it asks:

- it has the `mac` label when the push arrives (`gh api -X POST repos/OneEyeTurner/AudioMosh/issues/<PR>/labels -f 'labels[]=mac'`), or
- its diff changes a file with macOS-only code: a `.rs` or `.toml` file that holds `target_os = "macos"` on the base branch or in the PR, or a path with `macos`, `apple`, `darwin` or `osa` as a word, or a `.plist` (`touchesMac` in `.github/scripts/changes.cjs`, the base branch's copy).

Adding the label starts no run. It counts from the next push. For the commit that is already there, run `gh workflow run ci.yml --ref <branch> -f os=macos-latest`. A PR into another PR's branch has no `changes` job, so only the label asks for macOS there. Ask when a change can break macOS from a file the rule cannot see, such as a shared type that macOS code uses.

A push to `main` and a manual run test every OS. So a macOS break now shows on `main`, in the `ci` run of the merged commit, and in the Mac half of that push's dev build. GitHub mails the failed run to whoever merged the PR, and the commit gets a red mark on `main`. `rust (macos-latest)` was never a required check, so nothing about merging changes: the required checks are `rust (ubuntu-latest)`, `rust (windows-latest)`, `build app (ubuntu-latest)` and `pr-title`, and every PR still reports them. A release is the backstop: `release.yml` needs all three platforms to build.

`ci.yml` also runs fewer jobs where it can. Its `changes` job runs for a PR into `main` and lists the files that the PR changes. When every file is under `docs/design/`, the `rust`, `last stable reads our files`, `build app` and `proof gallery` jobs do not run. `build app` reports as skipped, which a required check accepts, and the `rust-skipped` job reports the three `rust` checks. `.github/scripts/changes.cjs` holds the rule, and the job runs the base branch's copy of it, so a PR's edit to the rule cannot skip its own jobs: a PR that edits the rule runs every job, and its edit decides from the next PR on. A PR runs its own `ci.yml`, though, so an edit to `ci.yml` can still skip its jobs, and review must catch that. The rule is safe only while no build and no test reads a file under `docs/design/`.

A PR into another PR's branch runs every job. It keeps its checks when its base later changes to `main`, so a skip judged against the other PR's branch would let that branch's code into `main` untested.

## The nightly gate fuzz

The invite gate's two property tests (`crates/mosh-core/src/invite/tests.rs`) run on one fixed seed, so every run of a commit tries the same cases and a rare find cannot fail a PR that did not cause it. For a random run, set `PROPTEST_RNG_SEED` to any number, and `PROPTEST_CASES` for more cases: `PROPTEST_RNG_SEED=$RANDOM PROPTEST_CASES=20000 cargo test -p mosh-core --lib invite::tests`. A failing run prints both values, and the same two values replay it.

`.github/workflows/gate-fuzz.yml` runs both tests each night on a new random seed, 2 million cases each. When one fails, it comments on the open issue "Nightly gate fuzz found a failing case", or opens it, with the seed, the smallest failing input and the command that replays it. It is not a check on any PR. To run it by hand, with a seed and a case count if you want: `gh workflow run gate-fuzz.yml -f seed=42 -f cases=100000`.

## A bad release

Turn it back into a draft or mark it as a pre-release. `releases/latest` then serves the previous release, and apps that have not updated yet see nothing newer. Apps that already updated stay on the bad version, because the updater never downgrades. Fix forward with a higher version. An app that had already downloaded the bad version, and is waiting for the user to restart, can still install it.

## A lost or leaked key

See `ARCHITECTURE.md` (Updates, Key custody). In short: a lost key means friends reinstall by hand once. A leaked key means securing the GitHub account, generating a new key pair, and publishing an update signed with the old key that carries the new public key.
