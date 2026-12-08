// inflight.cjs: shows the work in flight on this repo, using GitHub as the shared board.
//
//   node inflight.cjs [report] [--pr N] [--json] [--save FILE] [--from FILE] [--issue N]
//   node inflight.cjs comment      (CI: env INFLIGHT_REPO, INFLIGHT_PR, GH_TOKEN)
//
// Four sections, data flows one way: fetchRaw (I/O) -> parseBoard (the boundary) -> analyze (pure)
// -> render and renderComment (pure). PR bodies and comments are untrusted text: parseBoard caps
// and cleans every string it keeps, this file never runs one, and the output holds ASCII only.
"use strict";

const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFile } = require("node:child_process");

const MARKER = "<!-- audiomosh-overlap -->";
const LIM = { body: 65536, comment: 65536, line: 300, title: 120, resource: 100, files: 3000, prs: 300, comments: 3000 };
const MAX_PAGES = 30;
const CONCURRENCY = 8;
const TRUSTED = new Set(["OWNER", "MEMBER", "COLLABORATOR"]);
const REPO_RE = /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/;
const ISSUE_TITLE = "In-flight work";
const SAFE_PATH = /^[A-Za-z0-9._\/@+-]{1,200}$/;
const ALPN_ADD = /\bALPN\b.*\bb?"audiomosh\/(\d{1,6})"/;
const ANSI = /\u001b(?:\[[0-?]*[ -\/]*[@-~]|\][^\u0007\u001b]*(?:\u0007|\u001b\\)?|[@-Z\\-_])/g;
// C0, DEL, C1, soft hyphen, zero-width and bidi characters, line and paragraph separators.
const BAD = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g;

// ---------------------------------------------------------------------------------------------
// 1. fetchRaw: I/O only. `gh api` and `git` through execFile with an args array, never a shell.
// ---------------------------------------------------------------------------------------------

function run(cmd, args, { timeout = 60000 } = {}) {
  return new Promise((resolve, reject) => {
    execFile(cmd, args, { maxBuffer: 256 << 20, timeout, encoding: "utf8" }, (err, stdout, stderr) => {
      if (err) {
        const why = String(stderr || err.message).split("\n")[0];
        reject(new Error(`${cmd} ${args[0] === "api" ? "api " + String(args[1]).replace(/^-\S+$/, "") : args[0]} failed: ${clean(why, 200)}`));
      } else resolve(stdout);
    });
  });
}

const ghJson = async (apiPath, extra = []) => JSON.parse(await run("gh", ["api", ...extra, apiPath]));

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

// Only the diff lines that can carry an ALPN: a slim patch keeps the saved Raw small.
const slimPatch = (patch) =>
  typeof patch === "string"
    ? patch.split("\n").filter((l) => l[0] === "+" && l.includes("audiomosh/")).join("\n")
    : undefined;

async function fetchMain(repo, warnings) {
  const main = { sha: "", wire: "" };
  try {
    main.sha = (await ghJson(`repos/${repo}/branches/main`)).commit.sha;
  } catch (e) {
    warnings.push("could not read main's sha");
  }
  try {
    main.wire = await run("gh", ["api", "-H", "Accept: application/vnd.github.raw", `repos/${repo}/contents/crates/mosh-core/src/wire.rs?ref=main`]);
  } catch (e) {
    warnings.push("could not read main's wire.rs");
  }
  return main;
}

async function fetchPulls(repo, perPr) {
  const list = await ghPages(`repos/${repo}/pulls?state=open`);
  return pool(list.slice(0, LIM.prs), CONCURRENCY, async (p) => {
    const n = p.number;
    const files = (await ghPages(`repos/${repo}/pulls/${n}/files`)).map((f) => ({ filename: f.filename, patch: /\.rs$/.test(String(f.filename)) ? slimPatch(f.patch) : undefined }));
    const pr = {
      number: n, title: p.title, draft: p.draft, updated_at: p.updated_at, body: p.body, auto_merge: p.auto_merge ? true : null, base: { ref: p.base && p.base.ref },
      head: { ref: p.head && p.head.ref, sha: p.head && p.head.sha, repo: { full_name: p.head && p.head.repo ? p.head.repo.full_name : null } },
      files,
    };
    if (perPr) await perPr(pr);
    return pr;
  });
}

// PRs closed in the last 7 days: one page, newest first. Merged ones feed orphans, closed ones recovery.
async function fetchClosed(repo, nowMs) {
  const page = await ghJson(`repos/${repo}/pulls?state=closed&sort=updated&direction=desc&per_page=50`);
  const recent = (Array.isArray(page) ? page : []).filter((p) => p && Date.parse(p.closed_at) > nowMs - 7 * 864e5);
  const head = (p) => ({ ref: p.head && p.head.ref, sha: p.head && p.head.sha });
  return {
    merged: recent.filter((p) => p.merged_at).map((p) => ({ number: p.number, head: head(p), merged_at: p.merged_at })),
    closed: recent.filter((p) => !p.merged_at).map((p) => ({ number: p.number, base: { ref: p.base && p.base.ref }, head: { ref: p.head && p.head.ref }, closed_at: p.closed_at })),
  };
}

async function git(args) {
  return (await run("git", args)).trim();
}

