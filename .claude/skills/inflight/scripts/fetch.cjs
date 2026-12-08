// fetch.cjs: the I/O layer of inflight. `gh api` and `git` through execFile with an args array,
// never a shell. It returns Raw, plain JSON that parseBoard (inflight.cjs) validates.
"use strict";

const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFile } = require("node:child_process");

const MAX_PAGES = 30;
const CONCURRENCY = 8;
const MAX_PRS = 300;
const RECENT_MS = 3 * 864e5;
const TRUSTED = new Set(["OWNER", "MEMBER", "COLLABORATOR"]);
const REPO_RE = /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/;
const ISSUE_TITLE = "In-flight work";
const WIRE = "crates/mosh-core/src/wire.rs";
const ALPN_ADD = /\bALPN\b.*\bb?"audiomosh\/(\d{1,6})"/;
const SHA = /^[0-9a-f]{40}$/i;

// Counts the `gh` calls, so the CI job's REST cost can be read off.
const stats = { gh: 0 };

const oneLine = (s, max) => String(s).replace(/[^\x20-\x7e]/g, " ").replace(/ {2,}/g, " ").trim().slice(0, max);

function run(cmd, args, { timeout = 60000, cwd } = {}) {
  if (cmd === "gh") stats.gh++;
  return new Promise((resolve, reject) => {
    execFile(cmd, args, { maxBuffer: 256 << 20, timeout, encoding: "utf8", cwd }, (err, stdout, stderr) => {
      if (err) reject(new Error(`${cmd} ${args[0] === "api" ? "api" : args[0]} failed: ${oneLine(String(stderr || err.message).split("\n")[0], 200)}`));
      else resolve(stdout);
    });
  });
}

const ghJson = async (apiPath) => JSON.parse(await run("gh", ["api", apiPath]));
const git = async (args, cwd) => (await run("git", args, { cwd })).trim();

// Every page of a list endpoint, until an empty or short page, or the page cap.
async function ghPages(apiPath, key) {
  const out = [];
  for (let page = 1; page <= MAX_PAGES; page++) {
    const url = `${apiPath}${apiPath.includes("?") ? "&" : "?"}per_page=100&page=${page}`;
    let data = await ghJson(url);
    if (key) data = data && data[key];
    if (!Array.isArray(data) || !data.length) break;
    out.push(...data);
    if (data.length < 100) break;
  }
  return out;
}

async function pool(items, n, fn) {
  const out = new Array(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const k = next++;
      out[k] = await fn(items[k], k);
    }
  };
  await Promise.all(Array.from({ length: Math.min(n, items.length) }, worker));
  return out;
}

function repoFromRemote(url) {
  const m = /^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+?)(?:\.git)?\/?$/.exec(String(url).trim());
  return m ? `${m[1]}/${m[2]}` : null;
}

async function resolveRepo() {
  const env = process.env.INFLIGHT_REPO;
  if (env) {
    if (!REPO_RE.test(env)) throw new Error("INFLIGHT_REPO must be owner/name");
    return env;
  }
  const repo = repoFromRemote(await run("git", ["remote", "get-url", "origin"]));
  if (!repo) throw new Error("cannot read owner/name from the origin remote; set INFLIGHT_REPO");
  return repo;
}

// The highest ALPN number a patch adds, from added lines like `pub const ALPN: &[u8] = b"audiomosh/10";`.
function alpnFromPatch(text) {
  let best = null;
  if (typeof text !== "string") return best;
  for (const l of text.slice(0, 4 << 20).split("\n")) {
    if (l[0] !== "+" || l.startsWith("+++")) continue;
    const m = ALPN_ADD.exec(l);
    if (m) best = Math.max(best || 0, Number(m[1]));
  }
  return best;
}

// Only the diff lines that can carry an ALPN: a slim patch keeps the saved Raw small.
const slimPatch = (patch) =>
  typeof patch === "string" ? patch.split("\n").filter((l) => l[0] === "+" && l.includes("audiomosh/")).join("\n") : undefined;

