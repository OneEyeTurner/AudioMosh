// What a failed nightly gate fuzz puts on its issue. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { TITLE } = require("../gate-fuzz.cjs");

const SCRIPT = path.join(__dirname, "..", "gate-fuzz.cjs");
const MODEL = "invite::tests::the_gate_matches_its_model";

const FOUND = `
running 2 tests
test ${MODEL} ... FAILED

failures:

---- ${MODEL} stdout ----
replay with PROPTEST_RNG_SEED=42 PROPTEST_CASES=1000

Test failed: assertion failed: \`(left == right)\`
  left: \`Err(TooManyKnocks)\`,
 right: \`Ok(())\`.
minimal failing input: ops = [
    (0, Crowd(10, 0, 9)),
]

failures:
    ${MODEL}

test result: FAILED. 1 passed; 1 failed; 0 ignored
@@ -11,0 +12 @@
+cc abc123 # shrinks to ops = [(0, Crowd(10, 0, 9))]
`;

// Runs the script with a stand-in for gh that lists `issues` and records its other calls.
function run(log, { issues = [], args = [] } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "gate-fuzz-"));
  const file = path.join(dir, "fuzz.log");
  const calls = path.join(dir, "calls");
  fs.writeFileSync(file, log);
  fs.writeFileSync(path.join(dir, "issues.json"), JSON.stringify(issues));
  fs.writeFileSync(
    path.join(dir, "gh"),
    `#!/bin/sh\nif [ "$2" = list ]; then cat "${dir}/issues.json"; else echo "$@" >"${calls}"; cat >>"${calls}"; fi\n`,
    { mode: 0o755 },
  );
  const r = spawnSync(process.execPath, [SCRIPT, file, ...args], {
    encoding: "utf8",
    env: {
      PATH: `${dir}:${process.env.PATH}`,
      GITHUB_REPOSITORY: "o/r",
      GITHUB_SHA: "0123abcd",
      RUN_URL: "https://example.com/run/1",
      PROPTEST_RNG_SEED: "42",
      PROPTEST_CASES: "1000",
      CARGO_PROFILE_TEST_OPT_LEVEL: "3",
    },
  });
  const posted = fs.existsSync(calls) ? fs.readFileSync(calls, "utf8") : "";
  fs.rmSync(dir, { recursive: true, force: true });
  assert.equal(r.status, 0, r.stderr);
  return { stdout: r.stdout, posted };
}

test("a find opens the issue with all it takes to replay it", () => {
  const { posted } = run(FOUND, { issues: [{ number: 3, title: `${TITLE} again` }] });
  assert.ok(posted.startsWith(`issue create --title ${TITLE} --body-file - --repo o/r\n`), posted);
  for (const part of [
    "Seed: `42`",
    "Cases per property: 1000",
    "Commit: 0123abcd",
    "https://example.com/run/1",
    `PROPTEST_RNG_SEED=42 PROPTEST_CASES=1000 CARGO_PROFILE_TEST_OPT_LEVEL=3 cargo test -p mosh-core --lib ${MODEL} -- --exact`,
    "left: `Err(TooManyKnocks)`",
    "(0, Crowd(10, 0, 9)),",
    "\ncc abc123 # shrinks to",
  ]) {
    assert.ok(posted.includes(part), part);
  }
});

test("a find while the issue is open is a comment on it", () => {
  const issues = [{ number: 9, title: TITLE }, { number: 7, title: TITLE }, { number: 1, title: "Other" }];
  const { posted } = run(FOUND, { issues });
  assert.ok(posted.startsWith("issue comment 7 --body-file - --repo o/r\n"), posted);
});

test("a run that stopped with no failing case still reports its seed", () => {
  const { posted } = run("running 2 tests\ntest x has been running for over 60 seconds\n");
  assert.match(posted, /no failing case/);
  assert.match(posted, /Seed: `42`/);
  assert.match(posted, /running for over 60 seconds/);
});

test("a huge failing input still fits in an issue", () => {
  const { posted } = run(FOUND.replace("(0, Crowd(10, 0, 9)),", "(0, Tick),\n".repeat(20_000)));
  assert.ok(posted.length < 65_536);
  assert.match(posted, /\[cut, the run has the rest\]/);
});

test("a dry run prints the issue and calls nothing", () => {
  const { stdout, posted } = run(FOUND, { args: ["--dry-run"] });
  assert.ok(stdout.startsWith(`${TITLE}\n`));
  assert.equal(posted, "");
});
