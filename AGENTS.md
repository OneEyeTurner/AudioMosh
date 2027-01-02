# AudioMosh agent guide

AudioMosh shares live computer audio between friends in a peer-to-peer room. Read `ARCHITECTURE.md` before you change code. It names the types, the wire format and the security rules. `docs/plan.md` lists the PRs in landing order.

## Layout

- `crates/mosh-core`: pure logic. No I/O, no async, no clocks, no threads. Time is a `now_ms: u64` argument.
- `crates/mosh-engine`: networking (iroh), codec, capture, playback.
- `crates/mosh-cli`: headless `mosh` binary. Use it to verify audio and networking without the UI.
- `app/`: Tauri 2 + Svelte 5 app. `app/src-tauri` calls `mosh-engine`.

## Commands

Run all three before you open a PR. CI runs the same.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The app, once it exists:

```bash
npm --prefix app install
npm --prefix app run tauri dev
```

Storybook shows the screens and components with no Rust side. `README.md` says how to add a story. CI builds it, so a change to a view type or a Tauri call can break a story or its mock.

```bash
npm --prefix app run storybook          # http://localhost:6006
npm --prefix app run build-storybook
node app/stories/smoke.mjs              # after a build: every story in Chromium, needs Playwright
```

## Rules

- Keep `mosh-core` pure. If a rule needs the time, take `now_ms`. If it needs randomness, take the random value as an argument.
- The audio output and capture callbacks never lock, allocate or block. Move data through SPSC rings.
- Persisted formats only add fields: the last stable release must read every file a newer build writes. Never rename or move a file, rename, remove or retype a field, add a variant to an enum it reads, raise a limit or widen a range it enforces, or raise a version it checks. The `avatar` object refuses unknown keys, so a new part of the alien needs a field of its own. A changed file fails its fixture test; write it again with `MOSH_WRITE_FIXTURES=1`, then `downgrade/check.sh` must pass. The check cannot see a new variant or a raised limit (ARCHITECTURE.md, Persisted files).
- Parse everything a peer sends at the boundary, with the limits in `ARCHITECTURE.md`. Trust internal types after that.
- The host never trusts the `member` byte of a datagram. It stamps the sender's real index from the connection.
- Never log a room secret or a full ticket.
- Never accept a file path from a peer.
- AudioMosh never captures its own playback.
- Live audio tests play sound only into a null sink, and only when no other app captures every output stream. Discord's screen share with audio creates `discord_capture` nodes that link to each new stream, null-sink players included. The live-test rigs in `mosh-audio` refuse to run while such nodes exist.
- `control::linux::live` presses Next on the tester's own player and starts no sound: it refuses while a Discord share with audio is live, and unless that player already plays. The tester starts the player on a list, then runs `MOSH_TEST_PLAYER=spotify cargo test -p mosh-audio --lib control::linux::live -- --ignored --nocapture`.
- Windows has no null sink, and nothing on Windows can see a screen share. There the live tests play to the default output, and only with `MOSH_TEST_TONE=1`. The tester first checks that no screen share with audio is live, then runs them in PowerShell: `$env:MOSH_TEST_TONE=1; cargo test -p mosh-audio --lib capture::windows::tests::live -- --ignored --test-threads=1 --nocapture`.
- macOS has no null sink, and nothing on macOS can see a screen share. There the live test plays a 440 Hz tone to the default output, and only with `MOSH_TEST_TONE=1`. The tester first stops any screen share with audio, then runs it in a terminal: `MOSH_TEST_TONE=1 cargo test -p mosh-audio --lib capture::macos::live -- --ignored --nocapture`. The same rules hold for the silencing test's tone: `MOSH_TEST_TONE=1 cargo test -p mosh-audio --lib capture::macos::probe::live -- --ignored --test-threads=1 --nocapture`. CI plays that tone only on a GitHub-hosted Mac, a VM nobody uses or hears, in the last step of the macOS job.
- When a change departs from `ARCHITECTURE.md`, update that file in the same PR.

## Platforms

Linux is tested on the development machine. The owner tests macOS. Windows is built in CI and tested by friends. CI tests a PR on Linux and Windows. It tests macOS on each push to `main`, and on a PR only with the `mac` label or a diff that changes a file with macOS-only code (a Rust or Cargo file that holds `target_os = "macos"`, or a macOS path), because the account gets 5 macOS runners. Any other macOS break shows on `main` after the merge: when you change something macOS code depends on from another file, add the label before you push. Code for one OS lives behind `cfg(target_os = ...)` in its own module.

## Workflow