const pickPull = (p) => ({
  number: p.number, title: p.title, draft: p.draft, updated_at: p.updated_at, body: p.body, auto_merge: p.auto_merge ? true : null, base: { ref: p.base && p.base.ref },
  head: { ref: p.head && p.head.ref, sha: p.head && p.head.sha, repo: { full_name: p.head && p.head.repo ? p.head.repo.full_name : null } },
});
const pickComment = (c) => ({ id: c.id, created_at: c.created_at, author_association: c.author_association, user: { type: c.user && c.user.type, login: c.user && c.user.login }, body: c.body });

async function fetchMain(repo, warnings) {
  const main = { sha: "", wire: "" };
  try {
    main.sha = (await ghJson(`repos/${repo}/branches/main`)).commit.sha;
  } catch (e) {
    warnings.push("could not read main's sha");
  }
  try {
    main.wire = await run("gh", ["api", "-H", "Accept: application/vnd.github.raw", `repos/${repo}/contents/${WIRE}?ref=main`]);
  } catch (e) {
    warnings.push("could not read main's wire.rs");
  }
  return main;
}

async function fetchPulls(repo, perPr) {
  const list = await ghPages(`repos/${repo}/pulls?state=open`);
  return pool(list.slice(0, MAX_PRS), CONCURRENCY, async (p) => {
    const files = (await ghPages(`repos/${repo}/pulls/${p.number}/files`)).map((f) => ({ filename: f.filename, patch: /\.rs$/.test(String(f.filename)) ? slimPatch(f.patch) : undefined }));
    const pr = { ...pickPull(p), files };
    if (perPr) await perPr(pr);
    return pr;
  });
}

// PRs closed in the last 3 days: one page, newest first. Merged ones feed orphans (with every commit
// they held, since a child may carry an older one), closed ones recovery.
async function fetchClosed(repo, nowMs) {
  const page = await ghJson(`repos/${repo}/pulls?state=closed&sort=updated&direction=desc&per_page=50`);
  const recent = (Array.isArray(page) ? page : []).filter((p) => p && Date.parse(p.closed_at) > nowMs - RECENT_MS);
  const head = (p) => ({ ref: p.head && p.head.ref, sha: p.head && p.head.sha, repo: { full_name: p.head && p.head.repo ? p.head.repo.full_name : null } });
  const merged = await pool(recent.filter((p) => p.merged_at).slice(0, 20), CONCURRENCY, async (p) => {
    let commits = [];
    try {
      commits = (await ghPages(`repos/${repo}/pulls/${p.number}/commits`)).map((c) => c.sha);
    } catch (e) {
      commits = [];
    }
    return { number: p.number, head: head(p), merged_at: p.merged_at, commits };
  });
  return {
    merged,
    closed: recent.filter((p) => !p.merged_at).map((p) => ({ number: p.number, base: { ref: p.base && p.base.ref }, head: head(p), closed_at: p.closed_at })),
  };
}

// The open non-fork PR (not mine) whose head is an ancestor of HEAD: the PR this branch is stacked
// on, once its owner rebased onto it. A sha this clone lacks counts as no. Several: the newest one.
async function findParent(pulls, me, o) {
  const cands = pulls.filter((p) => p.number !== o.prNumber && p.head.ref !== me.branch && p.head.repo.full_name === o.repo && SHA.test(String(p.head.sha)));
  const hits = (
    await pool(cands, CONCURRENCY, async (p) => {
      try {
        await git(["merge-base", "--is-ancestor", p.head.sha, "HEAD"], o.cwd);
        return { p, depth: Number(await git(["rev-list", "--count", p.head.sha], o.cwd)) || 0 };
      } catch (e) {
        return null;
      }
    })
  ).filter(Boolean);
  hits.sort((a, b) => b.depth - a.depth || b.p.number - a.p.number);
  return hits[0] ? hits[0].p : null;
}

