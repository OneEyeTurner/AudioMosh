// What the changes job of ci.yml decides. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { designOnly, touchesMac } = require("../changes.cjs");

const SCRIPT = path.join(__dirname, "..", "changes.cjs");
const CI = path.join(__dirname, "..", "..", "workflows", "ci.yml");

// The `run:` script of the changes job's diff step, as GitHub runs it.
function diffStep() {
  const lines = fs.readFileSync(CI, "utf8").split("\n");
  const id = lines.findIndex((l) => l.trim() === "id: diff");
  const run = lines.findIndex((l, i) => i > id && l.trim() === "run: |");
  const indent = (l) => l.length - l.trimStart().length;
  const body = [];
  for (const l of lines.slice(run + 1)) {
    if (l.trim() && indent(l) <= indent(lines[run])) break;
    body.push(l);
  }
  const pad = Math.min(...body.filter((l) => l.trim()).map(indent));
  return body.map((l) => l.slice(pad)).join("\n");
}

// A checkout as the changes job sees it: a merge commit whose first parent is the base branch,
// holding `base`, and whose second is the PR's head, holding `pr`. Each maps a path to its text.
// Runs the diff step there and returns its exit status and output.
function changesJob(base, pr) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "changes-job-"));
  const repo = path.join(dir, "repo");
  const temp = path.join(dir, "temp");
  fs.mkdirSync(repo);
  fs.mkdirSync(temp);
  const env = {
    PATH: process.env.PATH,
    HOME: dir,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@example.com",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@example.com",
    RUNNER_TEMP: temp,
    GITHUB_OUTPUT: path.join(temp, "output"),
  };
  const git = (...args) => {
    const r = spawnSync("git", args, { cwd: repo, env, encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
  };
  const write = (files) => {
    for (const [p, text] of Object.entries(files)) {
      fs.mkdirSync(path.dirname(path.join(repo, p)), { recursive: true });
      fs.writeFileSync(path.join(repo, p), text);
    }
    git("add", "-A");
  };
  git("init", "-q", "-b", "main");
  write({ "README.md": "base\n", ...base });
  git("commit", "-q", "-m", "base");
  git("checkout", "-q", "-b", "pr");
  write(pr);
  git("commit", "-q", "-m", "pr");
  git("checkout", "-q", "main");
  git("merge", "-q", "--no-ff", "-m", "merge", "pr");
  const r = spawnSync("bash", ["-e", "-c", diffStep()], { cwd: repo, env, encoding: "utf8" });
  const output = fs.existsSync(env.GITHUB_OUTPUT) ? fs.readFileSync(env.GITHUB_OUTPUT, "utf8") : "";
  fs.rmSync(dir, { recursive: true, force: true });
  return { status: r.status, output };
}

test("only a PR whose every file is under docs/design/ skips the heavy jobs", () => {
  assert.equal(designOnly(["docs/design/a.md", "docs/design/proposals/x/index.html"]), true);
  const code = [
    [],
    ["docs/design/a.md", "crates/mosh-core/src/room.rs"],
    ["docs/designs/a.md"],
    ["docs/design"],
    ["x/docs/design/a.md"],
    ["docs/releasing.md"],
    [".github/workflows/ci.yml"],
    [".github/scripts/changes.cjs"],
  ];
  for (const paths of code) assert.equal(designOnly(paths), false, JSON.stringify(paths));
});

test("a PR is tested on macOS when it changes code only macOS builds", () => {
  const mac = [
    "crates/mosh-audio/src/capture/macos/hal.rs",
    "crates/mosh-audio/src/control/macos.rs",
    "crates/mosh-audio/src/control/apple.rs",
    "crates/mosh-audio/src/playing/osa.rs",
    "app/src-tauri/Info.plist",
    "app/src-tauri/tauri.macos.conf.json",
  ];
  for (const p of mac) assert.equal(touchesMac(["docs/releasing.md", p]), true, p);
  const other = [
    "crates/mosh-audio/src/capture/windows.rs",
    "crates/mosh-audio/src/control/mod.rs",
    "crates/mosh-core/src/mosaic.rs",
    "app/src/lib/Pineapple.svelte",
    ".github/workflows/ci.yml",
  ];
  for (const p of other) assert.equal(touchesMac([p]), false, p);
  assert.equal(touchesMac([]), false);
  // A file that holds macOS-only code counts whatever its path, as git grep lists it.
  assert.equal(touchesMac(["app/src-tauri/src/main.rs"], ["app/src-tauri/src/main.rs"]), true);
  assert.equal(touchesMac(["app/src-tauri/src/lib.rs"], ["app/src-tauri/src/main.rs"]), false);
});

test("the CLI reads the NUL-separated list that git diff -z writes", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "changes-"));
  const run = (paths) => {
    const file = path.join(dir, "changed.txt");
    fs.writeFileSync(file, paths.map((p) => `${p}\0`).join(""));
    return spawnSync(process.execPath, [SCRIPT, file], { encoding: "utf8" });
  };
  assert.equal(run(["docs/design/a.md", "docs/design/b c.md"]).stdout, "code=false\nmac=false\n");
  assert.equal(run(["docs/design/a.md", "crates/mosh-core/src/room.rs"]).stdout, "code=true\nmac=false\n");
  assert.equal(run([]).stdout, "code=true\nmac=false\n");
  const missing = spawnSync(process.execPath, [SCRIPT, path.join(dir, "none.txt")], { encoding: "utf8" });
  fs.rmSync(dir, { recursive: true, force: true });
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, "");
});