async function localMe(warnings) {
  const me = { branch: null, files: [], alpn: null, pr: null };
  try {
    const b = await git(["rev-parse", "--abbrev-ref", "HEAD"]);
    me.branch = b && b !== "HEAD" ? b : null;
  } catch (e) {
    warnings.push("not in a git checkout");
    return me;
  }
  try {
    await git(["fetch", "--quiet", "origin", "main"]);
  } catch (e) {
    warnings.push("git fetch origin main failed: your file list may be stale");
  }
  try {
    const base = await git(["merge-base", "origin/main", "HEAD"]);
    const changed = (await run("git", ["diff", "--name-only", "--no-renames", base])).split("\n");
    const untracked = (await run("git", ["ls-files", "--others", "--exclude-standard"])).split("\n");
    me.base = base;
    me.files = [...new Set([...changed, ...untracked].filter(Boolean))];
    me.alpn = alpnFromPatch(await run("git", ["diff", "-U0", "--no-color", base, "--", "*.rs"]));
  } catch (e) {
    warnings.push("could not diff against origin/main");
  }
  return me;
}

async function findIssue(repo, forced) {
  if (forced) return forced;
  const all = await ghPages(`repos/${repo}/issues?state=open`);
  const hit = all
    .filter((i) => i && !i.pull_request && i.title === ISSUE_TITLE && TRUSTED.has(i.author_association))
    .sort((a, b) => a.number - b.number)[0];
  return hit ? hit.number : null;
}

async function fetchRaw(opts = {}) {
  const repo = await resolveRepo();
  const warnings = [];
  const [main, me] = await Promise.all([fetchMain(repo, warnings), localMe(warnings)]);
  if (opts.pr) me.pr = opts.pr;
  let failed = 0;
  const soft = (p) => p.catch(() => (failed++, undefined));
  let mineNumber = null;
  const pulls = await fetchPulls(repo, async (pr) => {
    const [detail, runs, reviews, commits] = await Promise.all([
      soft(ghJson(`repos/${repo}/pulls/${pr.number}`)),
      soft(ghPages(`repos/${repo}/commits/${pr.head.sha}/check-runs`, "check_runs")),
      soft(ghPages(`repos/${repo}/pulls/${pr.number}/reviews`)),
      soft(ghPages(`repos/${repo}/pulls/${pr.number}/commits`)),
    ]);
    if (commits) pr.commits = commits.slice(-250).map((c) => ({ sha: c.sha }));
    if (detail) pr.detail = { mergeable: detail.mergeable, mergeable_state: detail.mergeable_state };
    if (runs) pr.checks = runs.map((c) => ({ id: c.id, name: c.name, status: c.status, conclusion: c.conclusion }));
    if (reviews) pr.reviews = reviews.map((r) => ({ state: r.state }));
  });
  const mine = pulls.find((p) => (opts.pr ? p.number === opts.pr : me.branch && p.head.ref === me.branch && p.head.repo.full_name === repo));
  if (mine) {
    mineNumber = mine.number;
    const pick = (c) => ({ id: c.id, created_at: c.created_at, author_association: c.author_association, user: { type: c.user && c.user.type, login: c.user && c.user.login }, body: c.body });
    const [ic, rc, suites, commit] = await Promise.all([
      soft(ghPages(`repos/${repo}/issues/${mineNumber}/comments`)),
      soft(ghPages(`repos/${repo}/pulls/${mineNumber}/comments`)),
      soft(ghPages(`repos/${repo}/commits/${mine.head.sha}/check-suites`, "check_suites")),
      soft(ghJson(`repos/${repo}/commits/${mine.head.sha}`)),
    ]);
    mine.comments = [...(ic || []), ...(rc || [])].map(pick);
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
    if (n) {
      const comments = (await ghPages(`repos/${repo}/issues/${n}/comments`)).map((c) => ({ id: c.id, created_at: c.created_at, author_association: c.author_association, user: { type: c.user && c.user.type, login: c.user && c.user.login }, body: c.body }));
      issue = { number: n, comments };
    } else warnings.push(`no open issue titled "${ISSUE_TITLE}": claims and asks are off`);
  } catch (e) {
    warnings.push("could not read the coordination issue");
  }
  if (failed) warnings.push(`${failed} API calls failed: ci, merge state or reviews may show ?`);
  if (mineNumber && !opts.pr) me.pr = null;
  return { repo, now: new Date().toISOString(), main, pulls, merged: closed.merged, closed: closed.closed, issue, me, warnings };
}

// ---------------------------------------------------------------------------------------------
// 2. parseBoard: THE boundary. Validates, caps, cleans, drops untrusted authors. Pure.
// ---------------------------------------------------------------------------------------------

const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const arr = (v, max) => (Array.isArray(v) ? v.slice(0, max) : []);
const posInt = (v) => (Number.isInteger(v) && v > 0 && v < 1e9 ? v : null);

// One string, safe to keep and print: escapes, controls and bidi characters gone, capped.
function clean(s, max) {
  if (typeof s !== "string") return "";
  return s.slice(0, max * 8).replace(ANSI, "").replace(BAD, " ").replace(/ {2,}/g, " ").trim().slice(0, max);
}

// A text as clean lines. The text is capped first, so a 100k-line body costs one pass over 64 KiB.
function cleanLines(s, cap) {
  if (typeof s !== "string") return [];
  return s.slice(0, cap).split(/\r\n|\r|\n/).map((l) => clean(l, LIM.line));
}