// This checkout, as the report sees it: branch, files and ALPN against the base (the parent PR's head
// when the branch is stacked, else the merge-base with origin/main).
async function localMe(pulls, warnings, o = {}) {
  const me = { branch: null, files: [], alpn: null, pr: null, parent: null };
  try {
    const b = await git(["rev-parse", "--abbrev-ref", "HEAD"], o.cwd);
    me.branch = b && b !== "HEAD" ? b : null;
  } catch (e) {
    warnings.push("not in a git checkout");
    return me;
  }
  try {
    await git(["fetch", "--quiet", "origin", "main"], o.cwd);
  } catch (e) {
    warnings.push("git fetch origin main failed: your file list may be stale");
  }
  try {
    const parent = await findParent(pulls, me, o);
    const base = parent ? parent.head.sha.toLowerCase() : await git(["merge-base", "origin/main", "HEAD"], o.cwd);
    const changed = (await run("git", ["diff", "--name-only", "--no-renames", base], { cwd: o.cwd })).split("\n");
    const untracked = (await run("git", ["ls-files", "--others", "--exclude-standard"], { cwd: o.cwd })).split("\n");
    me.base = base;
    if (parent) me.parent = parent.number;
    me.files = [...new Set([...changed, ...untracked].filter(Boolean))];
    me.alpn = alpnFromPatch(await run("git", ["diff", "-U0", "--no-color", base, "--", "*.rs"], { cwd: o.cwd }));
  } catch (e) {
    warnings.push("could not diff against origin/main");
  }
  return me;
}

async function findIssue(repo, forced) {
  if (forced) return forced;
  const all = await ghPages(`repos/${repo}/issues?state=open`);
  const hit = all.filter((i) => i && !i.pull_request && i.title === ISSUE_TITLE && TRUSTED.has(i.author_association)).sort((a, b) => a.number - b.number)[0];
  return hit ? hit.number : null;
}

// The full board, over REST, for the local report.
async function fetchRaw(opts = {}) {
  const repo = await resolveRepo();
  const warnings = [];
  let failed = 0;
  const soft = (p) => p.catch(() => (failed++, undefined));
  const perPr = async (pr) => {
    const [detail, runs, reviews, commits] = await Promise.all([
      soft(ghJson(`repos/${repo}/pulls/${pr.number}`)),
      soft(ghPages(`repos/${repo}/commits/${pr.head.sha}/check-runs`, "check_runs")),
      soft(ghPages(`repos/${repo}/pulls/${pr.number}/reviews`)),
      soft(ghPages(`repos/${repo}/pulls/${pr.number}/commits`)),
    ]);
    if (commits) pr.commits = commits.slice(-250).map((c) => ({ sha: c.sha }));
    if (detail) pr.detail = { mergeable: detail.mergeable, mergeable_state: detail.mergeable_state };
    if (runs) pr.checks = runs.map((c) => ({ id: c.id, name: c.name, status: c.status, conclusion: c.conclusion }));
    if (reviews) pr.reviews = reviews.map((r) => ({ state: r.state, author_association: r.author_association }));
  };
  const [main, pulls] = await Promise.all([fetchMain(repo, warnings), fetchPulls(repo, perPr)]);
  const me = await localMe(pulls, warnings, { repo, prNumber: opts.pr });
  if (opts.pr) me.pr = opts.pr;
  const mine = pulls.find((p) => (opts.pr ? p.number === opts.pr : me.branch && p.head.ref === me.branch && p.head.repo.full_name === repo));
  if (mine) {
    const [ic, rc, suites, commit] = await Promise.all([
      soft(ghPages(`repos/${repo}/issues/${mine.number}/comments`)),
      soft(ghPages(`repos/${repo}/pulls/${mine.number}/comments`)),
      soft(ghPages(`repos/${repo}/commits/${mine.head.sha}/check-suites`, "check_suites")),
      soft(ghJson(`repos/${repo}/commits/${mine.head.sha}`)),
    ]);
    mine.comments = [...(ic || []), ...(rc || [])].map(pickComment);
    const times = (suites || []).map((s) => Date.parse(s.created_at)).filter(Number.isFinite);
    if (times.length) mine.pushed_at = new Date(Math.min(...times)).toISOString();
    else if (commit && commit.commit && commit.commit.committer) mine.pushed_at = commit.commit.committer.date;
  }
  let closed = { merged: [], closed: [] };
  try {
    closed = await fetchClosed(repo, Date.now());
  } catch (e) {
    warnings.push("could not read recently closed PRs");
  }
  let issue = null;
  try {
    const n = await findIssue(repo, opts.issue);
    if (n) issue = { number: n, comments: (await ghPages(`repos/${repo}/issues/${n}/comments`)).map(pickComment) };
    else warnings.push(`no open issue titled "${ISSUE_TITLE}": claims and asks are off`);
  } catch (e) {
    warnings.push("could not read the coordination issue");
  }
  if (failed) warnings.push(`${failed} API calls failed: ci, merge state or reviews may show ?`);
  return { repo, now: new Date().toISOString(), main, pulls, merged: closed.merged, closed: closed.closed, issue, me, warnings };
}

