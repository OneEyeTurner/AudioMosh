"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const inflight = require("../scripts/inflight.cjs");

const SCRIPT = path.join(__dirname, "..", "scripts", "inflight.cjs");
const FIX = path.join(__dirname, "fixtures");
const load = (name) => JSON.parse(fs.readFileSync(path.join(FIX, name + ".json"), "utf8"));
const run = (raw) => {
  const board = inflight.parseBoard(raw);
  const report = inflight.analyze(board);
  return { board, report, text: inflight.render(report) };
};
const prOf = (board, n) => board.prs.find((p) => p.number === n);
const wire = (n) => `pub const ALPN: &[u8] = b"audiomosh/${n}";\n`;
const comment = (id, at, body, o = {}) => ({ id, created_at: at, author_association: o.assoc || "OWNER", user: { type: o.type || "User", login: "u" }, body });
// A minimal ready-or-not PR.
const mk = (number, o = {}) => ({
  number, title: `t${number}`, draft: !!o.draft, updated_at: "2026-12-08T10:00:00Z", body: o.body === undefined ? "## Verification\nMERGE\n" : o.body,
  auto_merge: o.auto ? {} : null, base: { ref: o.base || "main" }, commits: (o.commits || []).map((sha) => ({ sha })), head: { ref: `b${number}`, sha: "a".repeat(40), repo: { full_name: "o/r" } },
  files: (o.files || []).map((filename) => ({ filename })).concat(o.alpn ? [{ filename: "w.rs", patch: `+pub const ALPN: &[u8] = b"audiomosh/${o.alpn}";` }] : []),
  detail: { mergeable_state: o.state || "clean" }, checks: [{ name: "x", status: "completed", conclusion: o.ci || "success" }], reviews: [],
  ...(o.extra || {}),
});
const raw = (pulls, extra = {}) => ({ repo: "o/r", now: "2026-12-08T12:00:00Z", main: { sha: "c".repeat(40), wire: wire(9) }, pulls, issue: null, me: { branch: null, files: [], alpn: null, pr: null }, ...extra });

test("verdict: last whole word MERGE or CHANGES in ## Verification, fences and comments do not count", () => {
  const body = (v) => `## Why\nMERGE\n## Verification\n${v}\n## Next\nCHANGES\n`;
  const verdict = (b) => prOf(inflight.parseBoard(raw([mk(1, { body: b })])), 1).verdict;
  assert.equal(verdict(body("MERGE")), "MERGE");
  assert.equal(verdict(body("CHANGES then MERGE")), "MERGE");
  assert.equal(verdict(body("MERGE then CHANGES")), "CHANGES");
  assert.equal(verdict(body("MERGEABLE UNMERGED")), null);
  assert.equal(verdict(body("```\nMERGE\n```")), null);
  assert.equal(verdict(body("<!--\nMERGE\n-->")), null);
  assert.equal(verdict(body("<!-- MERGE -->")), null);
  assert.equal(verdict("```\n## Verification\nMERGE\n```\n"), null);
  assert.equal(verdict("<!--\n## Verification\n-->\nMERGE\n"), null);
  assert.equal(verdict("### Verification\nMERGE"), null);
});

test("plan: first two lines of ## Plan, else ## Scope, outside fences and comments", () => {
  const plan = (b) => prOf(inflight.parseBoard(raw([mk(1, { body: b })])), 1).plan;
  assert.deepEqual(plan("## Plan\none\ntwo\nthree\n## Scope\nno"), ["one", "two"]);
  assert.deepEqual(plan("## Scope\nonly scope\n"), ["only scope"]);
  assert.deepEqual(plan("```\n## Plan\nfake\n```\n## Scope\nreal\n"), ["real"]);
  assert.deepEqual(plan("<!--\n## Plan\nfake\n-->\n## Scope\nreal\n"), ["real"]);
  assert.deepEqual(plan("no headings"), []);
  assert.deepEqual(plan("## Plan\n<!-- what you will do -->\n## Scope\nreal scope\n"), ["real scope"]);
});

