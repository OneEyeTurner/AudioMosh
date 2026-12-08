// inflight.cjs: shows the work in flight on this repo, using GitHub as the shared board.
//
//   node inflight.cjs [report] [--pr N] [--json] [--save FILE] [--from FILE] [--issue N]
//   node inflight.cjs comment [--dry-run]   (CI: env INFLIGHT_REPO, INFLIGHT_PR, GH_TOKEN)
//
// Data flows one way: fetch.cjs (I/O: gh and git) -> parseBoard (the boundary) -> analyze (pure)
// -> render and renderComment (pure). PR bodies and comments are untrusted text: parseBoard caps
// and cleans every string it keeps, this file never runs one, and the output holds ASCII only.
"use strict";

const fs = require("node:fs");
const fetchLayer = require("./fetch.cjs");
const { TRUSTED, REPO_RE, alpnFromPatch, sameRepoName } = fetchLayer;

const MARKER = "<!-- audiomosh-overlap -->";
// A child closed by a client-side branch delete closes at once; one closed later was closed on purpose.
const CLOSED_WITHIN_MS = 10 * 60 * 1000;
const LIM = { body: 65536, comment: 65536, line: 300, title: 120, resource: 100, files: 3000, prs: 300, comments: 3000 };
const SAFE_PATH = /^[A-Za-z0-9._\/@+-]{1,200}$/;
const ANSI = /\u001b(?:\[[0-?]*[ -\/]*[@-~]|\][^\u0007\u001b]*(?:\u0007|\u001b\\)?|[@-Z\\-_])/g;
// C0, DEL, C1, soft hyphen, zero-width and bidi characters, line and paragraph separators.
const BAD = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g;

// ---------------------------------------------------------------------------------------------
// 1. parseBoard: THE boundary. Validates, caps, cleans, drops untrusted authors. Pure.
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
  const failing = runs
    .filter((c) => ["failure", "timed_out", "cancelled", "action_required", "startup_failure"].includes(c.conclusion))
    .map((c) => clean(c.name, 40))
    .filter((n, i, a) => a.indexOf(n) === i);
  if (failing.length) return { ci: "fail", failing: failing.slice(0, 5) };
  return { ci: runs.some((c) => c.status !== "completed") ? "pending" : "pass", failing: [] };
};

const MERGEABLE = new Set(["clean", "dirty", "behind", "blocked", "unstable", "draft", "unknown"]);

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
  // Only an owner, member or collaborator can approve: anyone can review a public repo.
  const reviews = arr(p.reviews, 500).filter((r) => isObj(r) && TRUSTED.has(r.author_association) && ["APPROVED", "CHANGES_REQUESTED"].includes(r.state));
  const fork = !(isObj(p.head.repo) && sameRepoName(p.head.repo.full_name, repo));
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
    fork,
    baseRewritten: p.baseRewritten === true,
    ci, failing,
    mergeable: MERGEABLE.has(state) ? state : "?",
    verdict,
    approved: reviews.length > 0 && reviews[reviews.length - 1].state === "APPROVED",
    autoMerge: !!p.auto_merge,
    files: [...new Set(files)],
    alpn: alpnFromPatch(alpnPatch),
    plan: fork ? [] : plan.map((l) => clean(l, LIM.line)),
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

const sameRepo = (repo, h) => isObj(h.repo) && sameRepoName(h.repo.full_name, repo);

