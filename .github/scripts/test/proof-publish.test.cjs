// proof.sh publish end to end, against a local bare repo for GitHub and a fake `gh`: a file that a PR
// body links survives a new push and the merge, and an unlinked one is pruned. Needs bash, git and jq.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

const SCRIPTS = path.join(__dirname, "..");
const REPO = "OneEyeTurner/AudioMosh";
const RAW = `https://raw.githubusercontent.com/${REPO}/proof`;
const has = (cmd) => spawnSync("sh", ["-c", `command -v ${cmd}`]).status === 0;

// The fake gh: answers the calls proof.sh makes from state.json, and logs each call.
const FAKE_GH = `#!/usr/bin/env node
const fs = require("fs");
const { spawnSync } = require("child_process");
const file = process.env.FAKE_GH_STATE;
const state = JSON.parse(fs.readFileSync(file, "utf8"));
const args = process.argv.slice(2);
fs.appendFileSync(file + ".log", args.join(" ") + "\\n");
if (args[0] !== "api") process.exit(0);
let jq = null, method = "GET";
for (let i = 2; i < args.length; i++) {
  if (args[i] === "--jq") jq = args[++i];
  else if (args[i] === "-X") method = args[++i];
  else if (args[i] === "-F") { i++; if (method === "GET") method = "POST"; }
}
const [p, q = ""] = args[1].split("?");
const parts = p.split("/");
let out;
// A closed PR closed at closed_at, or long ago, and last updated then.
const pull = (n, pr) => {
  const st = pr.state || "closed";
  const closed_at = st === "closed" ? pr.closed_at || "2026-01-01T00:00:00Z" : null;
  return { number: +n, body: pr.body, head: { sha: pr.head }, state: st, closed_at, updated_at: closed_at || "2026-01-01T00:00:00Z" };
};
if (parts[3] === "pulls" && parts.length === 4) {
  const page = +/(?:^|&)page=([0-9]+)/.exec(q)[1];
  const size = state.pageSize || 100;
  if (/(?:^|&)state=closed(?:&|$)/.test(q)) {
    if (state.listFail) { console.error("gh: Server Error (HTTP 502)"); process.exit(1); }
    out = Object.entries(state.pulls).map(([n, pr]) => pull(n, pr)).filter((pr) => pr.state === "closed")
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at)).slice((page - 1) * size, page * size);
  } else out = Object.entries(state.open).map(([n, body]) => ({ number: +n, body })).slice((page - 1) * size, page * size);
} else if (parts[3] === "pulls") {
  const n = parts[4];
  if ((state.fail || []).includes(n)) { console.error("gh: Server Error (HTTP 502)"); process.exit(1); }
  const pr = state.pulls[n];
  if (!pr) { console.error("gh: Not Found (HTTP 404)"); process.exit(1); }
  out = pull(n, pr);
} else if (parts[3] === "commits") out = { sha: state.main };
else if (parts[3] === "issues" && method === "GET") out = [];
else if (parts[3] === "issues") out = { html_url: "https://example.invalid/comment" };
else { console.error("unexpected call " + args[1]); process.exit(1); }
if (!jq) { process.stdout.write(JSON.stringify(out)); process.exit(0); }
const r = spawnSync("jq", ["-r", jq], { input: JSON.stringify(out), encoding: "utf8" });
process.stdout.write(r.stdout);
process.exit(r.status);
`;

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { encoding: "utf8", ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} exited ${r.status}\n${r.stdout}\n${r.stderr}`);
  return r.stdout;
}

// rig(): a proof job checkout, a bare repo for GitHub and a fake gh, in a temp folder.
function rig() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "proof-publish-"));
  // The proof job's checkout: the scripts in a repo of their own.
  const repo = path.join(tmp, "repo");
  fs.mkdirSync(path.join(repo, ".github/scripts"), { recursive: true });
  for (const f of ["proof.sh", "proof-keep.cjs", "show-and-tell.cjs"]) fs.copyFileSync(path.join(SCRIPTS, f), path.join(repo, ".github/scripts", f));
  run("git", ["init", "-q", repo]);
  // GitHub: a bare repo that the HTTPS URL is rewritten to.
  const remote = path.join(tmp, "remote.git");
  run("git", ["init", "-q", "--bare", remote]);
  const bin = path.join(tmp, "bin");
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, "gh"), FAKE_GH, { mode: 0o755 });
  const stateFile = path.join(tmp, "state.json");
  const state = (st) => fs.writeFileSync(stateFile, JSON.stringify(st));
  const env = (sha, pr) => ({
    ...process.env, PATH: `${bin}:${process.env.PATH}`, FAKE_GH_STATE: stateFile,
    GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: `url.file://${remote}.insteadOf`, GIT_CONFIG_VALUE_0: `https://github.com/${REPO}.git`,
    PROOF_REPO: REPO, PROOF_SHA: sha, PROOF_PR: pr, PROOF_RUN: "https://example.invalid/run",
  });
  const gallery = path.join(repo, "target/verify/proof");
  const publish = (sha, pr) => {
    fs.rmSync(gallery, { recursive: true, force: true });
    fs.mkdirSync(gallery, { recursive: true });
    for (const f of ["a-room.png", "b-bars.png", "c.webm", "comment.md"]) fs.writeFileSync(path.join(gallery, f), sha + f);
    fs.writeFileSync(path.join(gallery, "proof.json"), JSON.stringify({ before: null }));
    return run("bash", [path.join(repo, ".github/scripts/proof.sh"), "publish"], { cwd: repo, env: env(sha, pr) });
  };
  const branch = () => run("git", ["--git-dir", remote, "ls-tree", "-r", "--name-only", "proof"]).split("\n").filter(Boolean).sort();
  const log = () => (fs.existsSync(stateFile + ".log") ? fs.readFileSync(stateFile + ".log", "utf8") : "");
  const show = (p) => run("git", ["--git-dir", remote, "show", `proof:${p}`]);
  return { tmp, state, publish, branch, log, show, clearLog: () => fs.rmSync(stateFile + ".log", { force: true }) };
}
const sha = (c) => c.repeat(40);