- Work on a branch, one change per PR. The PR title becomes the squash commit on main as written: `type(scope): subject`, at most 60 characters in all. The type names the kind of work: `feat` (something new a user can do or see), `fix` (a bug a user hits), `perf`, `refactor` (no change in behavior), `test`, `ci`, `docs`, `build`, or `chore` (releases, dependencies, anything else). The subject says plainly what changes, in the imperative. It starts lowercase unless its first word is a proper noun, and has no period, no PR or issue number, and no vague word such as misc, updates, tweaks, follow-up, address review or WIP. The `pr-title` check enforces this. `node .github/scripts/pr-title.cjs lint "<title>"` checks a title before you open the PR.
- PR body headings, in order, empty ones dropped: `## Why`, `## Show and tell`, `## Plan`, `## What changed`, `## Scope`, `## Tradeoffs`, `## Blast Radius`, `## Verification`. 40 lines at most, besides the `show` block and the images, diagrams and log lines that show the change. `.github/pull_request_template.md` holds them.
- `## Show and tell` is the PR's own demo, like one section of a release page. In two or three sentences it says what is new for the user and why. Then it shows the change. Use the exact screen, or, for behavior with no screen, a measured chart with its number in the caption. Put main's shot beside the PR's as a before and after, and caption every image. A fenced `show` block lists the gallery files it shows (`b-bars: <caption>`), a `mermaid:` diagram, or `none: <reason>` for a change nobody sees or hears. The `show-and-tell` check fails a PR that changes code under `app/src`, `app/src-tauri/src` or `crates/*/src` without one. Once the proof gallery publishes, paste its images under the block. The verify skill (Show and tell) says how.
- Commits use the repo-local git identity. Never commit with a work email.
- To test a PR on macOS, add the `mac` label (`gh api -X POST repos/OneEyeTurner/AudioMosh/issues/<PR>/labels -f 'labels[]=mac'`); it counts from the next push. For the current commit, run `gh workflow run ci.yml --ref <branch> -f os=macos-latest`. Ask only when the change can break macOS: each run takes one of 5 runners that `main`'s dev build also needs. When `rust (macos-latest)` fails on `main` after your merge, fix it forward in a new PR with the label (`docs/releasing.md`, When CI waits for a runner).
- Many sessions work on this repo at once. Run the `inflight` skill (`node .claude/skills/inflight/scripts/inflight.cjs`) at the start of a task, before you ask for review, and before you merge. It prints the open PRs, the ones that change your files, notes for you, the claims, the next free ALPN number and a merge order.
- Open a draft PR early. Its `## Plan` lists the files you expect to touch, so other sessions see an overlap before either of you writes the code. This rule wins over any skill that says to open PRs ready for review.
- Claim a contested resource on the pinned "In-flight work" issue before you change it: a shared file region such as the stage rules in `crates/mosh-core/src/room.rs`, or the next ALPN number (`claim: audiomosh/10 until #123`). Release it (`release: audiomosh/10`) when your PR merges or drops it. When the report shows a claim CLASH, the PRs it names settle who keeps the resource on the issue. For an ALPN number, the other PR claims another number and posts no release for the old one. For any other resource, it posts `release:` and the keeper claims again. The issue's body lists the formats.
- When the report shows an overlap, comment on the other PR with what you change and why, starting with `from #<your PR>:`. Rebase onto whichever PR lands first. The report's ADVICE line says whether to rebase now or wait for a named PR: follow it, so you rebase and run CI once.
- Stack a PR when it builds on another session's open PR or changes the same code. A shared doc such as `ARCHITECTURE.md` alone is no reason to stack. Put your branch on that PR's head and open yours with that PR's branch as its base, instead of waiting or conflicting later. Never stack on your own PR: a session can push only its own branch, so a second PR would need a second branch. Your next piece waits until your open PR merges. Then restart the branch you can push from main (`git fetch origin main`, `git checkout -B <that branch> origin/main`), move any new commits onto it, and open the next PR. The inflight report shows each stack, and says when to stack and on which PR. Each PR in a stack is one kind of work, because each squashes onto main as one commit under its own title: never mix a fix and a feature.
- Enable auto-merge only on a PR whose base is main. Never merge a stacked PR into its parent's branch. Never pass `--delete-branch` to `gh pr merge`, and never delete a merged branch yourself: GitHub's own deletion retargets the children to main, but a client-side delete closes them, and a closed PR cannot be retargeted (this happened to #4 on 2026-12-05). After the parent merges, run the `git rebase --onto origin/main <parent's last head sha> <branch>` command the inflight report prints, push with `--force-with-lease`, check that the base is main, then enable auto-merge. If your parent rebases while you are stacked on it, rebase onto its new head at once (`git rebase --onto origin/<parent branch> <parent's old head> <branch>`): a child that carries none of the merged parent's commits is invisible to the report.
- Development follows pstack (`/poteto-mode`). Verification uses the project skill in `.claude/skills/verify/` once it exists.
