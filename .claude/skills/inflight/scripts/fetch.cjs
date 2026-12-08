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
const MAX_MERGED = 10; // merged PRs whose commit lists are read: the most recent ones within RECENT_MS
const TRUSTED = new Set(["OWNER", "MEMBER", "COLLABORATOR"]);
const REPO_RE = /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/;
const ISSUE_TITLE = "In-flight work";
const WIRE = "crates/mosh-core/src/wire.rs";
const ALPN_ADD = /\bALPN\b.*\bb?"audiomosh\/(\d{1,6})"/;

// Counts the `gh` calls, so the CI job's REST cost can be read off.
const stats = { gh: 0 };

const oneLine = (s, max) =>
  String(s).replace(/[^\x20-\x7e]/g, " ").replace(/ {2,}/g, " ").trim().slice(0, max);

function run(cmd, args, { timeout = 60000, cwd } = {}) {
  if (cmd === "gh") stats.gh++;
  return new Promise((resolve, reject) => {
    execFile(cmd, args, { maxBuffer: 256 << 20, timeout, encoding: "utf8", cwd }, (err, stdout, stderr) => {
      if (err) {
        const why = oneLine(String(stderr || err.message).split("\n")[0], 200);
        reject(new Error(`${cmd} ${args[0] === "api" ? "api" : args[0]} failed: ${why}`));
      }
      else resolve(stdout);
    });
  });
}

// Repo full names compare case-insensitively: the remote may spell it differently than the API.
const sameRepoName = (a, b) => typeof a === "string" && typeof b === "string" && a.toLowerCase() === b.toLowerCase();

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
  const m =
    /^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+?)(?:\.git)?\/?$/
      .exec(String(url).trim());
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
  typeof patch === "string"
    ? patch.split("\n").filter((l) => l[0] === "+" && l.includes("audiomosh/")).join("\n")
    : undefined;

const pickHead = (p) => ({
  ref: p.head && p.head.ref,
  sha: p.head && p.head.sha,
  repo: { full_name: p.head && p.head.repo ? p.head.repo.full_name : null },
});
const pickPull = (p) => ({
  number: p.number,
  title: p.title,
  draft: p.draft,
  updated_at: p.updated_at,
  body: p.body,
  auto_merge: p.auto_merge ? true : null,
  base: { ref: p.base && p.base.ref },
  head: pickHead(p),
});
const pickComment = (c) => ({
  id: c.id,
  created_at: c.created_at,
  author_association: c.author_association,
  user: { type: c.user && c.user.type, login: c.user && c.user.login },
  body: c.body,
});

async function fetchMain(repo, warnings) {
  const main = { sha: "", wire: "" };
  try {
    main.sha = (await ghJson(`repos/${repo}/branches/main`)).commit.sha;
  } catch (e) {
    warnings.push("could not read main's sha");
  }
  try {
    const raw = ["api", "-H", "Accept: application/vnd.github.raw", `repos/${repo}/contents/${WIRE}?ref=main`];
    main.wire = await run("gh", raw);
  } catch (e) {
    warnings.push("could not read main's wire.rs");
  }
  return main;
}

async function fetchPulls(repo, perPr) {
  const list = await ghPages(`repos/${repo}/pulls?state=open`);
  return pool(list.slice(0, MAX_PRS), CONCURRENCY, async (p) => {
    const files = (await ghPages(`repos/${repo}/pulls/${p.number}/files`)).map((f) => ({
      filename: f.filename,
      patch: /\.rs$/.test(String(f.filename)) ? slimPatch(f.patch) : undefined,
    }));
    const pr = { ...pickPull(p), files };
    if (perPr) await perPr(pr);
    return pr;
  });
}

// PRs closed in the last 3 days: one page, newest first. Merged ones feed orphans (with every commit
// they held, since a child may carry an older one; only the MAX_MERGED most recent merges, to bound
// the REST calls), closed ones recovery.
async function fetchClosed(repo, nowMs) {
  const page = await ghJson(`repos/${repo}/pulls?state=closed&sort=updated&direction=desc&per_page=50`);
  const recent = (Array.isArray(page) ? page : []).filter((p) => p && Date.parse(p.closed_at) > nowMs - RECENT_MS);
  const newestMerges = recent
    .filter((p) => p.merged_at)
    .sort((a, b) => Date.parse(b.merged_at) - Date.parse(a.merged_at))
    .slice(0, MAX_MERGED);
  const merged = await pool(newestMerges, CONCURRENCY, async (p) => {
    let commits = [];
    try {
      commits = (await ghPages(`repos/${repo}/pulls/${p.number}/commits`)).map((c) => c.sha);
    } catch (e) {
      commits = [];
    }
    return { number: p.number, head: pickHead(p), merged_at: p.merged_at, commits };
  });
  const closed = recent
    .filter((p) => !p.merged_at)
    .map((p) => ({ number: p.number, base: { ref: p.base && p.base.ref }, head: pickHead(p), closed_at: p.closed_at }));
  return { merged, closed };
}