test("proof.sh publish keeps linked files through a push and the merge", { skip: !has("jq") || !has("git") }, () => {
  const { tmp, state, publish, branch, log, show, clearLog } = rig();
  const A = "a".repeat(40), B = "b".repeat(40), M = "c".repeat(40), M2 = "d".repeat(40);
  const linked = `## Show and tell\n\n<img src="${RAW}/pr-81/aaaaaaa/b-bars.png" width="400">`;

  // #81's first push publishes its gallery; then its author pastes one image into the body.
  state({ open: { 81: "" }, pulls: { 81: { head: A, body: "", state: "open" } }, main: M });
  publish(A, "81");
  assert.ok(branch().includes("pr-81/aaaaaaa/a-room.png"));

  // A new push: the linked image stays, the rest of the old gallery goes.
  state({ open: { 81: linked }, pulls: { 81: { head: B, body: linked, state: "open" } }, main: M });
  publish(B, "81");
  let files = branch();
  assert.deepEqual(files.filter((p) => p.startsWith("pr-81/aaaaaaa/")), ["pr-81/aaaaaaa/b-bars.png"]);
  assert.ok(files.includes("pr-81/bbbbbbb/a-room.png"));

  // The merge: main publishes, #81 is closed, and its body is read once into KEPT.
  state({ open: {}, pulls: { 81: { head: B, body: linked } }, main: M });
  publish(M, "");
  files = branch();
  assert.deepEqual(files.filter((p) => p.startsWith("pr-81/")), ["pr-81/KEPT", "pr-81/aaaaaaa/b-bars.png"]);
  assert.ok(files.includes("main/ccccccc/a-room.png"));

  // Later publishes read KEPT: the body is not asked for again, even when GitHub would fail.
  clearLog();
  state({ open: {}, pulls: {}, fail: ["81"], main: M2 });
  publish(M2, "");
  assert.ok(!log().includes("pulls/81"));
  assert.deepEqual(branch().filter((p) => p.startsWith("pr-81/")), ["pr-81/KEPT", "pr-81/aaaaaaa/b-bars.png"]);
  assert.equal(show("pr-81/aaaaaaa/b-bars.png"), A + "b-bars.png");
  fs.rmSync(tmp, { recursive: true, force: true });
});