test("ci: only the latest run of each check name counts", () => {
  const ci = (checks) => prOf(inflight.parseBoard(raw([{ ...mk(1), checks }])), 1);
  const run = (id, name, conclusion, status = "completed") => ({ id, name, status, conclusion });
  const ok = ci([run(1, "show-and-tell", "cancelled"), run(2, "show-and-tell", "failure"), run(3, "show-and-tell", "success"), run(4, "test", "success")]);
  assert.equal(ok.ci, "pass");
  assert.deepEqual(ok.failing, []);
  const order = ci([run(3, "show-and-tell", "success"), run(1, "show-and-tell", "cancelled")]);
  assert.equal(order.ci, "pass");
  const bad = ci([run(1, "show-and-tell", "success"), run(2, "show-and-tell", "failure")]);
  assert.equal(bad.ci, "fail");
  assert.deepEqual(bad.failing, ["show-and-tell"]);
});

test("ALPN: three PRs on one number print one clash line", () => {
  const a = run(raw([mk(88, { alpn: 10 }), mk(81, { alpn: 10 }), mk(87, { alpn: 10 })])).report.alpn;
  assert.deepEqual(a.clashes, ["audiomosh/10 is taken by #81, #87, #88"]);
  const both = raw([mk(1, { alpn: 11 }), mk(2, { alpn: 11 })], { issue: { number: 5, comments: [comment(1, "2026-12-08T09:00:00Z", "claim: audiomosh/11 until #3")] } });
  assert.equal(new Set(run(both).report.alpn.clashes).size, run(both).report.alpn.clashes.length);
});