// The stack point of this checkout: the newest commit of HEAD (above origin/main) that an open PR of
// ours also holds, found in the PR's commit list, so a parent that pushed again since still counts.
// That PR is the parent. Several: the one whose matched commit is newest in HEAD; on a tie, the one whose
// head is that commit, then the lower number. A PR built on this branch (its base is my branch, or it
// holds my HEAD and goes beyond it) is a child, never a parent, and so is one opened after my PR unless
// my PR's base names it. My PR's base naming an open PR's branch makes that PR the only candidate.
// A commit this clone lacks never matches. Returns { pr, sha } or null.
async function findParent(pulls, me, o) {
  const listed = (await git(["rev-list", "origin/main..HEAD"], o.cwd)).split("\n").filter(Boolean);
  const at = new Map(listed.map((sha, i) => [sha.toLowerCase(), i]));
  const tip = listed[0] ? listed[0].toLowerCase() : null;
  let best = null;
  const ours = (p) => sameRepoName(p.head.repo.full_name, o.repo);
  const myPr = pulls.find((p) => p.number === o.prNumber || (ours(p) && p.head.ref === me.branch));
  const declared = myPr && pulls.find((p) => p !== myPr && ours(p) && p.head.ref === (myPr.base && myPr.base.ref));
  for (const p of declared ? [declared] : pulls) {
    const mine = p.number === o.prNumber || p.head.ref === me.branch;
    if (mine || !ours(p) || (p.base && p.base.ref === me.branch)) continue;
    if (!declared && myPr && p.number > myPr.number) continue;
    const shas = (p.commits || []).map((c) => String(c.sha).toLowerCase());
    if (tip && shas.includes(tip) && String(p.head.sha).toLowerCase() !== tip) continue;
    for (const sha of shas) {
      const i = at.get(sha);
      if (i === undefined) continue;
      const head = String(p.head.sha).toLowerCase() === sha;
      if (!best || i < best.i || (i === best.i && (head > best.head || (head === best.head && p.number < best.pr.number)))) best = { pr: p, sha, i, head };
    }
  }
  return best;
}