// Recently merged and closed PRs. A PR from a fork is dropped: its branch and sha are not ours to print.
function parseClosed(raw, repo) {
  const merged = arr(raw.merged, 50).map((m) => {
    const ok = isObj(m) && isObj(m.head) && sameRepo(repo, m.head) && posInt(m.number) && sha40(m.head.sha);
    if (!ok || !clean(m.head.ref, LIM.resource) || !Date.parse(m.merged_at)) return null;
    const sha = sha40(m.head.sha);
    const commits = [...new Set([sha, ...arr(m.commits, 500).map(sha40).filter(Boolean)])];
    return { number: m.number, branch: clean(m.head.ref, LIM.resource), sha, commits, at: Date.parse(m.merged_at) };
  }).filter(Boolean);
  const closed = arr(raw.closed, 50)
    .map((c) => {
      const ok = isObj(c) && isObj(c.base) && isObj(c.head) && sameRepo(repo, c.head) && posInt(c.number);
      if (!ok || !clean(c.base.ref, LIM.resource) || !Date.parse(c.closed_at)) return null;
      return { number: c.number, base: clean(c.base.ref, LIM.resource), branch: clean(c.head.ref, LIM.resource), at: Date.parse(c.closed_at) };
    })
    .filter(Boolean);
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
  const parentPr = forced ? null : prs.find((p) => p.number === posInt(rawMe.parent) && !p.fork);
  const me = {
    branch: pr && forced ? pr.branch : branch,
    pr,
    forced: !!forced,
    parent: parentPr ? parentPr.number : null,
    files: pr && !local ? pr.files : [...new Set(arr(rawMe.files, LIM.files).filter((f) => typeof f === "string").map((f) => clean(f, 300)).filter(Boolean))],
    alpn: pr && !local ? pr.alpn : Number.isInteger(rawMe.alpn) && rawMe.alpn > 0 ? rawMe.alpn : null,
    base: typeof rawMe.base === "string" && /^[0-9a-f]{7,40}$/i.test(rawMe.base) ? rawMe.base.toLowerCase() : null,
    pushed: forced ? [] : [...new Set(arr(rawMe.pushed, 50).filter((b) => typeof b === "string").map((b) => clean(b, LIM.resource)).filter(Boolean))],
  };
  return {
    repo, now: Date.parse(raw.now) || 0,
    main: { sha7: sha, alpn: alpnM ? Number(alpnM[1]) : null },
    prs, ...parseClosed(raw, repo), claims: issue.claims, asks: issue.asks, issue: issue.number, me,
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
// A fork PR is never ready or landing: its text and its checks are not ours.
const isReady = (p) => !p.fork && !p.draft && p.ci === "pass" && (p.verdict === "MERGE" || p.approved) && p.mergeable !== "dirty" && p.base === "main";
// Landing soon: ready, or auto-merge on into main with nothing failing or conflicting.
const isLanding = (p) => isReady(p) || (p.autoMerge && !p.fork && !p.draft && p.base === "main" && p.ci !== "fail" && p.mergeable !== "dirty");
// A file that decides whether two branches really collide: not docs and not lockfiles.
const isCode = (f) => !/\.md$/i.test(f) && !/^docs\//.test(f) && !/(^|\/)(Cargo\.lock|package-lock\.json)$/.test(f);
const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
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

// Same stack: a same-repo PR whose branch is pr's base (not main), or whose base is pr's branch.
const inStack = (pr, p) => !pr.fork && !p.fork && ((pr.base !== "main" && p.branch === pr.base) || p.base === pr.branch);

function alpnReport(board, claimsLive) {
  // A child's diff shows its parent's ALPN: it carries the parent's line and does not take the number again.
  const carried = (p) => board.prs.some((q) => q !== p && q.alpn === p.alpn && p.base !== "main" && !p.fork && !q.fork && q.branch === p.base);
  const taken = board.prs.filter((p) => p.alpn && !p.fork && !carried(p)).map((p) => ({ who: p.number, n: p.alpn }));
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
// main, master and HEAD never print: a command that pushes one is not a stack command.
const q = (name) =>
  /^[A-Za-z0-9._\/-]{1,100}$/.test(name) && !name.startsWith("-") && !/^(main|master|head)$/i.test(name)
    ? name
    : "<branch with unusual characters>";

function chainsOf(prs) {
  prs = prs.filter((p) => !p.fork);
  const byBranch = new Map(prs.map((p) => [p.branch, p]));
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

// The merged parent's branch is deleted on merge, but GitHub keeps refs/pull/<P>/head.
const rebaseOnto = (parent, sha, branch) => [
  `git fetch origin pull/${parent}/head`,
  `git rebase --onto origin/main ${sha} ${q(branch)}`,
  `git push --force-with-lease origin ${q(branch)}`,
];
const AFTER_REBASE = "then check the PR's base is main and enable auto-merge";

function analyze(board) {
  const prs = board.prs;
  const me = board.me;
  const mine = me.pr ? me.pr.number : null;
  const others = prs.filter((p) => p.number !== mine);
  const openNums = new Set(prs.map((p) => p.number));

  const byTime = [...board.claims].sort((a, b) => a.at - b.at || a.id - b.id);
  // A PR's wire takes one ALPN number: its later claim on another number replaces its earlier one.
  const isAlpn = (r) => /^audiomosh\/\d{1,6}$/.test(r);
  const superseded = (e, i) =>
    isAlpn(e.resource) && byTime.some((x, j) => j > i && x.kind === "claim" && x.pr === e.pr && x.resource !== e.resource && isAlpn(x.resource));
  // Per resource, the open PRs' claims since its last release, in order: a release names no PR, so it ends them all.
  // The latest of them holds the resource; two or more PRs among them clash. A closed PR's claim never hides an open one.
  const byResource = new Map();
  const latest = new Map();
  byTime.forEach((e, i) => {
    if (superseded(e, i)) return;
    latest.set(e.resource, e);
    if (e.kind === "release") byResource.set(e.resource, []);
    else if (openNums.has(e.pr)) byResource.set(e.resource, [...(byResource.get(e.resource) || []), e]);
    else if (!byResource.has(e.resource)) byResource.set(e.resource, []);
  });
  const claims = {
    open: [...byResource.values()].filter((l) => l.length).map((l) => l[l.length - 1]),
    stale: [...latest.values()].filter((e) => e.kind === "claim" && !openNums.has(e.pr) && !byResource.get(e.resource).length),
    clashes: [],
  };
  for (const [resource, list] of byResource) {
    const prNums = [...new Set(list.map((e) => e.pr))].sort((a, b) => a - b);
    if (prNums.length > 1) claims.clashes.push({ resource, prs: prNums });
  }

  // A PR from a branch this clone pushed is mine: a cloud session can push only its own branch, so while it is open,
  // a branch with no PR can neither stack on it nor open a second PR.
  const own = (p) => !!p && !p.fork && p.branch !== me.branch && me.pushed.includes(p.branch);
  const ownOpen = me.pr ? null : own(prOf(prs, me.parent)) ? prOf(prs, me.parent) : me.branch ? others.find(own) || null : null;

  // My own stack is no overlap: a PR on my branch, the PR my base names, and the parent git found.
  const inMyStack = (p) =>
    !p.fork && ((me.pr ? p.branch === me.pr.base && me.pr.base !== "main" : p.number === me.parent) || (me.branch && me.branch !== "main" && p.base === me.branch));
  const overlaps = others.filter((p) => !inMyStack(p) && !(ownOpen && own(p))).map((p) => ({ pr: p.number, files: shared(me.files, p.files) })).filter((o) => o.files.length);
  const since = me.pr && me.pr.pushedAt ? me.pr.pushedAt : 0;
  const notes = [
    ...(me.pr ? me.pr.notes.filter((n) => n.at > since && n.from !== mine).map((n) => ({ from: n.from, text: n.text, at: n.at })) : []),
    ...(mine ? board.asks.filter((a) => a.pr === mine && a.at > since).map((a) => ({ from: null, text: `ask: ${clean(a.text, 200)}`, at: a.at })) : []),
  ].sort((a, b) => a.at - b.at);

  const order = mergeOrder(prs);
  // Ready PRs, and PRs with auto-merge on that do not conflict: a conflicting one lands only after its own rebase.
  const landing = new Set(prs.filter(isLanding).map((p) => p.number));
  landing.delete(mine);
  const blockers = overlaps.filter((o) => landing.has(o.pr)).map((o) => o.pr);
  const chains = chainsOf(prs);
  const orphans = prs.filter((p) => !p.fork).flatMap((p) => {
    const m = [...board.merged].sort((a, b) => b.at - a.at).find((x) => x.number !== p.number && x.commits.some((c) => p.commits.includes(c)));
    return m ? [{ pr: p.number, parent: m.number, sha: m.sha, branch: p.branch }] : [];
  });
  const closedKids = board.closed.flatMap((c) => {
    const m = board.merged.find((x) => x.branch === c.base && c.at >= x.at && c.at - x.at <= CLOSED_WITHIN_MS);
    return m ? [{ pr: c.number, parent: m.number, parentBranch: m.branch, sha: m.sha, branch: c.branch }] : [];
  });
  const autoWarn = prs.filter((p) => p.autoMerge && p.base !== "main").map((p) => ({ pr: p.number, base: p.base }));
  const actions = [
    ...orphans.slice(0, 5).map((o) => ({ title: `#${o.pr} sits on merged #${o.parent}`, commands: rebaseOnto(o.parent, o.sha, o.branch), note: AFTER_REBASE })),
    ...closedKids.slice(0, 5).map((c) => ({
      title: `#${c.pr} was closed when #${c.parent}'s branch was deleted`,
      commands: [
        `git fetch origin pull/${c.parent}/head`,
        `git push origin ${c.sha}:refs/heads/${q(c.parentBranch)}`,
        `gh api -X PATCH repos/${board.repo}/pulls/${c.pr} -f state=open`,
        `gh api -X PATCH repos/${board.repo}/pulls/${c.pr} -f base=main`,
        ...rebaseOnto(c.parent, c.sha, c.branch).slice(1),
      ],
      note: AFTER_REBASE,
    })),
  ];
  // Stacked: this branch holds the head of an open PR (found by git), or its PR's base is that PR's branch.
  const parentOfBase = () => prs.find((p) => p.branch === me.pr.base && p.number !== mine && !p.fork);
  const parentOpen = ownOpen ? null : me.parent ? prOf(prs, me.parent) : me.pr && me.pr.base !== "main" ? parentOfBase() : null;
  // A branch with no PR and no parent either waits for a PR on its code that is about to land, or stacks on one.
  const noPr = !me.pr && !parentOpen && !ownOpen && me.branch;
  const codeShared = (p) => shared(me.files.filter(isCode), p.files.filter(isCode));
  const codeWait = noPr ? others.filter((p) => landing.has(p.number) && codeShared(p).length).map((p) => p.number).sort((a, b) => a - b) : [];
  const stackOn = noPr && !codeWait.length
    ? others
        .filter((p) => !p.fork && !own(p) && p.mergeable !== "dirty" && p.ci !== "fail")
        .map((p) => ({ pr: p.number, updated: p.updated, files: codeShared(p) }))
        .filter((o) => o.files.length)
        .sort((a, b) => b.files.length - a.files.length || b.updated - a.updated || a.pr - b.pr)[0]
    : null;
  if (stackOn) {
    const target = prOf(prs, stackOn.pr);
    actions.push({
      title: `stack on #${target.number}`,
      commands: [
        `git fetch origin ${q(target.branch)}`,
        `git rebase --onto origin/${q(target.branch)} ${me.base || "<merge-base sha>"} ${q(me.branch)}`,
        `git push --force-with-lease -u origin ${q(me.branch)}`,
        `gh api -X POST repos/${board.repo}/pulls -f base=${q(target.branch)} -f head=${q(me.branch)}` +
          " -f title='type(scope): subject' -F draft=true -F body=@plan.md",
      ],
      note: "plan.md holds the PR body, starting with its ## Plan",
    });
  }
  // The parent rewrote its branch (rebase, force-push) since this PR stacked on it: none of its new commits
  // are in my branch, so git finds no parent. An empty commit list means that call failed: say nothing.
  const baseParent = me.pr && !me.forced && me.pr.base !== "main" && !me.parent ? parentOfBase() : null;
  const rewrote = baseParent && baseParent.commits.length ? baseParent : null;
  if (rewrote) {
    actions.push({
      title: `#${rewrote.number} rewrote its branch since you stacked`,
      commands: [
        `git fetch origin ${q(rewrote.branch)}`,
        `git rebase --fork-point origin/${q(rewrote.branch)} ${q(me.branch)}`,
        `git push --force-with-lease -u origin ${q(me.branch)}`,
      ],
      note: `if git stops on a commit of #${rewrote.number}, run git rebase --skip`,
    });
  }
  const myOrphan = orphans.find((o) => o.pr === mine);
  // The parent pushed again since this branch was stacked: its head is no longer the stack point.
  const moved = parentOpen && me.parent && me.base && parentOpen.sha7 && !me.base.startsWith(parentOpen.sha7);
  if (moved) {
    actions.push({
      title: `#${parentOpen.number} moved since you stacked`,
      commands: [
        `git fetch origin ${q(parentOpen.branch)}`,
        `git rebase --onto origin/${q(parentOpen.branch)} ${me.base} ${q(me.branch)}`,
        `git push --force-with-lease -u origin ${q(me.branch)}`,
      ],
    });
  }
  const keepOff = "when it merges, run inflight for the rebase command; keep auto-merge off until your base is main";
  let advice;
  if (myOrphan) advice = `rebase onto main now: #${myOrphan.parent} merged and your PR still carries its commits; run the commands under ACTIONS`;
  else if (rewrote) advice = `#${rewrote.number} rewrote its branch since you stacked: rebase onto its new head; commands under ACTIONS`;
  else if (moved) advice = `#${parentOpen.number} moved since you stacked: rebase onto its new head; commands under ACTIONS`;
  else if (parentOpen) {
    const openWith = me.pr ? "" : `open your PR with base ${q(parentOpen.branch)}; `;
    advice = `stacked on #${parentOpen.number}: ${openWith}${keepOff}`;
  }
  else if (ownOpen) {
    const b = q(ownOpen.branch);
    advice = `#${ownOpen.number} is your own open PR, and you can push only ${b}: wait until #${ownOpen.number} merges, then restart ${b} from main, move this branch's new commits onto it, and open the next PR`;
  }
  else if (codeWait.length) {
    const one = codeWait.length === 1;
    const names = codeWait.map((n) => `#${n}`).join(", ");
    advice = `wait: ${names} ${one ? "shares" : "share"} your code and ${one ? "is" : "are"} about to land; branch from main after ${one ? "it" : "them"}`;
  } else if (stackOn) advice = `stack on #${stackOn.pr}: you share ${plural(stackOn.files.length, "code file")} with it; commands under ACTIONS`;
  else if (blockers.length) {
    const ranked = [
      ...order.map((o) => o.pr).filter((n) => blockers.includes(n)),
      ...blockers.filter((n) => !order.some((o) => o.pr === n)).sort((a, b) => a - b),
    ];
    const one = blockers.length === 1;
    const names = blockers.sort((a, b) => a - b).map((n) => `#${n}`).join(", ");
    advice = `wait: ${names} ${one ? "shares" : "share"} your files and ${one ? "is" : "are"} about to land; rebase once after #${ranked[ranked.length - 1]}`;
  } else if (me.pr && me.pr.mergeable === "dirty") advice = "rebase now: you conflict with main and nothing that shares your files is about to land";
  else advice = "no rebase needed now";

  return {
    repo: board.repo, main: board.main, branch: me.branch, pr: mine, files: me.files.length, issue: board.issue, warnings: board.warnings,
    prs: prs.map((p) => ({
      number: p.number, title: p.title, branch: p.branch, ageMs: Math.max(0, board.now - p.updated), base: p.base,
      ci: p.ci, failing: p.failing, mergeable: p.mergeable, verdict: p.verdict, draft: p.draft, fork: p.fork,
      alpn: p.alpn, plan: p.plan[0] || "", paths: topPaths(p.files), me: p.number === mine,
    })),
    overlaps, notes, claims, alpn: alpnReport(board, claims.open), order, advice, chains, autoWarn, actions, ownPr: ownOpen ? ownOpen.number : null,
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

// A line wrapped at word boundaries to WIDTH, the continuation lines indented. Nothing is cut: a word
// longer than the room stands alone on its line.
function wrap(prefix, text) {
  const out = [];
  let line = prefix;
  for (const w of text.split(" ").filter(Boolean)) {
    if (line.length + w.length + 1 > WIDTH && line.trim() !== prefix.trim() && line.trim()) {
      out.push(line);
      line = "  ";
    }
    line += (/\S$/.test(line) ? " " : "") + w;
  }
  out.push(line);
  return out;
}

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
  const noPrYet = r.ownPr ? "no PR yet" : "no PR yet: open a draft with a ## Plan";
  o.push(`you: ${r.branch || "no branch"}, ${r.pr ? "PR #" + r.pr : noPrYet}, ${plural(r.files, "file")} changed`);
  for (const w of r.warnings) o.push(`warning: ${w}`);
  if (!r.issue && !r.warnings.some((w) => /issue/i.test(w))) o.push("no coordination issue: claims and asks are off");
  o.push(`OPEN PRS (${r.prs.length})`);
  if (!r.prs.length) o.push("  none");
  for (const p of r.prs.slice(0, MAX_SHOWN)) {
    const failing = p.failing.length ? "(" + p.failing.join(",") + ")" : "";
    const flags = [age(p.ageMs), ...(p.draft ? ["draft"] : []), `ci=${p.ci}${failing}`, `merge=${p.mergeable}`, `verdict=${p.verdict || "-"}`];
    if (p.alpn) flags.push(`alpn=${p.alpn}`);
    if (p.base !== "main") flags.push(`base=${p.base}`);
    const head = `#${p.number}${p.me ? " (you)" : ""}${p.fork ? " (fork)" : ""} `;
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
    ...r.claims.clashes.slice(0, MAX_LIST).map((c) => `  CLASH: ${c.resource} is claimed by ${c.prs.map((n) => "#" + n).join(", ")}`),
  ]);
  const a = r.alpn;
  const diffs = a.taken.map((t) => `${label(t.who)}=${t.n}`).join(" ") || "none";
  const claimed = a.claimed.map((c) => `#${c.pr}=${c.n}`).join(" ") || "none";
  o.push(`ALPN: main ${a.main || "?"}; diffs: ${diffs}; claimed: ${claimed}; next free: audiomosh/${a.next}`);
  for (const c of a.clashes) o.push(`  CLASH: ${c}`);
  section("MERGE ORDER", "no PR is ready", r.order.slice(0, MAX_LIST).map((x, i) => `  ${i + 1}. #${x.pr} (shares files with ${x.shares} open)`));
  const text = o.map((l) => fit(ascii(l)));
  text.push(...wrap("ADVICE: ", ascii(r.advice)));
  if (r.actions.length) {
    text.push("", "ACTIONS");
    for (const a of r.actions) text.push(`  ${ascii(a.title)}`, ...a.commands.map((c) => `    ${ascii(c)}`), ...(a.note ? [`    (${ascii(a.note)})`] : []));
  }
  return text.join("\n") + "\n";
}

// The CI comment: PR numbers, shared paths and ALPN numbers only. No title, branch, login or path
// from the machine that ran it. A path outside the safe charset is not printed.
function renderComment(board, prNumber) {
  const pr = board.prs.find((p) => p.number === prNumber);
  const o = [MARKER];
  const safe = (f) => SAFE_PATH.test(f);
  const hits = pr
    ? board.prs
        .filter((p) => p.number !== prNumber && !inStack(pr, p))
        .sort((a, b) => a.number - b.number)
        .map((p) => ({ n: p.number, files: shared(pr.files, p.files).filter(safe) }))
        .filter((h) => h.files.length)
    : [];
  const notes = [];
  if (pr && pr.alpn && !pr.baseRewritten) {
    const m = board.main.alpn || 0;
    // A rewritten base makes a PR's diff read against old main, so it shows ALPNs it does not take; so does my own stack.
    const taken = board.prs.filter((p) => p.number !== prNumber && p.alpn && !p.fork && !p.baseRewritten && !inStack(pr, p));
    const clash = taken.filter((p) => p.alpn === pr.alpn).sort((a, b) => a.number - b.number).map((p) => `#${p.number}`);
    const again = 'Run inflight for the next free number, and claim it on the "In-flight work" issue.';
    if (pr.alpn <= m) notes.push(`This PR takes \`audiomosh/${pr.alpn}\`, but main already has \`audiomosh/${m}\`. ${again}`);
    else if (clash.length) {
      notes.push(`This PR takes \`audiomosh/${pr.alpn}\`, which ${clash.join(", ")} also ${clash.length > 1 ? "take" : "takes"}. ${again}`);
    }
    else notes.push(`This PR takes \`audiomosh/${pr.alpn}\`. No other open PR takes it. Claims on the "In-flight work" issue are not checked here.`);
  }
  const at = pr && pr.sha7 ? ` at \`${pr.sha7}\`` : "";
  if (pr && pr.baseRewritten) {
    const parent = board.prs.find((p) => p.branch === pr.base && p.number !== prNumber && !p.fork);
    const who = parent ? `The PR this one is stacked on (#${parent.number}) rewrote its branch` : "Its base branch was rewritten";
    o.push(`${who}, so this PR's overlaps cannot be read. Rebase onto its new head: run inflight for the commands.`);
    if (at) o.push(`Checked${at}.`);
  } else if (!hits.length) o.push(`No overlaps${at}.`);
  else {
    o.push(`Overlaps${at}: other open PRs change the same files.`, "");
    for (const h of hits.slice(0, 30)) {
      const more = h.files.length > 10 ? ` and ${h.files.length - 10} more` : "";
      o.push(`- #${h.n}: ${h.files.slice(0, 10).map((f) => `\`${f}\``).join(", ")}${more}`);
    }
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
    else if (a === "--dry-run") o.dryRun = true;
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

// The CI comment. A warning goes to stderr. When the PR's own head or diff could not be read, nothing
// is posted and the exit is 1: the last good comment stays, and the job shows red.
async function commentVerb(opts, deps = fetchLayer, io = { out: process.stdout, err: process.stderr }) {
  const repo = process.env.INFLIGHT_REPO || "";
  const pr = opts.pr || Number(process.env.INFLIGHT_PR || 0);
  if (!REPO_RE.test(repo) || !pr) throw new Error("set INFLIGHT_REPO=owner/name and INFLIGHT_PR=<number>");
  const raw = await deps.fetchForComment(repo, { prNumber: pr });
  for (const w of Array.isArray(raw.warnings) ? raw.warnings : []) io.err.write(`warning: ${ascii(clean(w, 200))}\n`);
  const failed = Array.isArray(raw.failed) && raw.failed.includes(pr);
  if (failed || raw.open === false) {
    const why = failed ? "could not read its head or diff" : "it is not in the list of open PRs";
    io.err.write(`inflight: #${pr}: ${why}; not posting\n`);
    return 1;
  }
  const board = parseBoard({ ...raw, me: { pr } });
  const body = renderComment(board, pr);
  const did = await deps.postComment(repo, pr, body, MARKER, { dry: opts.dryRun });
  if (opts.dryRun) io.out.write(`would ${did} on #${pr}, ${fetchLayer.stats.gh} gh api calls so far (+1 to write)\n${body}`);
  return 0;
}

async function main(argv) {
  try {
    const opts = parseArgs(argv);
    if (opts.verb === "comment") return await commentVerb(opts);
    let raw;
    if (opts.from) {
      if (fs.statSync(opts.from).size > 64 << 20) throw new Error("fixture is over 64 MiB");
      raw = JSON.parse(fs.readFileSync(opts.from, "utf8"));
      if (opts.pr && isObj(raw)) raw.me = { ...(isObj(raw.me) ? raw.me : {}), pr: opts.pr };
    } else raw = await fetchLayer.fetchRaw(opts);
    if (opts.save) fs.writeFileSync(opts.save, JSON.stringify(raw, null, 1));
    const report = analyze(parseBoard(raw));
    process.stdout.write(opts.json ? JSON.stringify(report, null, 1) + "\n" : render(report));
    return 0;
  } catch (e) {
    process.stderr.write(`inflight: ${ascii(clean(e && e.message, 300))}\n`);
    return 1;
  }
}

module.exports = {
  commentVerb, fetchRaw: fetchLayer.fetchRaw, parseBoard, analyze, render, renderComment, main, parseArgs,
  repoFromRemote: fetchLayer.repoFromRemote, alpnFromPatch, clean, MARKER, LIM,
};

if (require.main === module) main(process.argv.slice(2)).then((code) => (process.exitCode = code));
