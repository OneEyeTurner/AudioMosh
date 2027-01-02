// gate-fuzz.cjs: puts a failed run of .github/workflows/gate-fuzz.yml on one issue. It comments
// on the open issue titled TITLE, or opens it, with the seed, the failing input and the command
// that replays the run.
//
//   node gate-fuzz.cjs <log of the run> [--dry-run]
//     Reads PROPTEST_RNG_SEED, PROPTEST_CASES, CARGO_PROFILE_TEST_OPT_LEVEL, GITHUB_SHA and
//     RUN_URL, and for gh GITHUB_REPOSITORY and GH_TOKEN. --dry-run prints the issue, and calls
//     nothing.
"use strict";

const fs = require("node:fs");
const { execFileSync } = require("node:child_process");

const TITLE = "Nightly gate fuzz found a failing case";
const REGRESSIONS = "crates/mosh-core/proptest-regressions/invite/tests.txt";
// GitHub refuses a body over 65,536 characters.
const MAX_OUTPUT = 20_000;

const cut = (text) => (text.length > MAX_OUTPUT ? `${text.slice(0, MAX_OUTPUT)}\n[cut, the run has the rest]` : text);
const fence = (text) => `\`\`\`\`text\n${cut(text)}\n\`\`\`\``;

// Each failed test of a `cargo test` log, with what it printed.
function failures(log) {
  const found = [];
  let open = null;
  for (const line of log.split("\n")) {
    const head = /^---- (\S+) stdout ----$/.exec(line);
    if (head) found.push((open = { test: head[1], lines: [] }));
    else if (line === "failures:") open = null;
    else if (open) open.lines.push(line);
  }
  return found.map(({ test, lines }) => ({ test, output: lines.join("\n").trim() }));
}

function report(log, { seed, cases, optLevel, sha, runUrl }) {
  const found = failures(log);
  const filter = found.length === 1 ? `${found[0].test} -- --exact` : "invite::tests";
  const saved = [...log.matchAll(/^\+(cc .*)$/gm)].map((m) => m[1]);
  const parts = [
    found.length > 0
      ? "A random run of the invite gate's property tests found a case where the gate and its test disagree. Either can be wrong."
      : "A random run of the invite gate's property tests failed with no failing case: it ran out of time, crashed or ran no test. The end of its log is below.",
    [`- Seed: \`${seed}\``, `- Cases per property: ${cases}`, `- Commit: ${sha}`, `- Run: ${runUrl}`].join("\n"),
    `Replay the whole run at that commit:\n\n\`\`\`bash\nPROPTEST_RNG_SEED=${seed} PROPTEST_CASES=${cases} CARGO_PROFILE_TEST_OPT_LEVEL=${optLevel} cargo test -p mosh-core --lib ${filter}\n\`\`\``,
  ];
  if (saved.length > 0) {
    parts.push(
      `To replay only the failing case, add this to \`${REGRESSIONS}\` and run \`cargo test -p mosh-core --lib invite::tests\`. Commit it with the fix.\n\n${fence(saved.join("\n"))}`,
    );
  }
  for (const { test, output } of found) parts.push(`\`${test}\`:\n\n${fence(output)}`);
  if (found.length === 0) parts.push(fence(log.trim().split("\n").slice(-40).join("\n")));
  return `${parts.join("\n\n")}\n`;
}

// The repository is public, so anyone can open an issue with the title: only this job's own counts.
const LIST = ["issue", "list", "--state", "open", "--author", "app/github-actions", "--limit", "1000"];

// The open issue that holds the finds, if there is one: the oldest with the exact title.
const openIssue = (issues) =>
  issues
    .filter((i) => i.title === TITLE)
    .map((i) => i.number)
    .sort((a, b) => a - b)[0];

function post(body) {
  const repo = process.env.GITHUB_REPOSITORY;
  const gh = (args, input) => execFileSync("gh", [...args, "--repo", repo], { encoding: "utf8", input });
  const issues = JSON.parse(gh([...LIST, "--json", "number,title"]));
  const number = openIssue(issues);
  const args = number ? ["issue", "comment", String(number)] : ["issue", "create", "--title", TITLE];
  console.log(gh([...args, "--body-file", "-"], body).trim());
}

if (require.main === module) {
  const [file, flag] = process.argv.slice(2);
  const body = report(fs.readFileSync(file, "utf8"), {
    seed: process.env.PROPTEST_RNG_SEED,
    cases: process.env.PROPTEST_CASES,
    optLevel: process.env.CARGO_PROFILE_TEST_OPT_LEVEL,
    sha: process.env.GITHUB_SHA,
    runUrl: process.env.RUN_URL,
  });
  if (flag === "--dry-run") console.log(`${TITLE}\n\n${body}`);
  else post(body);
}

module.exports = { TITLE, failures, openIssue, report };