test("a stale open list or an unread body prunes nothing; a gone PR links nothing; pages are all read", { skip: !has("jq") || !has("git") }, () => {
  const { tmp, state, publish, branch, log } = rig();
  // Four PRs publish while open, two per page of the open list.
  const open = { 90: "", 91: "", 92: "", 93: "" };
  const pulls = (st) => Object.fromEntries(["90", "91", "92", "93"].map((n) => [n, { head: sha(n.slice(1)), body: "", state: st[n] || "open" }]));
  state({ open, pageSize: 2, pulls: pulls({}), main: sha("c") });
  for (const n of ["90", "91", "92", "93"]) publish(sha(n.slice(1)), n);
  assert.deepEqual([...new Set(branch().map((p) => p.split("/")[0]))], ["README.md", "pr-90", "pr-91", "pr-92", "pr-93"]);
  // #93 is on page 2. Had the list stopped at page 1, #93 would count as closed and lose its gallery.
  publish(sha("2"), "92");
  assert.ok(branch().includes("pr-93/3333333/a-room.png"));

  // main publishes with a list that misses #90, which is still open: nothing is pruned.
  const before = branch();
  state({ open: { 91: "", 92: "", 93: "" }, pageSize: 2, pulls: pulls({}), main: sha("c") });
  publish(sha("c"), "");
  const after = branch();
  assert.ok(before.every((f) => after.includes(f)), "every file is still there");
  // #91 cannot be read (502): nothing is pruned.
  state({ open: { 92: "", 93: "" }, pageSize: 2, pulls: pulls({ 90: "closed", 91: "closed" }), fail: ["91"], main: sha("d") });
  publish(sha("d"), "");
  assert.ok(branch().includes("pr-90/0000000/a-room.png") && branch().includes("pr-91/1111111/a-room.png"));
  // #91 is gone (404) and #90 is closed: both link nothing and go. The open PRs stay.
  const p = pulls({ 90: "closed" });
  delete p["91"];
  state({ open: { 92: "", 93: "" }, pageSize: 2, pulls: p, main: sha("e") });
  publish(sha("e"), "");
  const left = new Set(branch().map((x) => x.split("/")[0]));
  assert.ok(!left.has("pr-90") && !left.has("pr-91") && left.has("pr-92") && left.has("pr-93"));
  assert.match(log(), /pulls\/91/);
  fs.rmSync(tmp, { recursive: true, force: true });
});

test("a PR merged before its gallery published keeps its declared shots for 48 hours, then what its body links", { skip: !has("jq") || !has("git") }, () => {
  const { tmp, state, publish, branch, log, clearLog } = rig();
  const A = sha("a"), M = sha("c"), M2 = sha("d");
  const ago = (h) => new Date(Date.now() - h * 3600 * 1000).toISOString().replace(/\.[0-9]{3}Z$/, "Z");
  const gallery = (files) => files.filter((p) => p.startsWith("pr-85/aaaaaaa/"));

  // #85 merged 5 minutes ago. Its show block names two shots, and its body has no image yet. Its gallery
  // publishes after the merge.
  const declared = "## Show and tell\n\nThe bars.\n\n```show\nb-bars: the bars at the tone's band\nc.webm: the whole journey\n```\n";
  const kept = ["pr-85/aaaaaaa/b-bars.png", "pr-85/aaaaaaa/c.webm", "pr-85/aaaaaaa/proof.json"];
  state({ open: {}, pulls: { 85: { head: A, body: declared, closed_at: ago(5 / 60) } }, main: M });
  publish(A, "85");
  assert.equal(gallery(branch()).length, 5);
  // main's next publish keeps the declared shots, and writes no KEPT, so the body is read again next
  // time. It reads the body from the list of recently closed PRs, with no call for #85 alone.
  clearLog();
  publish(M, "");
  assert.deepEqual(gallery(branch()), kept);
  assert.ok(!branch().includes("pr-85/KEPT"));
  assert.match(log(), /pulls\?state=closed/);
  assert.ok(!log().includes("pulls/85"));
  // Without the list, #85 is asked for on its own, and keeps the same files.
  clearLog();
  state({ open: {}, pulls: { 85: { head: A, body: declared, closed_at: ago(1) } }, listFail: true, main: M });
  publish(M, "");
  assert.deepEqual(gallery(branch()), kept);
  assert.match(log(), /pulls\/85 /);

  // Its author links one image. Past 48 hours it is off the list, and the publish reads its body once
  // into KEPT.
  const linked = declared + `<img src="${RAW}/pr-85/aaaaaaa/b-bars.png" width="400">`;
  state({ open: {}, pulls: { 85: { head: A, body: linked, closed_at: ago(49) } }, main: M2 });
  publish(M2, "");
  assert.deepEqual(branch().filter((p) => p.startsWith("pr-85/")), ["pr-85/KEPT", "pr-85/aaaaaaa/b-bars.png"]);
  fs.rmSync(tmp, { recursive: true, force: true });
});