// ---------------------------------------------------------------------------------------------
// The CI comment's board: the open PRs from one REST page, their files from git. A checkout with
// full history and `filter: blob:none` holds origin/main; each PR head is fetched as a ref.
// ---------------------------------------------------------------------------------------------

// A -U0 diff of .rs files split per file, each kept slim (only lines that can carry an ALPN).
function splitPatch(text) {
  const out = new Map();
  let file = null;
  for (const l of String(text).split("\n")) {
    const m = /^\+\+\+ b\/(.+)$/.exec(l);
    if (m) {
      file = m[1];
      out.set(file, []);
    } else if (file && l[0] === "+") out.get(file).push(l);
  }
  return new Map([...out].map(([f, lines]) => [f, slimPatch(lines.join("\n"))]));
}

// The listed PRs with their files, from git: fetch every head, then diff against its merge-base.
async function pullsFromGit(list, warnings, cwd) {
  const refOf = (n) => `refs/inflight/pr/${n}`;
  for (let i = 0; i < list.length; i += 50) {
    try {
      await git(["fetch", "--quiet", "--no-tags", "--filter=blob:none", "origin", ...list.slice(i, i + 50).map((p) => `+refs/pull/${p.number}/head:${refOf(p.number)}`)], cwd);
    } catch (e) {
      warnings.push("git fetch of the PR heads failed");
    }
  }
  return pool(list, 4, async (p) => {
    const pr = { ...pickPull(p), files: [] };
    try {
      const base = await git(["merge-base", "origin/main", refOf(p.number)], cwd);
      const names = (await run("git", ["diff", "--name-only", "-z", "--no-renames", base, refOf(p.number)], { cwd })).split("\0").filter(Boolean);
      const patches = splitPatch(await run("git", ["diff", "-U0", "--no-color", "--no-renames", base, refOf(p.number), "--", "*.rs"], { cwd }));
      pr.files = names.map((filename) => ({ filename, patch: patches.get(filename) }));
    } catch (e) {
      warnings.push(`could not diff #${p.number}`);
    }
    return pr;
  });
}

async function mainFromGit(warnings, cwd) {
  const main = { sha: "", wire: "" };
  try {
    main.sha = await git(["rev-parse", "origin/main"], cwd);
    main.wire = await run("git", ["show", `origin/main:${WIRE}`], { cwd });
  } catch (e) {
    warnings.push("could not read origin/main");
  }
  return main;
}

// About 1 REST call (the open PRs); the rest is git.
async function fetchForComment(repo, { cwd } = {}) {
  const warnings = [];
  const list = (await ghPages(`repos/${repo}/pulls?state=open`)).slice(0, MAX_PRS);
  const pulls = await pullsFromGit(list, warnings, cwd);
  return { repo, now: new Date().toISOString(), main: await mainFromGit(warnings, cwd), pulls, issue: null, warnings };
}

// Edits the bot's marked comment on the PR, or creates it. With `dry`, only says which.
async function postComment(repo, prNumber, body, marker, { dry = false } = {}) {
  const comments = await ghPages(`repos/${repo}/issues/${prNumber}/comments`);
  const prior = comments.filter((c) => c && c.user && c.user.login === "github-actions[bot]" && typeof c.body === "string" && c.body.includes(marker)).pop();
  if (dry) return prior ? "PATCH" : "POST";
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "inflight-"));
  const file = path.join(dir, "body.md");
  try {
    fs.writeFileSync(file, body);
    if (prior) await run("gh", ["api", "-X", "PATCH", `repos/${repo}/issues/comments/${Number(prior.id)}`, "-F", `body=@${file}`]);
    else await run("gh", ["api", "-X", "POST", `repos/${repo}/issues/${prNumber}/comments`, "-F", `body=@${file}`]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return prior ? "PATCH" : "POST";
}

module.exports = { fetchRaw, fetchForComment, pullsFromGit, mainFromGit, postComment, resolveRepo, repoFromRemote, alpnFromPatch, localMe, stats, TRUSTED, REPO_RE, ISSUE_TITLE };