test("the changes job decides by the base branch's rule, not the PR's", () => {
  const rule = { ".github/scripts/changes.cjs": fs.readFileSync(SCRIPT, "utf8") };
  // A PR that rewrites the rule to skip everything, and changes code beside it, runs every job.
  const skip = { ".github/scripts/changes.cjs": 'console.log("code=false");\n', "crates/x.rs": "fn x() {}\n" };
  assert.deepEqual(changesJob(rule, skip), { status: 0, output: "code=true\nmac=false\n" });
  // So does a PR that edits only the rule: its edit decides from the next PR on.
  assert.deepEqual(changesJob(rule, { ".github/scripts/changes.cjs": skip[".github/scripts/changes.cjs"] }), { status: 0, output: "code=true\nmac=false\n" });
  // A PR that changes only docs/design/ still skips the heavy jobs.
  assert.deepEqual(changesJob(rule, { "docs/design/a.md": "a\n" }), { status: 0, output: "code=false\nmac=false\n" });
  // A PR that changes a file with macOS-only code is tested on macOS: code it adds, code that was
  // there, and code it takes out. A file beside such a file is not.
  const cfg = '#[cfg(target_os = "macos")]\nfn mac() {}\n';
  const base = { ...rule, "crates/a/src/lib.rs": cfg, "crates/a/src/other.rs": "fn o() {}\n" };
  assert.deepEqual(changesJob(base, { "crates/a/src/lib.rs": cfg + "fn more() {}\n" }), { status: 0, output: "code=true\nmac=true\n" });
  assert.deepEqual(changesJob(base, { "crates/a/src/lib.rs": "fn plain() {}\n" }), { status: 0, output: "code=true\nmac=true\n" });
  assert.deepEqual(changesJob(base, { "crates/a/src/new file.rs": cfg }), { status: 0, output: "code=true\nmac=true\n" });
  assert.deepEqual(changesJob(base, { "crates/a/src/other.rs": "fn p() {}\n" }), { status: 0, output: "code=true\nmac=false\n" });
  // A base with no rule fails the job, so every job runs.
  const none = changesJob({}, { "docs/design/a.md": "a\n", ...rule });
  assert.notEqual(none.status, 0);
  assert.equal(none.output, "");
});