test("report: two lines per PR, empty sections on one line", () => {
  const { text } = run(raw([mk(1, { files: ["a/b/c"], base: "x", body: "## Plan\nmy plan\n" }), mk(2)]));
  assert.match(text, /^#1 t1 2h ci=pass merge=clean verdict=- base=x$/m);
  assert.match(text, /^ {4}b1: a\/b\(1\) \| my plan$/m);
  assert.match(text, /^STACKS: none$/m);
  assert.match(text, /^OVERLAPS WITH YOU: none$/m);
  assert.match(text, /^NOTES FOR YOU: none$/m);
});

test("overlap lists the shared files of other open PRs, and nothing for the same PR", () => {
  const { report } = run(load("board"));
  assert.deepEqual(report.overlaps.map((o) => [o.pr, o.files]), [[11, ["app/src/A.svelte"]], [12, ["app/src/B.svelte"]], [14, ["app/src/A.svelte"]]]);
  assert.match(inflight.render(report), /#11 shares 1: app\/src\/A\.svelte/);
});

test("notes: after the push, from-signature, no self-notes, bots or untrusted authors", () => {
  const { report } = run(load("board"));
  assert.deepEqual(report.notes.map((n) => [n.from, n.text]), [[11, "please rebase after me"], [null, "a plain note"], [null, "ask: which crate owns the stage rules?"]]);
});

test("claims: latest per resource wins, release ends one, closed PR is stale, untrusted author ignored", () => {
  const { report } = run(load("board"));
  assert.deepEqual(report.claims.open.map((c) => [c.resource, c.pr]), [["audiomosh/11", 12]]);
  assert.deepEqual(report.claims.stale.map((c) => [c.resource, c.pr]), [["old thing", 99]]);
  assert.ok(!JSON.stringify(report).includes("audiomosh/30"));
  const r = load("board");
  r.issue.comments.push(comment(50, "2026-12-08T11:00:00Z", "claim: app/src/B.svelte until #11"), comment(51, "2026-12-08T11:00:00Z", "release: app/src/B.svelte"));
  assert.ok(!inflight.analyze(inflight.parseBoard(r)).claims.open.some((c) => c.resource === "app/src/B.svelte"));
});

test("a claim line in a PR body or a PR comment is not a claim", () => {
  const { report } = run(load("hostile"));
  assert.ok(!report.claims.open.some((c) => c.resource === "app/src/A.svelte"));
  const r = raw([mk(1, { extra: { comments: [comment(1, "2026-12-08T11:00:00Z", "claim: x until #1")] } })]);
  assert.equal(inflight.parseBoard(r).claims.length, 0);
});

test("ALPN: diffs and claims set the next free number; clashes are named", () => {
  const a = run(load("board")).report.alpn;
  assert.equal(a.main, 9);
  assert.deepEqual(a.taken, [{ who: 11, n: 10 }, { who: 12, n: 10 }]);
  assert.equal(a.next, 12);
  assert.deepEqual(a.clashes, ["audiomosh/10 is taken by #11, #12"]);
  const low = run(raw([mk(1, { alpn: 9 }), mk(2, { alpn: 4 })])).report.alpn;
  assert.equal(low.next, 10);
  assert.equal(low.clashes.length, 2);
  assert.match(low.clashes[0], /main has audiomosh\/9/);
  const none = run(raw([mk(1)])).report.alpn;
  assert.equal(none.next, 10);
  assert.deepEqual(none.clashes, []);
  const claimed = raw([mk(1, { alpn: 11 }), mk(2)], { issue: { number: 5, comments: [comment(1, "2026-12-08T09:00:00Z", "claim: audiomosh/11 until #2"), comment(2, "2026-12-08T09:00:00Z", "claim: audiomosh/10 until #1")] } });
  const c = run(claimed).report.alpn;
  assert.equal(c.next, 12);
  assert.deepEqual(c.clashes, ["#1 takes audiomosh/11, claimed by #2"]);
});

test("ALPN: only ALPN constants in added lines count", () => {
  const p = mk(1);
  p.files = [{ filename: "a.rs", patch: '-pub const ALPN: &[u8] = b"audiomosh/20";\n+const OLD: &[u8] = b"audiomosh/30";\n+pub const ALPN: &[u8] = b"audiomosh/11";' }];
  assert.equal(prOf(inflight.parseBoard(raw([p])), 1).alpn, 11);
  assert.equal(inflight.alpnFromPatch('+++ b/ALPN b"audiomosh/12"\n-let ALPN = b"audiomosh/13";'), null);
});

test("merge order: fewest overlaps first, ties by number, non-ready PRs left out", () => {
  const prs = [
    mk(5, { files: ["a", "b"] }), mk(3, { files: ["b", "c"] }), mk(4, { files: ["z"] }),
    mk(6, { files: ["a"], draft: true }), mk(7, { files: ["q"], state: "dirty" }), mk(8, { files: ["r"], ci: "failure" }), mk(9, { files: ["s"], body: "" }),
  ];
  const { report } = run(raw(prs));
  assert.deepEqual(report.order.map((o) => [o.pr, o.shares]), [[4, 0], [3, 1], [5, 1]]);
});

test("advice: wait for the last blocker, rebase now, or no rebase", () => {
  const me = (files, state) => mk(1, { files, state, body: "" });
  const advice = (pulls, issueless = {}) => run(raw(pulls, { me: { pr: 1 } })).report.advice;
  const wait = advice([me(["a", "b"]), mk(2, { files: ["a"] }), mk(3, { files: ["b"] }), mk(4, { files: ["a", "b"], ci: "failure" })]);
  assert.match(wait, /^wait: #2, #3 share your files and are about to land; rebase once after #\d$/);
  assert.match(wait, /after #3$/);
  assert.match(advice([me(["a"]), mk(2, { files: ["a"], draft: true, auto: true })]), /^wait: #2 shares your files and is about to land; rebase once after #2$/);
  // Auto-merge on a conflicting PR waits for its own rebase, so it is not about to land.
  assert.equal(advice([me(["a"]), mk(2, { files: ["a"], state: "dirty", auto: true })]), "no rebase needed now");
  assert.match(advice([me(["a"], "dirty"), mk(2, { files: ["z"] })]), /^rebase now:/);
  assert.match(advice([me(["a"], "dirty"), mk(2, { files: ["a"], ci: "failure" })]), /^rebase now:/);
  assert.equal(advice([me(["a"]), mk(2, { files: ["z"] })]), "no rebase needed now");
});

test("a branch with no PR uses its local files and ALPN", () => {
  const { report, text } = run(load("no-pr"));
  assert.equal(report.pr, null);
  assert.match(text, /scratch, no PR yet: open a draft with a ## Plan, 2 files changed/);
  assert.deepEqual(report.overlaps.map((o) => o.pr), [12]);
  assert.deepEqual(report.alpn.taken.at(-1), { who: "you", n: 12 });
  assert.equal(report.alpn.next, 13);
});

test("a PR on a fork is not mine, a missing issue is not an error", () => {
  const p = mk(1);
  p.head.repo.full_name = "x/r";
  const board = inflight.parseBoard(raw([p], { me: { branch: "b1", files: [] } }));
  assert.equal(board.me.pr, null);
  assert.equal(prOf(board, 1).fork, true);
  assert.match(run(raw([mk(1)])).text, /no coordination issue/);
});

test("malformed input drops items and never throws", () => {
  for (const bad of [null, 7, "x", [], { pulls: "no" }, { pulls: [null, 3, {}, { number: "1" }, mk(2)], issue: 5, me: [] }, { pulls: [{ ...mk(3), files: [null, { filename: 4 }, "x"], checks: "no", body: 9, title: {} }] }]) {
    assert.doesNotThrow(() => run(bad));
  }
  assert.deepEqual(inflight.parseBoard({ pulls: [null, 3, {}, mk(2)] }).prs.map((p) => p.number), [2]);
});

test("hostile text: escapes, controls and bidi are gone, output is ASCII and bounded", () => {
  const { text, report } = run(load("hostile"));
  const out = text + JSON.stringify(report);
  assert.doesNotMatch(text, /[^\x20-\x7e\n]/);
  assert.ok(!out.includes("\u001b") && !out.includes("‮") && !out.includes("\u0007") && !out.includes("\u0085"));
  assert.ok(!out.includes("red\u001b"));
  assert.match(text, /\$\(rm -rf ~\)/);
  assert.ok(text.split("\n").every((l) => l.length <= 120));
});

test("a huge body and comment stay under the caps, fast", () => {
  const huge = "x".repeat(70000) + "\n".repeat(100000) + "\u001b[31m".repeat(50000);
  const lines = "claim: a until #1\n".repeat(100000);
  const p = mk(1, { body: huge + "\n## Plan\nlate\n", extra: { comments: [comment(1, "2026-12-08T11:00:00Z", huge), ...Array.from({ length: 5000 }, (_, i) => comment(i + 2, "2026-12-08T11:00:00Z", "from #2: hi"))] } });
  p.files = Array.from({ length: 5000 }, (_, i) => ({ filename: `f${i}`, patch: undefined }));
  const t0 = Date.now();
  const r = run({ ...raw(Array.from({ length: 400 }, (_, i) => (i < 3 ? { ...p, number: i + 1 } : mk(i + 1))), { me: { pr: 1 }, issue: { number: 2, comments: [comment(1, "2026-12-08T11:00:00Z", lines)] } }) });
  assert.ok(Date.now() - t0 < 1000, `took ${Date.now() - t0}ms`);
  assert.equal(r.board.prs.length, inflight.LIM.prs);
  assert.equal(r.board.prs[0].files.length, inflight.LIM.files);
  assert.equal(r.board.prs[0].notes.length, inflight.LIM.comments);
  assert.deepEqual(r.board.prs[0].plan, []);
  assert.doesNotMatch(r.text, /[\u0000-\u0009\u000b-\u001f\u007f-￿]/);
  assert.ok(r.text.split("\n").length < 200);
  const long = prOf(inflight.parseBoard(raw([mk(1, { body: "## Plan\n" + "y".repeat(5000) })])), 1);
  assert.equal(long.plan[0].length, inflight.LIM.line);
  assert.equal(inflight.parseBoard(raw([{ ...mk(1), title: "t".repeat(999) }])).prs[0].title.length, inflight.LIM.title);
});

test("renderComment: PR numbers and safe paths only", () => {
  const board = inflight.parseBoard(load("hostile"));
  const md = inflight.renderComment(board, 10);
  assert.ok(md.startsWith(inflight.MARKER));
  assert.match(md, /#11: `app\/src\/A\.svelte`/);
  assert.match(md, /Overlaps at `aaaaaaa`/);
  for (const bad of ["rm -rf", "title 12", "branch-12", "owner", "/home", "evil", "\u001b"]) assert.ok(!md.includes(bad), bad);
  const clash = inflight.renderComment(inflight.parseBoard(load("board")), 11);
  assert.match(clash, /takes `audiomosh\/10`, which #12 also takes. Next free: `audiomosh\/11`/);
  assert.ok(!clash.includes("title 1"));
  const quiet = inflight.renderComment(inflight.parseBoard(raw([mk(1, { files: ["a"] }), mk(2, { files: ["b"] })])), 1);
  assert.match(quiet, /No overlaps at `aaaaaaa`/);
  assert.match(quiet, /inflight\.cjs/);
  assert.match(inflight.renderComment(board, 10), /comment that starts with `from #10:`, or stack on one of them/);
  assert.doesNotMatch(quiet, /from #/);
  const three = inflight.renderComment(inflight.parseBoard(raw([mk(5, { alpn: 12, files: ["f"] }), mk(88, { alpn: 12, files: ["f"] }), mk(81, { alpn: 12, files: ["f"] })])), 5);
  assert.match(three, /which #81, #88 also take\. Next free/);
  assert.ok(three.indexOf("- #81:") < three.indexOf("- #88:"));
});

test("renderComment drops paths outside the safe charset", () => {
  const board = inflight.parseBoard(raw([mk(1, { files: ["a b", "ok/f.rs", "`x`"] }), mk(2, { files: ["a b", "ok/f.rs", "`x`"] })]));
  const md = inflight.renderComment(board, 1);
  assert.match(md, /#2: `ok\/f\.rs`$/m);
  assert.ok(!md.includes("a b"));
});

test("repoFromRemote parses strictly", () => {
  assert.equal(inflight.repoFromRemote("https://github.com/OneEyeTurner/AudioMosh"), "OneEyeTurner/AudioMosh");
  assert.equal(inflight.repoFromRemote("git@github.com:o/r.git\n"), "o/r");
  assert.equal(inflight.repoFromRemote("https://evil.com/o/r"), null);
  assert.equal(inflight.repoFromRemote("https://github.com/o/r;rm"), null);
});

const stack = () => load("stack");
const adviceFor = (raw2, pr) => run({ ...raw2, me: { ...raw2.me, pr } }).report.advice;

test("stacks: chains print root to leaf, and auto-merge on a non-main base is flagged", () => {
  const { report, text } = run(stack());
  assert.deepEqual(report.chains, [[20, 21, 22], [20, 24]]);
  assert.match(text, /#20 <- #21 <- #22\n/);
  assert.deepEqual(report.autoWarn, [{ pr: 24, base: "branch-20" }]);
  assert.match(text, /WARN: #24 has auto-merge on but its base is branch-20, not main/);
});

test("ready needs base main", () => {
  const { report } = run(stack());
  assert.deepEqual(report.order.map((o) => o.pr), [23, 20]);
});

test("orphan: a PR that carries a merged PR's head gets the exact rebase --onto command", () => {
  const { report, text } = run(stack());
  const o = report.actions.find((a) => a.title.startsWith("#23"));
  assert.deepEqual(o.commands.slice(0, 2), ["git rebase --onto origin/main " + "1".repeat(40) + " branch-23", "git push --force-with-lease origin branch-23"]);
  assert.match(text, /ACTIONS/);
  assert.match(adviceFor(stack(), 23), /^rebase onto main now: #19 merged/);
});

test("closed child: recovery steps in order, only for a close at or after the merge", () => {
  const { report } = run(stack());
  const c = report.actions.filter((a) => a.title.startsWith("#18"));
  assert.equal(c.length, 1);
  assert.deepEqual(c[0].commands.slice(0, 4), [
    `git push origin ${"1".repeat(40)}:refs/heads/branch-19`,
    "gh api -X PATCH repos/o/r/pulls/18 -f state=open",
    "gh api -X PATCH repos/o/r/pulls/18 -f base=main",
    `git rebase --onto origin/main ${"1".repeat(40)} branch-18`,
  ]);
  assert.ok(!report.actions.some((a) => a.title.startsWith("#17")));
  assert.ok(c[0].commands.every((x) => !/\bgh pr\b|gh issue/.test(x)));
});

test("advice: stacked on an open parent, stack on #N for a branch with no PR, then the old rules", () => {
  assert.match(adviceFor(stack(), 22), /^stacked on #21: when it merges, run inflight for the rebase command; keep auto-merge off until your base is main$/);
  const nopr = load("no-pr");
  const { report } = run(nopr);
  assert.match(report.advice, /^stack on #12:/);
  assert.deepEqual(report.actions.at(-1).commands.slice(0, 2), ["git fetch origin branch-12", "git rebase --onto origin/branch-12 <merge-base sha> scratch"]);
  nopr.me.base = "7".repeat(40);
  assert.ok(run(nopr).report.actions.at(-1).commands[1].includes("7".repeat(40)));
  nopr.me.files = ["only/mine.rs"];
  assert.match(run(nopr).report.advice, /^no rebase needed now$/);
  assert.match(adviceFor(load("board"), 10), /^wait: #11, #12/);
});

test("a branch name with shell characters is never printed in a command", () => {
  const s = stack();
  s.pulls[3].head.ref = "x$(rm -rf ~)";
  const { text, report } = run(s);
  assert.ok(!JSON.stringify(report.actions).includes("rm -rf"));
  assert.match(text, /git rebase --onto origin\/main 1{40} <branch with unusual characters>/);
});

const cli = (...args) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8", timeout: 20000 });

test("CLI: --from prints the report, --json prints the Report, --pr switches the viewpoint", () => {
  const r = cli("--from", path.join(FIX, "board.json"));
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /^inflight o\/r {2}main c77f476 {2}ALPN audiomosh\/9 {2}issue #91\n/);
  assert.match(r.stdout, /ADVICE: wait: #11, #12/);
  assert.ok(r.stdout.split("\n").length < 60);
  const j = cli("--from", path.join(FIX, "board.json"), "--json");
  assert.equal(JSON.parse(j.stdout).alpn.next, 12);
  const as11 = cli("--from", path.join(FIX, "board.json"), "--pr", "11");
  assert.match(as11.stdout, /PR #11/);
  assert.match(as11.stdout, /#10 shares 1/);
});

test("CLI: a bad argument or file exits 1 with one line on stderr", () => {
  for (const args of [["--nope"], ["--pr", "x"], ["--from", path.join(FIX, "missing.json")], ["--from"]]) {
    const r = cli(...args);
    assert.equal(r.status, 1);
    assert.match(r.stderr, /^inflight: [^\n]+\n$/);
  }
});

test("CLI: --save writes the Raw that --from reads back", () => {
  const tmp = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "inflight-test-"));
  try {
    const out = path.join(tmp, "raw.json");
    const a = cli("--from", path.join(FIX, "board.json"), "--save", out);
    const b = cli("--from", out);
    assert.equal(a.stdout, b.stdout);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("CLI: the hostile fixture prints clean ASCII", () => {
  const r = cli("--from", path.join(FIX, "hostile.json"));
  assert.equal(r.status, 0);
  assert.doesNotMatch(r.stdout, /[^\x20-\x7e\n]/);
});
