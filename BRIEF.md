# Discord friends: briefing for the build sessions

This branch is never merged. It holds the shared briefing only.

## Shared context (the same for every session in this effort)

AudioMosh is adding "Sign in with Discord", friends who walk into rooms, and friends shown in the lobby. The owner settled the design on 2026-12-27. Read these before you plan:

- AGENTS.md and the parts of ARCHITECTURE.md your work touches (the file is very large: grep for sections, do not read it whole).
- The design: `docs/design/discord-friends.md`. If it is not on main yet, read it with `git fetch origin claude/discord-friends-design && git show FETCH_HEAD:docs/design/discord-friends.md`. Its "Implementation plan", "Decided by the owner" and "Open risks" sections bind you.
- The screens the owner approved are Storybook mocks under `app/stories/mocks/discord/` on branch `claude/discord-friends-mock` (draft PR #277). They are mocks: build real components in `app/src`, and match their look and copy. Storybook is on main (`npm --prefix app run storybook`); add or update stories for real components you add.
- Already on main: the pass format and verifier in `crates/mosh-core/src/pass.rs`, the pass service in `services/api/` (not deployed), and acceptance of `audiomosh.party` invite links.

Facts proven by hand on 2026-12-27, with the owner's account only:
- Discord application id 1579251998383939636, a public client (no secret). Scopes `identify relationships.read` show a two-line consent screen.
- `GET https://discord.com/api/v10/users/@me` returns id, username, global_name, avatar. `GET /oauth2/@me` returns application.id, scopes, user.id. `GET /users/@me/relationships` returns one entry per friend (type 1) with id, nickname, since and a user object; it carries no online status. Tokens last 7 days.
- These were tested with the device-code flow. The browser PKCE flow with a loopback redirect (`http://127.0.0.1/callback`, registered in the Developer Portal) has not been run.

Eight sessions are working on this at once, one per step of the plan, plus one for the domain. Run the inflight skill first (`node .claude/skills/inflight/scripts/inflight.cjs`) and again before review and before merge. Open a draft PR early whose `## Plan` lists the files you expect to touch. When your step builds on another session's step, stack on that session's open PR as AGENTS.md describes; if its PR is not open yet, start with the parts that do not depend on it, check inflight again, and stack when it appears. Claim contested resources (an ALPN number, the stage rules) on the pinned issue before you use them.

Working rules: follow pstack (`/poteto-mode`) as AGENTS.md says. Prove the change with the checks in AGENTS.md and the verify skill where it applies, and say plainly in the PR what was run and what was not. Never log a Discord token, a pass, a Discord id, a room secret or a full ticket. Never commit a secret. Do not deploy anything or change anything on Cloudflare or Discord unless your task below says so. The owner cannot test Linux by hand (they have a Mac); the Linux dev checks are yours.

Landing: when your PR is green, based on main, and has had an independent review (a review subagent, findings fixed), mark it ready and enable auto-merge. The macOS rust job sometimes hits its 30-minute limit on a hanging engine test; re-run failed jobs once or twice before treating it as yours. If you need a decision that is the owner's to make, stop and ask the owner in your own session with the options and your recommendation; do not guess on anything hard to undo. The coordinating session is session_01QfE8MAiHH3fE23V8JHiQpP; send it a short note with send_message when your PR opens, when it merges, and if you are blocked.