// This checkout, as the report sees it: branch, files and ALPN against the base (the stack point under
// a parent PR when the branch is stacked, else the merge-base with origin/main). Needs the pulls with
// their commit lists, so it runs after they are fetched.
async function localMe(pulls, warnings, o = {}) {
  const me = { branch: null, files: [], alpn: null, pr: null, parent: null, pushed: [] };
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
  // Only a push writes `update by push` to a remote-tracking reflog; a fetch writes `fetch ...`.
  try {
    const log = await run("git", ["reflog", "show", "--all", "--format=%gD%x09%gs"], { cwd: o.cwd });
    const names = log.split("\n").flatMap((l) => {
      const [ref, subject] = l.split("\t");
      const i = ref ? ref.lastIndexOf("@{") : -1;
      return subject === "update by push" && i > 0 && ref.startsWith("refs/remotes/origin/") ? [ref.slice("refs/remotes/origin/".length, i)] : [];
    });
    me.pushed = [...new Set(names)].slice(0, 50);
  } catch (e) {}
  try {
    const parent = await findParent(pulls, me, o);
    const base = parent ? parent.sha : await git(["merge-base", "origin/main", "HEAD"], o.cwd);
    const cwd = { cwd: o.cwd };
    const changed = (await run("git", ["diff", "--name-only", "--no-renames", base], cwd)).split("\n");
    const untracked = (await run("git", ["ls-files", "--others", "--exclude-standard"], cwd)).split("\n");
    me.base = base;
    if (parent) me.parent = parent.pr.number;
    me.files = [...new Set([...changed, ...untracked].filter(Boolean))];
    me.alpn = alpnFromPatch(await run("git", ["diff", "-U0", "--no-color", base, "--", "*.rs"], cwd));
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
  const mine = pulls.find((p) => (opts.pr ? p.number === opts.pr : me.branch && p.head.ref === me.branch && sameRepoName(p.head.repo.full_name, repo)));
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

const PLAIN_BRANCH = /^[A-Za-z0-9._\/-]{1,100}$/;
const PR_REFS = "refs/inflight/pr/";

const isAncestor = (a, b, cwd) => git(["merge-base", "--is-ancestor", a, b], cwd).then(() => true, () => false);

// What `git diff` should start from for a PR: the merge-base with the branch the PR targets (so a
// child stacked on a parent shows only its own files), else with origin/main. The base name comes from
// the PR list: it counts only when it is a plain branch name and the checkout has that remote branch.
// `rewritten`: that merge-base is already in main while the base branch has work beyond main, so the
// base branch was rewritten after this PR stacked on it, and the diff is not the PR's own.
async function mergeBaseFor(p, ref, cwd) {
  const name = p.base && typeof p.base.ref === "string" ? p.base.ref : "";
  if (PLAIN_BRANCH.test(name) && !name.startsWith("-") && !name.includes("..") && name !== "main") {
    try {
      const remote = `refs/remotes/origin/${name}`;
      await git(["rev-parse", "--verify", "--quiet", remote], cwd);
      const base = await git(["merge-base", remote, ref], cwd);
      const rewritten = (await isAncestor(base, "origin/main", cwd)) && !(await isAncestor(remote, "origin/main", cwd));
      return { base, rewritten };
    } catch (e) {
      // not in this checkout: fall through to main
    }
  }
  return { base: await git(["merge-base", "origin/main", ref], cwd), rewritten: false };
}

// Drops every ref this module made under refs/inflight/pr/, so a run leaves the clone as it found it.
async function dropPrRefs(cwd) {
  try {
    const names = (await git(["for-each-ref", "--format=%(refname)", PR_REFS], cwd)).split("\n").filter(Boolean);
    for (const n of names) await git(["update-ref", "-d", n], cwd);
  } catch (e) {
    // nothing to drop, or not a repo
  }
}

// The listed PRs with their files, from git: fetch every head, then diff against its merge-base with
// the PR's own base. A fork's .rs diff is skipped (its ALPN never counts). `failed` gets the number of
// each PR whose head or diff could not be read. The refs it made are deleted before it returns.
async function pullsFromGit(list, warnings, cwd, { repo, failed = new Set() } = {}) {
  const refOf = (n) => `${PR_REFS}${n}`;
  const spec = (p) => `+refs/pull/${p.number}/head:${refOf(p.number)}`;
  const fetchHeads = (ps) => git(["fetch", "--quiet", "--no-tags", "--filter=blob:none", "origin", ...ps.map(spec)], cwd);
  try {
    for (let i = 0; i < list.length; i += 50) {
      const batch = list.slice(i, i + 50);
      try {
        await fetchHeads(batch);
      } catch (e) {
        // One missing ref fails the whole fetch: retry one by one to learn which heads are gone.
        for (const p of batch) {
          try {
            await fetchHeads([p]);
          } catch (e2) {
            failed.add(p.number);
            warnings.push(`could not fetch the head of #${p.number}`);
          }
        }
      }
    }
    return await pool(list, 4, async (p) => {
      const pr = { ...pickPull(p), files: [] };
      if (failed.has(p.number)) return pr;
      const ref = refOf(p.number);
      try {
        const { base, rewritten } = await mergeBaseFor(p, ref, cwd);
        const names = (await run("git", ["diff", "--name-only", "-z", "--no-renames", base, ref], { cwd })).split("\0").filter(Boolean);
        const fork = repo !== undefined && !sameRepoName(pr.head.repo.full_name, repo);
        const diff = fork ? "" : await run("git", ["diff", "-U0", "--no-color", "--no-renames", base, ref, "--", "*.rs"], { cwd });
        const patches = splitPatch(diff);
        pr.files = names.map((filename) => ({ filename, patch: patches.get(filename) }));
        if (rewritten) pr.baseRewritten = true;
      } catch (e) {
        failed.add(p.number);
        warnings.push(`could not diff #${p.number}`);
      }
      return pr;
    });
  } finally {
    await dropPrRefs(cwd);
  }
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

// About 1 REST call (the open PRs); the rest is git. `failed` lists the PRs whose head or diff could
// not be read, and `open` is false when the list does not hold `prNumber`.
async function fetchForComment(repo, { cwd, prNumber } = {}) {
  const warnings = [];
  const failed = new Set();
  const list = (await ghPages(`repos/${repo}/pulls?state=open`)).slice(0, MAX_PRS);
  const pulls = await pullsFromGit(list, warnings, cwd, { repo, failed });
  const main = await mainFromGit(warnings, cwd);
  const open = prNumber === undefined || pulls.some((p) => p.number === prNumber);
  return { repo, now: new Date().toISOString(), main, pulls, issue: null, warnings, failed: [...failed], open };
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

module.exports = {
  fetchRaw, fetchForComment, pullsFromGit, mainFromGit, postComment, resolveRepo, repoFromRemote, alpnFromPatch, localMe, sameRepoName,
  stats, TRUSTED, REPO_RE, ISSUE_TITLE,
};