// Headings and plain lines of a Markdown body, as GitHub reads them: nothing inside a fence or an
// HTML comment counts, and an unclosed one runs to the end.
function scanBody(lines) {
  const out = [];
  let fence = null;
  let comment = false;
  for (const l of lines) {
    if (fence) {
      const m = /^(`{3,}|~{3,})$/.exec(l);
      if (m && m[1][0] === fence[0] && m[1].length >= fence.length) fence = null;
      continue;
    }
    if (comment) {
      if (l.includes("-->")) comment = false;
      continue;
    }
    if (l.startsWith("<!--")) {
      comment = !l.slice(4).includes("-->");
      continue;
    }
    const open = /^(`{3,}|~{3,})(.*)$/.exec(l);
    if (open && !(open[1][0] === "`" && open[2].includes("`"))) {
      fence = open[1];
      continue;
    }
    const h = /^(#{1,6})(?=\s|$)(.*)$/.exec(l);
    if (h) out.push({ level: h[1].length, text: h[2].replace(/<!--.*?-->/g, " ").replace(/\s#+$/, "").trim().toLowerCase() });
    else if (l) out.push({ level: 0, text: l });
  }
  return out;
}

function section(items, name) {
  const at = items.findIndex((i) => i.level === 2 && i.text === name);
  if (at < 0) return null;
  const lines = [];
  for (const i of items.slice(at + 1)) {
    if (i.level && i.level <= 2) break;
    if (!i.level) lines.push(i.text);
  }
  return lines;
}

function parseBody(body) {
  const items = scanBody(cleanLines(body, LIM.body));
  const planned = section(items, "plan");
  const planLines = planned && planned.length ? planned : section(items, "scope") || [];
  const ver = section(items, "verification") || [];
  const words = ver.join("\n").match(/\b(?:MERGE|CHANGES)\b/g);
  return { plan: planLines.slice(0, 2), verdict: words ? words[words.length - 1] : null };
}

const ciOf = (checks) => {
  if (!Array.isArray(checks)) return { ci: "?", failing: [] };
  // A rerun replaces its older run: only the latest run (highest id) of each check name counts.
  const byName = new Map();
  for (const c of arr(checks, 200).filter(isObj)) {
    const name = clean(c.name, 40);
    const prev = byName.get(name);
    if (!prev || (Number(c.id) || 0) >= (Number(prev.id) || 0)) byName.set(name, c);
  }
  const runs = [...byName.values()];
  if (!runs.length) return { ci: "none", failing: [] };
  const failing = runs.filter((c) => ["failure", "timed_out", "cancelled", "action_required", "startup_failure"].includes(c.conclusion)).map((c) => clean(c.name, 40)).filter((n, i, a) => a.indexOf(n) === i);
  if (failing.length) return { ci: "fail", failing: failing.slice(0, 5) };
  return { ci: runs.some((c) => c.status !== "completed") ? "pending" : "pass", failing: [] };
};

const MERGEABLE = new Set(["clean", "dirty", "behind", "blocked", "unstable", "draft", "unknown"]);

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

function parseComments(list, cap) {
  const out = [];
  for (const c of arr(list, LIM.comments)) {
    if (!isObj(c) || !isObj(c.user)) continue;
    const at = Date.parse(c.created_at);
    if (!Number.isFinite(at) || !TRUSTED.has(c.author_association) || c.user.type === "Bot" || /\[bot\]$/i.test(String(c.user.login))) continue;
    if (typeof c.body !== "string") continue;
    out.push({ id: Number(c.id) || 0, at, body: c.body.slice(0, cap) });
  }
  return out;
}

function parseIssue(issue) {
  const claims = [];
  const asks = [];
  if (!isObj(issue) || !posInt(issue.number)) return { number: null, claims, asks };
  for (const c of parseComments(issue.comments, LIM.comment)) {
    for (const line of cleanLines(c.body, LIM.comment)) {
      let m;
      if ((m = /^claim:\s*(.{1,100}?)\s+until\s+#(\d{1,9})$/.exec(line))) claims.push({ kind: "claim", resource: m[1], pr: Number(m[2]), at: c.at, id: c.id });
      else if ((m = /^release:\s*(.{1,100})$/.exec(line))) claims.push({ kind: "release", resource: m[1], at: c.at, id: c.id });
      else if ((m = /^ask\s+#(\d{1,9}):\s*(.{1,300})$/.exec(line))) asks.push({ pr: Number(m[1]), text: m[2], at: c.at });
    }
  }
  return { number: issue.number, claims, asks };
}

function parsePr(p, repo) {
  if (!isObj(p) || !posInt(p.number) || !isObj(p.head)) return null;
  const files = [];
  let alpnPatch = "";
  for (const f of arr(p.files, LIM.files)) {
    if (!isObj(f) || typeof f.filename !== "string") continue;
    const name = clean(f.filename, 300);
    if (!name) continue;
    files.push(name);
    if (name.endsWith(".rs") && typeof f.patch === "string") alpnPatch += f.patch.slice(0, 1 << 20) + "\n";
  }
  const { ci, failing } = ciOf(p.checks);
  const state = isObj(p.detail) ? String(p.detail.mergeable_state) : "?";
  const reviews = arr(p.reviews, 500).filter((r) => isObj(r) && ["APPROVED", "CHANGES_REQUESTED"].includes(r.state));
  const { plan, verdict } = parseBody(p.body);
  const pr = {
    number: p.number,
    title: clean(p.title, LIM.title),
    branch: clean(p.head.ref, LIM.resource),
    sha7: typeof p.head.sha === "string" && /^[0-9a-f]{7,40}$/i.test(p.head.sha) ? p.head.sha.slice(0, 7).toLowerCase() : null,
    base: isObj(p.base) ? clean(p.base.ref, LIM.resource) || "?" : "?",
    commits: arr(p.commits, 250).filter((c) => isObj(c) && /^[0-9a-f]{40}$/i.test(c.sha)).map((c) => c.sha.toLowerCase()),
    draft: p.draft === true,
    updated: Date.parse(p.updated_at) || 0,
    fork: !(isObj(p.head.repo) && p.head.repo.full_name === repo),
    ci, failing,
    mergeable: MERGEABLE.has(state) ? state : "?",
    verdict,
    approved: reviews.length > 0 && reviews[reviews.length - 1].state === "APPROVED",
    autoMerge: !!p.auto_merge,
    files: [...new Set(files)],
    alpn: alpnFromPatch(alpnPatch),
    plan: plan.map((l) => clean(l, LIM.line)),
    pushedAt: Date.parse(p.pushed_at) || null,
    notes: [],
  };
  for (const c of parseComments(p.comments, LIM.comment)) {
    if (c.body.includes(MARKER)) continue;
    const text = cleanLines(c.body, LIM.comment).filter(Boolean).join(" ");
    const m = /^from #(\d{1,9}):\s*(.*)$/.exec(text);
    pr.notes.push({ from: m ? Number(m[1]) : null, text: clean(m ? m[2] : text, 200), at: c.at });
  }
  return pr;
}

const sha40 = (v) => (typeof v === "string" && /^[0-9a-f]{40}$/i.test(v) ? v.toLowerCase() : null);

function parseClosed(raw) {
  const merged = arr(raw.merged, 50).map((m) => (isObj(m) && isObj(m.head) && posInt(m.number) && sha40(m.head.sha) && clean(m.head.ref, LIM.resource) && Date.parse(m.merged_at) ? { number: m.number, branch: clean(m.head.ref, LIM.resource), sha: sha40(m.head.sha), at: Date.parse(m.merged_at) } : null)).filter(Boolean);
  const closed = arr(raw.closed, 50).map((c) => (isObj(c) && isObj(c.base) && isObj(c.head) && posInt(c.number) && clean(c.base.ref, LIM.resource) && Date.parse(c.closed_at) ? { number: c.number, base: clean(c.base.ref, LIM.resource), branch: clean(c.head.ref, LIM.resource), at: Date.parse(c.closed_at) } : null)).filter(Boolean);
  return { merged, closed };
}

function parseBoard(raw) {
  raw = isObj(raw) ? raw : {};
  const repo = REPO_RE.test(raw.repo) ? raw.repo : "?/?";
  const wire = isObj(raw.main) && typeof raw.main.wire === "string" ? raw.main.wire.slice(0, 1 << 20) : "";
  const sha = isObj(raw.main) && /^[0-9a-f]{7,40}$/i.test(raw.main.sha) ? raw.main.sha.slice(0, 7).toLowerCase() : "?";
  const alpnM = /\bALPN\b[^=\n]*=\s*b"audiomosh\/(\d{1,6})"/.exec(wire);
  const prs = arr(raw.pulls, LIM.prs).map((p) => parsePr(p, repo)).filter(Boolean);
  const issue = parseIssue(raw.issue);
  const rawMe = isObj(raw.me) ? raw.me : {};
  const branch = typeof rawMe.branch === "string" ? clean(rawMe.branch, LIM.resource) || null : null;
  const forced = posInt(rawMe.pr);
  const pr = prs.find((p) => (forced ? p.number === forced : branch && p.branch === branch && !p.fork)) || null;
  const local = !forced && arr(rawMe.files, LIM.files).length > 0;
  const me = {
    branch: pr && forced ? pr.branch : branch,
    pr,
    files: pr && !local ? pr.files : [...new Set(arr(rawMe.files, LIM.files).filter((f) => typeof f === "string").map((f) => clean(f, 300)).filter(Boolean))],
    alpn: pr && !local ? pr.alpn : Number.isInteger(rawMe.alpn) && rawMe.alpn > 0 ? rawMe.alpn : null,
    base: typeof rawMe.base === "string" && /^[0-9a-f]{7,40}$/i.test(rawMe.base) ? rawMe.base.toLowerCase() : null,
  };
  return {
    repo, now: Date.parse(raw.now) || 0,
    main: { sha7: sha, alpn: alpnM ? Number(alpnM[1]) : null },
    prs, ...parseClosed(raw), claims: issue.claims, asks: issue.asks, issue: issue.number, me,
    warnings: arr(raw.warnings, 5).map((w) => clean(w, 120)).filter(Boolean),
  };
}

// ---------------------------------------------------------------------------------------------
// 3. analyze: pure.
// ---------------------------------------------------------------------------------------------

const shared = (a, b) => {
  const s = new Set(b);
  return a.filter((f) => s.has(f)).sort();
};
const isReady = (p) => !p.draft && p.ci === "pass" && (p.verdict === "MERGE" || p.approved) && p.mergeable !== "dirty" && p.base === "main";
const label = (who) => (who === "you" ? "you" : `#${who}`);

function mergeOrder(prs) {
  // Who shares a file with whom, by one pass over a file index.
  const byFile = new Map();
  for (const p of prs) for (const f of p.files) byFile.set(f, [...(byFile.get(f) || []), p.number]);
  const peers = new Map(prs.map((p) => [p.number, new Set()]));
  for (const list of byFile.values()) if (list.length > 1 && list.length <= 50) for (const a of list) for (const b of list) if (a !== b) peers.get(a).add(b);
  const open = new Set(prs.map((p) => p.number));
  const ready = new Set(prs.filter(isReady).map((p) => p.number));
  const order = [];
  while (ready.size) {
    const scored = [...ready].map((n) => ({ n, c: [...peers.get(n)].filter((x) => open.has(x)).length }));
    scored.sort((a, b) => a.c - b.c || a.n - b.n);
    order.push({ pr: scored[0].n, shares: scored[0].c });
    ready.delete(scored[0].n);
    open.delete(scored[0].n);
  }
  return order;
}

function alpnReport(board, claimsLive) {
  const taken = board.prs.filter((p) => p.alpn).map((p) => ({ who: p.number, n: p.alpn }));
  if (board.me.alpn && !board.me.pr) taken.push({ who: "you", n: board.me.alpn });
  const claimed = claimsLive.map((c) => ({ pr: c.pr, n: Number(/^audiomosh\/(\d{1,6})$/.exec(c.resource)?.[1]) })).filter((c) => c.n);
  const m = board.main.alpn || 0;
  const clashes = new Set();
  for (const t of taken) {
    if (t.n <= m) clashes.add(`${label(t.who)} takes audiomosh/${t.n} but main has audiomosh/${m}`);
    for (const c of claimed) if (c.n === t.n && c.pr !== t.who) clashes.add(`${label(t.who)} takes audiomosh/${t.n}, claimed by #${c.pr}`);
  }
  for (const n of new Set(taken.map((t) => t.n))) {
    const who = taken.filter((t) => t.n === n).map((t) => t.who).sort((a, b) => (typeof a === typeof b ? (a < b ? -1 : 1) : typeof a === "number" ? -1 : 1));
    if (who.length > 1) clashes.add(`audiomosh/${n} is taken by ${who.map(label).join(", ")}`);
  }
  const next = Math.max(m, ...taken.map((t) => t.n), ...claimed.map((c) => c.n)) + 1;
  return { main: board.main.alpn, taken, claimed, next, clashes: [...clashes] };
}

// A branch name is printed in a command only when it is plain; else the reader copies it by hand.
const q = (name) => (/^[A-Za-z0-9._\/-]{1,100}$/.test(name) && !name.startsWith("-") ? name : "<branch with unusual characters>");

function chainsOf(prs) {
  const byBranch = new Map(prs.filter((p) => !p.fork).map((p) => [p.branch, p]));
  const parent = (p) => {
    const q2 = byBranch.get(p.base);
    return q2 && q2 !== p ? q2 : null;
  };
  const kids = new Map();
  for (const p of prs) if (parent(p)) kids.set(parent(p).number, [...(kids.get(parent(p).number) || []), p.number]);
  const out = [];
  const walk = (n, trail) => {
    const next = kids.get(n);
    if (!next || trail.length >= 20) out.push(trail);
    else for (const k of next) if (out.length < 50) walk(k, [...trail, k]);
  };
  for (const p of prs) if (kids.has(p.number) && !parent(p)) walk(p.number, [p.number]);
  return out;
}

const rebaseOnto = (sha, branch) => [`git rebase --onto origin/main ${sha} ${q(branch)}`, `git push --force-with-lease origin ${q(branch)}`, "check the PR's base is main, then enable auto-merge"];

function analyze(board) {
  const prs = board.prs;
  const me = board.me;
  const mine = me.pr ? me.pr.number : null;
  const others = prs.filter((p) => p.number !== mine);
  const openNums = new Set(prs.map((p) => p.number));

  const latest = new Map();
  for (const e of [...board.claims].sort((a, b) => a.at - b.at || a.id - b.id)) latest.set(e.resource, e);
  const held = [...latest.values()].filter((e) => e.kind === "claim");
  const claims = { open: held.filter((e) => openNums.has(e.pr)), stale: held.filter((e) => !openNums.has(e.pr)) };

  const overlaps = others.map((p) => ({ pr: p.number, files: shared(me.files, p.files) })).filter((o) => o.files.length);
  const since = me.pr && me.pr.pushedAt ? me.pr.pushedAt : 0;
  const notes = [
    ...(me.pr ? me.pr.notes.filter((n) => n.at > since && n.from !== mine).map((n) => ({ from: n.from, text: n.text, at: n.at })) : []),
    ...(mine ? board.asks.filter((a) => a.pr === mine && a.at > since).map((a) => ({ from: null, text: `ask: ${clean(a.text, 200)}`, at: a.at })) : []),
  ].sort((a, b) => a.at - b.at);

  const order = mergeOrder(prs);
  // Ready PRs, and PRs with auto-merge on that do not conflict: a conflicting one lands only after its own rebase.
  const landing = new Set([...prs.filter((p) => isReady(p) || (p.autoMerge && p.mergeable !== "dirty")).map((p) => p.number)]);
  landing.delete(mine);
  const blockers = overlaps.filter((o) => landing.has(o.pr)).map((o) => o.pr);
  const chains = chainsOf(prs);
  const orphans = prs.flatMap((p) => {
    const m = [...board.merged].sort((a, b) => b.at - a.at).find((x) => x.number !== p.number && p.commits.includes(x.sha));
    return m ? [{ pr: p.number, parent: m.number, sha: m.sha, branch: p.branch }] : [];
  });
  const closedKids = board.closed.flatMap((c) => {
    const m = board.merged.find((x) => x.branch === c.base && c.at >= x.at);
    return m ? [{ pr: c.number, parent: m.number, parentBranch: m.branch, sha: m.sha, branch: c.branch }] : [];
  });
  const autoWarn = prs.filter((p) => p.autoMerge && p.base !== "main").map((p) => ({ pr: p.number, base: p.base }));
  const actions = [
    ...orphans.slice(0, 5).map((o) => ({ title: `#${o.pr} sits on merged #${o.parent}`, commands: rebaseOnto(o.sha.slice(0, 40), o.branch) })),
    ...closedKids.slice(0, 5).map((c) => ({
      title: `#${c.pr} was closed when #${c.parent}'s branch was deleted`,
      commands: [`git push origin ${c.sha}:refs/heads/${q(c.parentBranch)}`, `gh api -X PATCH repos/${board.repo}/pulls/${c.pr} -f state=open`, `gh api -X PATCH repos/${board.repo}/pulls/${c.pr} -f base=main`, ...rebaseOnto(c.sha, c.branch)],
    })),
  ];
  const stackOn = !me.pr && overlaps.length ? [...overlaps].filter((o) => !prOf(prs, o.pr).fork).sort((a, b) => b.files.length - a.files.length || a.pr - b.pr)[0] : null;
  if (stackOn && me.branch) {
    const target = prOf(prs, stackOn.pr);
    actions.push({ title: `stack on #${target.number}`, commands: [`git fetch origin ${q(target.branch)}`, `git rebase --onto origin/${q(target.branch)} ${me.base || "<merge-base sha>"} ${q(me.branch)}`, `open the PR with base ${q(target.branch)}: gh api -X POST repos/${board.repo}/pulls -f base=${q(target.branch)} -f head=${q(me.branch)} -f title='type(scope): subject'`] });
  }
  const myOrphan = orphans.find((o) => o.pr === mine);
  const parentOpen = me.pr && me.pr.base !== "main" ? prs.find((p) => p.branch === me.pr.base && p.number !== mine && !p.fork) : null;
  let advice;
  if (myOrphan) advice = `rebase onto main now: #${myOrphan.parent} merged and your PR still carries its commits; run the commands under ACTIONS`;
  else if (parentOpen) advice = `stacked on #${parentOpen.number}: when it merges, run inflight for the rebase command; keep auto-merge off until your base is main`;
  else if (stackOn) advice = `stack on #${stackOn.pr}: you share ${stackOn.files.length} files with it; commands under ACTIONS`;
  else if (blockers.length) {
    const ranked = [...order.map((o) => o.pr).filter((n) => blockers.includes(n)), ...blockers.filter((n) => !order.some((o) => o.pr === n)).sort((a, b) => a - b)];
    const one = blockers.length === 1;
    advice = `wait: ${blockers.sort((a, b) => a - b).map((n) => `#${n}`).join(", ")} ${one ? "shares" : "share"} your files and ${one ? "is" : "are"} about to land; rebase once after #${ranked[ranked.length - 1]}`;
  } else if (me.pr && me.pr.mergeable === "dirty") advice = "rebase now: you conflict with main and nothing that shares your files is about to land";
  else advice = "no rebase needed now";

  return {
    repo: board.repo, main: board.main, branch: me.branch, pr: mine, files: me.files.length, issue: board.issue, warnings: board.warnings,
    prs: prs.map((p) => ({ number: p.number, title: p.title, branch: p.branch, ageMs: Math.max(0, board.now - p.updated), base: p.base, ci: p.ci, failing: p.failing, mergeable: p.mergeable, verdict: p.verdict, draft: p.draft, alpn: p.alpn, plan: p.plan[0] || "", paths: topPaths(p.files), me: p.number === mine })),
    overlaps, notes, claims, alpn: alpnReport(board, claims.open), order, advice, chains, autoWarn, actions,
  };
}

const prOf = (prs, n) => prs.find((p) => p.number === n);

function topPaths(files) {
  const counts = new Map();
  for (const f of files) {
    const k = f.split("/").slice(0, 2).join("/");
    counts.set(k, (counts.get(k) || 0) + 1);
  }
  return [...counts].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1)).map(([p, n]) => ({ path: p, count: n }));
}

// ---------------------------------------------------------------------------------------------
// 4. render and renderComment: pure. ASCII only.
// ---------------------------------------------------------------------------------------------

const WIDTH = 120;
const MAX_SHOWN = 30;
const MAX_LIST = 15;
const ascii = (s) => String(s).replace(/[^\x20-\x7e]/g, "?");
const fit = (s) => (s.length > WIDTH ? s.slice(0, WIDTH - 3) + "..." : s);

function age(ms) {
  const m = Math.floor(ms / 60000);
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h`;
  return `${Math.floor(m / 1440)}d`;
}

function render(r) {
  const o = [];
  const section = (name, empty, lines) => (lines.length ? o.push(name, ...lines) : o.push(`${name}: ${empty}`));
  o.push(`inflight ${r.repo}  main ${r.main.sha7}  ALPN ${r.main.alpn ? "audiomosh/" + r.main.alpn : "?"}${r.issue ? "  issue #" + r.issue : ""}`);
  o.push(`you: ${r.branch || "no branch"}, ${r.pr ? "PR #" + r.pr : "no PR yet: open a draft with a ## Plan"}, ${r.files} files changed`);
  for (const w of r.warnings) o.push(`warning: ${w}`);
  if (!r.issue && !r.warnings.some((w) => /issue/i.test(w))) o.push("no coordination issue: claims and asks are off");
  o.push(`OPEN PRS (${r.prs.length})`);
  if (!r.prs.length) o.push("  none");
  for (const p of r.prs.slice(0, MAX_SHOWN)) {
    const flags = [age(p.ageMs), `ci=${p.ci}${p.failing.length ? "(" + p.failing.join(",") + ")" : ""}`, `merge=${p.mergeable}`, `verdict=${p.verdict || "-"}`];
    if (p.alpn) flags.push(`alpn=${p.alpn}`);
    if (p.base !== "main") flags.push(`base=${p.base}`);
    const head = `#${p.number}${p.me ? " (you)" : ""} `;
    const tail = " " + flags.join(" ");
    const room = Math.max(10, WIDTH - head.length - tail.length);
    const title = ascii(p.title);
    o.push(head + (title.length > room ? title.slice(0, room - 3) + "..." : title) + tail);
    const paths = p.paths.slice(0, 4).map((x) => `${x.path}(${x.count})`).join(" ");
    o.push(`    ${p.branch}:${paths ? " " + paths : ""}${p.plan ? " | " + p.plan : ""}`);
  }
  if (r.prs.length > MAX_SHOWN) o.push(`  and ${r.prs.length - MAX_SHOWN} more`);
  section("STACKS", "none", [
    ...r.chains.slice(0, MAX_LIST).map((c) => `  ${c.map((n) => "#" + n).join(" <- ")}`),
    ...r.autoWarn.slice(0, MAX_LIST).map((w) => `  WARN: #${w.pr} has auto-merge on but its base is ${w.base}, not main`),
  ]);
  section("OVERLAPS WITH YOU", "none", [
    ...r.overlaps.slice(0, MAX_LIST).map((x) => `  #${x.pr} shares ${x.files.length}: ${x.files.slice(0, 3).join(", ")}${x.files.length > 3 ? ", ..." : ""}`),
    ...(r.overlaps.length > MAX_LIST ? [`  and ${r.overlaps.length - MAX_LIST} more`] : []),
  ]);
  section("NOTES FOR YOU", "none", r.notes.slice(0, 10).map((n) => `  ${n.from ? "from #" + n.from + ": " : ""}${n.text}`));
  section("CLAIMS", "none open", [
    ...r.claims.open.slice(0, MAX_LIST).map((c) => `  ${c.resource} until #${c.pr}`),
    ...(r.claims.stale.length ? [`  stale (PR closed): ${r.claims.stale.map((c) => `${c.resource} #${c.pr}`).join("; ")}`] : []),
  ]);
  const a = r.alpn;
  o.push(`ALPN: main ${a.main || "?"}; diffs: ${a.taken.map((t) => `${label(t.who)}=${t.n}`).join(" ") || "none"}; claimed: ${a.claimed.map((c) => `#${c.pr}=${c.n}`).join(" ") || "none"}; next free: audiomosh/${a.next}`);
  for (const c of a.clashes) o.push(`  CLASH: ${c}`);
  section("MERGE ORDER", "no PR is ready", r.order.slice(0, MAX_LIST).map((x, i) => `  ${i + 1}. #${x.pr} (shares files with ${x.shares} open)`));
  o.push(`ADVICE: ${r.advice}`);
  const text = o.map((l) => fit(ascii(l)));
  if (r.actions.length) {
    text.push("", "ACTIONS");
    for (const a of r.actions) text.push(`  ${ascii(a.title)}`, ...a.commands.map((c) => `    ${ascii(c)}`));
  }
  return text.join("\n") + "\n";
}

// The CI comment: PR numbers, shared paths and ALPN numbers only. No title, branch, login or path
// from the machine that ran it. A path outside the safe charset is not printed.
function renderComment(board, prNumber) {
  const pr = board.prs.find((p) => p.number === prNumber);
  const o = [MARKER];
  const safe = (f) => SAFE_PATH.test(f);
  const hits = pr ? board.prs.filter((p) => p.number !== prNumber).sort((a, b) => a.number - b.number).map((p) => ({ n: p.number, files: shared(pr.files, p.files).filter(safe) })).filter((h) => h.files.length) : [];
  const notes = [];
  if (pr && pr.alpn) {
    const m = board.main.alpn || 0;
    const taken = board.prs.filter((p) => p.number !== prNumber && p.alpn);
    const next = Math.max(m, ...taken.map((p) => p.alpn)) + 1;
    const clash = taken.filter((p) => p.alpn === pr.alpn).sort((a, b) => a.number - b.number).map((p) => `#${p.number}`);
    if (pr.alpn <= m) notes.push(`This PR takes \`audiomosh/${pr.alpn}\`, but main has \`audiomosh/${m}\`. Next free: \`audiomosh/${next}\`.`);
    else if (clash.length) notes.push(`This PR takes \`audiomosh/${pr.alpn}\`, which ${clash.join(", ")} also ${clash.length > 1 ? "take" : "takes"}. Next free: \`audiomosh/${next}\`.`);
    else notes.push(`This PR takes \`audiomosh/${pr.alpn}\`. No other open PR takes it.`);
  }
  const at = pr && pr.sha7 ? ` at \`${pr.sha7}\`` : "";
  if (!hits.length) o.push(`No overlaps${at}.`);
  else {
    o.push(`Overlaps${at}: other open PRs change the same files.`, "");
    for (const h of hits.slice(0, 30)) o.push(`- #${h.n}: ${h.files.slice(0, 10).map((f) => `\`${f}\``).join(", ")}${h.files.length > 10 ? ` and ${h.files.length - 10} more` : ""}`);
    if (hits.length > 30) o.push(`- and ${hits.length - 30} more PRs`);
    o.push("", "Land them in order, and rebase once after the last that shares your files.");
    o.push(`Tell each of them what you change in a comment that starts with \`from #${prNumber}:\`, or stack on one of them.`);
  }
  if (notes.length) o.push("", ...notes);
  o.push("", "Run `node .claude/skills/inflight/scripts/inflight.cjs` for the full board.");
  return o.join("\n").replace(/[^\x20-\x7e\n]/g, "?") + "\n";
}

// ---------------------------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------------------------

function parseArgs(argv) {
  const o = { verb: "report", json: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const val = () => {
      if (i + 1 >= argv.length) throw new Error(`${a} needs a value`);
      return argv[++i];
    };
    if (a === "report" || a === "comment") o.verb = a;
    else if (a === "--json") o.json = true;
    else if (a === "--pr" || a === "--issue") {
      const v = val();
      if (!/^[1-9]\d{0,8}$/.test(v)) throw new Error(`${a} needs a number`);
      o[a.slice(2)] = Number(v);
    } else if (a === "--save") o.save = val();
    else if (a === "--from") o.from = val();
    else throw new Error(`unknown argument: ${clean(a, 40)}`);
  }
  return o;
}

async function postComment(repo, prNumber, body) {
  const comments = await ghPages(`repos/${repo}/issues/${prNumber}/comments`);
  const prior = comments.filter((c) => c && c.user && c.user.login === "github-actions[bot]" && typeof c.body === "string" && c.body.includes(MARKER)).pop();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "inflight-"));
  const file = path.join(dir, "body.md");
  try {
    fs.writeFileSync(file, body);
    if (prior) await run("gh", ["api", "-X", "PATCH", `repos/${repo}/issues/comments/${Number(prior.id)}`, "-F", `body=@${file}`]);
    else await run("gh", ["api", "-X", "POST", `repos/${repo}/issues/${prNumber}/comments`, "-F", `body=@${file}`]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

async function commentVerb() {
  const repo = process.env.INFLIGHT_REPO || "";
  const pr = process.env.INFLIGHT_PR || "";
  if (!REPO_RE.test(repo) || !/^[1-9]\d{0,8}$/.test(pr)) throw new Error("set INFLIGHT_REPO=owner/name and INFLIGHT_PR=<number>");
  const warnings = [];
  const [main, pulls] = await Promise.all([fetchMain(repo, warnings), fetchPulls(repo)]);
  const board = parseBoard({ repo, now: new Date().toISOString(), main, pulls, issue: null, me: { pr: Number(pr) } });
  await postComment(repo, Number(pr), renderComment(board, Number(pr)));
  return 0;
}

async function main(argv) {
  try {
    const opts = parseArgs(argv);
    if (opts.verb === "comment") return await commentVerb();
    let raw;
    if (opts.from) {
      if (fs.statSync(opts.from).size > 64 << 20) throw new Error("fixture is over 64 MiB");
      raw = JSON.parse(fs.readFileSync(opts.from, "utf8"));
      if (opts.pr && isObj(raw)) raw.me = { ...(isObj(raw.me) ? raw.me : {}), pr: opts.pr };
    } else raw = await fetchRaw(opts);
    if (opts.save) fs.writeFileSync(opts.save, JSON.stringify(raw, null, 1));
    const report = analyze(parseBoard(raw));
    process.stdout.write(opts.json ? JSON.stringify(report, null, 1) + "\n" : render(report));
    return 0;
  } catch (e) {
    process.stderr.write(`inflight: ${ascii(clean(e && e.message, 300))}\n`);
    return 1;
  }
}

module.exports = { fetchRaw, parseBoard, analyze, render, renderComment, main, parseArgs, repoFromRemote, alpnFromPatch, clean, MARKER, LIM };

if (require.main === module) main(process.argv.slice(2)).then((code) => (process.exitCode = code));
