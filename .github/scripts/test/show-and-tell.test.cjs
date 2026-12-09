// The show-and-tell check's parser, path filter and link reader. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { parse, links, check, isCode, MAX_BODY, MAX_ENTRIES } = require("../show-and-tell.cjs");

const SCRIPT = path.join(__dirname, "..", "show-and-tell.cjs");
const TEMPLATE = path.join(__dirname, "..", "..", "pull_request_template.md");
const REPO = "OneEyeTurner/AudioMosh";
const F = "```";
const body = (...lines) => lines.join("\n");
const section = (...entries) => body("## Why", "", "Because.", "", "## Show and tell", "", "Words.", "", F + "show", ...entries, F, "", "## What changed", "", "- x");
const CODE = ["app/src/lib/StageCard.svelte"];

test("a section with shots of every format and a diagram", () => {
  const b = section(
    "b-bars: the stage card while the tone plays",
    "c.webm: the whole queue journey",
    "c-repeat.webp: the stage bar looping",
    "d-stages.svg: a timeline of the stage's states",
    "a.gif: journey A",
    "mermaid: how a knock reaches the host",
  ).replace("## What changed", F + "mermaid\ngraph LR; guest-->host\n" + F + "\n\n## What changed");
  const s = parse(b);
  assert.deepEqual(s.errors, []);
  assert.equal(s.declared, true);
  assert.deepEqual(s.entries.map((e) => e.file || e.kind), ["b-bars.png", "c.webm", "c-repeat.webp", "d-stages.svg", "a.gif", "mermaid"]);
  assert.equal(s.entries[0].journey, "b");
  assert.equal(s.entries[0].caption, "the stage card while the tone plays");
  assert.equal(s.entries[5].source, "graph LR; guest-->host");
  assert.equal(check(b, CODE).ok, true);
});

test("a journey's name stands where its letter does", () => {
  const s = parse(section("transfer-menu: the guest's host menu", "transfer.gif: the whole journey"));
  assert.deepEqual(s.errors, []);
  assert.deepEqual(s.entries.map((e) => e.file), ["transfer-menu.png", "transfer.gif"]);
  assert.deepEqual(s.entries.map((e) => e.journey), ["transfer", "transfer"]);
});

test("captions may hold colons and angle brackets, and blank lines are skipped", () => {
  const s = parse(section("", "b-bars: at 440 Hz: the fourth band", "", "b-room: the join form's <name> field"));
  assert.deepEqual(s.errors, []);
  assert.deepEqual(s.entries.map((e) => e.caption), ["at 440 Hz: the fourth band", "the join form's <name> field"]);
});

test("none with a reason passes, alone", () => {
  const s = parse(section("none: CI and docs only, nothing a user sees or hears"));
  assert.equal(s.declared, true);
  assert.equal(s.none, "CI and docs only, nothing a user sees or hears");
  assert.equal(check(section("none: a refactor with no visible change"), CODE).ok, true);
});

test("none needs a reason and goes alone", () => {
  assert.match(parse(section("none:")).errors[0], /line 1 .*reason/);
  assert.match(parse(section("none: short")).errors[0], /reason of at least/);
  assert.match(parse(section("none: CI only, nothing visible", "b-bars: the bars")).errors[0], /mixes none/);
  assert.match(parse(section("none: CI only, nothing visible", "none: again and again")).errors[0], /repeats none/);
});

test("a missing section fails only when code a user sees or hears changed", () => {
  const b = body("## Why", "", "Because.", "", "## What changed", "", "- x");
  const v = check(b, CODE);
  assert.equal(v.ok, false);
  assert.match(v.problems[0], /no `## Show and tell` section/);
  assert.equal(check(b, ["docs/plan.md", ".github/workflows/ci.yml", "app/src/lib/x.test.ts"]).ok, true);
  assert.equal(check(null, ["README.md"]).ok, true);
  assert.equal(check(null, CODE).ok, false);
});

test("a section without a show block fails when code changed", () => {
  const b = body("## Show and tell", "", "It looks nicer now.", "", "## What changed");
  assert.match(check(b, CODE).problems[0], /no ```show block/);
  assert.equal(check(b, []).ok, true);
});

test("malformed show blocks fail, whatever the PR changes", () => {
  const bad = [
    ["b bars: spaces in the name", /is not "<file>: <caption>"/],
    ["Bars-x: upper case name", /does not name a gallery file/],
    ["9lives-menu: a name that starts with a digit", /does not name a gallery file/],
    ["a".repeat(25) + "-menu: a 25-letter name", /does not name a gallery file/],
    ["B-bars: upper case", /does not name a gallery file/],
    ["b-bars.jpg: a jpeg", /names a \.jpg file/],
    ["b-bars.png.png: twice", /does not name a gallery file/],
    ["../b-bars: a path", /does not name a gallery file/],
    ["b-bars", /is not "<file>: <caption>"/],
    ["b-bars: x", /caption of at least/],
    ["b-bars: " + "x".repeat(201), /caption over 200/],
    ["<shot>: <caption>", /placeholder/],
    ["<journey>-<shot>: the bars", /placeholder/],
    ["b-bars: <caption>", /placeholder/],
    ["none: <why nothing a user sees or hears changes>", /placeholder/],
    ["b-bars: hidden ‮ text", /control or bidi/],
    ["mermaid: a diagram with no block", /no ```mermaid block/],
    ["b-" + "x".repeat(60) + ": too long a name", /does not name a gallery file/],
    ["b-bars: " + "y".repeat(400), /over 300 characters/],
  ];
  for (const [line, want] of bad) {
    const v = check(section(line), []);
    assert.equal(v.ok, false, line);
    assert.match(v.problems[0], want, line);
  }
  assert.match(parse(section("b-bars: the bars", "b-bars.png: the bars again")).errors[0], /repeats b-bars\.png/);
  const many = Array.from({ length: MAX_ENTRIES + 1 }, (_, i) => `a-shot${i}: shot number ${i}`);
  assert.match(parse(section(...many)).errors[0], /over the limit of 12/);
});

test("two sections or two show blocks are refused", () => {
  assert.match(parse(section("b-bars: the bars") + "\n" + section("c-queue: the queue")).errors[0], /2 `## Show and tell` sections/);
  const two = body("## Show and tell", F + "show", "b-bars: the bars", F, F + "show", "c-queue: the queue", F);
  assert.match(parse(two).errors[0], /2 `show` blocks/);
});

test("only the section counts: not comments, other fences, other levels or later sections", () => {
  // The template's example sits in an HTML comment, so an untouched template declares nothing.
  const commented = body("## Show and tell", "<!--", F + "show", "b-bars: the bars", F, "-->", "## What changed");
  assert.equal(parse(commented).found, true);
  assert.equal(parse(commented).declared, false);
  const fenced = body("~~~markdown", "## Show and tell", F + "show", "b-bars: the bars", F, "~~~");
  assert.equal(parse(fenced).found, false);
  assert.equal(parse(body("### Show and tell", F + "show", "b-bars: the bars", F)).found, false);
  const later = body("## Show and tell", "", "Words.", "## What changed", F + "show", "b-bars: the bars", F);
  assert.equal(parse(later).declared, false);
  // A ### heading stays inside the section, and a closing run of # is not part of the name.
  const sub = body("## Show and tell ##", "### Before", F + "show", "b-bars: the bars", F);
  assert.equal(parse(sub).declared, true);
  assert.equal(parse(body("##   show AND tell", F + "show", "b-bars: the bars", F)).declared, true);
  // An unclosed fence runs to the end, and an unclosed comment hides the rest.
  assert.equal(parse(body("## Show and tell", F + "show", "b-bars: the bars")).declared, true);
  assert.equal(parse(body("## Show and tell", "<!-- open", F + "show", "b-bars: the bars", F)).declared, false);
  // CRLF bodies, as a browser may send them.
  assert.equal(parse(section("b-bars: the bars").replace(/\n/g, "\r\n")).declared, true);
});

test("the PR template declares nothing until it is filled in", () => {
  const t = fs.readFileSync(TEMPLATE, "utf8");
  const s = parse(t);
  assert.equal(s.found, true);
  assert.equal(s.declared, false);
  assert.match(check(t, CODE).problems[0], /placeholder/);
  assert.equal(parse(t.replace("<shot>: <caption>", "b-bars: the stage card with bars")).declared, true);
});

test("a huge or hostile body is bounded and fast", () => {
  const huge = "x".repeat(MAX_BODY + 1);
  assert.match(parse(huge).errors[0], /over GitHub's limit/);
  assert.equal(check(huge, []).ok, false);
  const nasty = [
    "#" + " ".repeat(MAX_BODY - 10) + "x",
    "<!--".repeat(MAX_BODY / 4),
    "## Show and tell\n" + "```show\n".repeat(MAX_BODY / 9),
    "## Show and tell\n```show\n" + "b-bars: ".repeat(MAX_BODY / 9),
    "## Show and tell\n```show\n" + "a-x: caption\n".repeat(MAX_BODY / 13),
    ("# a" + " ".repeat(990) + "#\n").repeat(60),
    `https://raw.githubusercontent.com/${REPO}/proof/`.repeat(MAX_BODY / 60),
  ];
  for (const b of nasty) {
    const t = process.hrtime.bigint();
    parse(b);
    links(b, REPO);
    const ms = Number(process.hrtime.bigint() - t) / 1e6;
    assert.ok(ms < 500, `took ${ms} ms`);
  }
  assert.deepEqual(parse({ toString: () => "## Show and tell" }), { found: false, entries: [], none: null, errors: [], declared: false });
});

test("the path filter: code a user sees or hears, not tests", () => {
  const yes = ["app/src/lib/StageCard.svelte", "app/src/App.svelte", "app/src/lib/api.ts", "app/src-tauri/src/main.rs",
    "crates/mosh-core/src/lib.rs", "crates/mosh-engine/src/session.rs"];
  const no = ["app/src/lib/invite.test.ts", "app/src/lib/x.spec.js", "crates/mosh-core/tests/room.rs", "crates/mosh-cli/tests/cli.rs",
    "crates/mosh-core/src/tests/x.rs", "crates/mosh-audio/src/test.rs", "crates/mosh-engine/src/testdata/key.bin",
    "app/src-tauri/tauri.conf.json", "app/src-tauri/build.rs", "app/package.json", "docs/plan.md", "ARCHITECTURE.md",
    ".github/workflows/ci.yml", ".claude/skills/verify/scripts/verify.sh", "app/srcx/a.ts", "crates/mosh-core/Cargo.toml",
    "crates/src/lib.rs", "site/join/join.js"];
  for (const p of yes) assert.equal(isCode(p), true, p);
  for (const p of no) assert.equal(isCode(p), false, p);
});

test("links: proof files a body links, in order, once", () => {
  const raw = `https://raw.githubusercontent.com/${REPO}/proof`;
  const b = [
    `<img src="${raw}/pr-78/d6a3f10/b-bars.png" width="400">`,
    `![x](https://raw.githubusercontent.com/${REPO}/refs/heads/proof/main/d9cff10/a-room.png)`,
    `[gif](https://github.com/${REPO}/blob/proof/pr-78/d6a3f10/b.gif?raw=true)`,
    `https://github.com/${REPO}/raw/proof/pr-78/d6a3f10/c.webm.`,
    `${raw}/pr-78/d6a3f10/d.svg ${raw}/pr-78/d6a3f10/e.webp`,
    `${raw}/pr-78/d6a3f10/b-bars.png`,
    // Not kept: another repo, another branch, a traversal, upper case, a manifest, a short sha.
    `https://raw.githubusercontent.com/someone/else/proof/pr-78/d6a3f10/x.png`,
    `https://raw.githubusercontent.com/${REPO}/main/pr-78/d6a3f10/x.png`,
    `${raw}/pr-78/d6a3f10/../../main/x.png`,
    `${raw}/PR-78/D6A3F10/x.png`,
    `${raw}/pr-78/d6a3f10/proof.json`,
    `${raw}/pr-78/d6a3f1/x.png`,
    `${raw}/pr-0/d6a3f10/x.png`,
    `${raw}/pr-78/d6a3f10/sub/x.png`,
  ].join("\n");
  assert.deepEqual(links(b, REPO), [
    "pr-78/d6a3f10/b-bars.png", "main/d9cff10/a-room.png", "pr-78/d6a3f10/b.gif", "pr-78/d6a3f10/c.webm",
    "pr-78/d6a3f10/d.svg", "pr-78/d6a3f10/e.webp",
  ]);
  assert.deepEqual(links(b, "bad repo"), []);
  assert.deepEqual(links(null, REPO), []);
  assert.deepEqual(links(b.toUpperCase(), REPO), []);
});

// Runs the CLI as the job does, on a payload written to a temp folder.
function run(cmd, b, files, raw) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "show-"));
  const ev = path.join(dir, "event.json");
  const ch = path.join(dir, "changed.txt");
  const summary = path.join(dir, "summary.md");
  fs.writeFileSync(ev, JSON.stringify({ pull_request: { number: 1, body: b } }));
  fs.writeFileSync(ch, raw ?? (files || []).join("\n") + "\n");
  const r = spawnSync(process.execPath, [SCRIPT, cmd, ev, ch], { encoding: "utf8", env: { ...process.env, GITHUB_STEP_SUMMARY: summary } });
  const out = { status: r.status, stdout: r.stdout, stderr: r.stderr, summary: fs.existsSync(summary) ? fs.readFileSync(summary, "utf8") : "" };
  fs.rmSync(dir, { recursive: true, force: true });
  return out;
}

test("the CLI reads the NUL-separated list git diff -z writes, unusual paths included", () => {
  const r = run("check", "## Why\n\nNo section.", null, "docs/a b.md\0app/src/lib/caf\u00e9.svelte\0");
  assert.equal(r.status, 1);
  // It counts as code, and the log names it only as unusual.
  assert.match(r.stdout, /This PR changes code a user sees or hears \(\(a path with unusual characters\)\)/);
  assert.equal(run("check", "## Why", null, "docs/a b.md\0README.md\0").status, 0);
});

test("the CLI passes a declared body and says what it declares", () => {
  const r = run("check", section("b-bars: the bars at 440 Hz", "c.webm: the queue"), CODE);
  assert.equal(r.status, 0);
  assert.match(r.stdout, /OK\. Declared: b-bars\.png, c\.webm\./);
  assert.match(r.summary, /Show and tell: OK/);
});

test("the CLI fails a missing section with what to add, and never echoes the body", () => {
  const hostile = body("## Why", "::error::injected", "::add-mask::x", "%0A::set-output name=a::b", "## What changed");
  const r = run("check", hostile, [...CODE, "app/src/::warning::evil.ts"]);
  assert.equal(r.status, 1);
  assert.match(r.stdout, /^::error title=Show and tell::the body has no `## Show and tell` section/m);
  assert.match(r.stdout, /Add this to the PR body, right after `## Why`/);
  assert.match(r.stdout, /```show\n {4}b-bars: /);
  assert.match(r.stdout, /none: <why nothing a user sees or hears changes>/);
  assert.match(r.stdout, /\(app\/src\/lib\/StageCard\.svelte, \(a path with unusual characters\)\)/);
  for (const s of ["injected", "add-mask", "set-output", "evil"]) assert.ok(!r.stdout.includes(s), s);
  assert.equal(r.stdout.match(/^::/gm).length, 1);
  assert.match(r.summary, /````markdown\n## Show and tell/);
  // A hostile line inside the show block is named by number only.
  const bad = run("check", section("::error::x: y"), []);
  assert.equal(bad.status, 1);
  assert.match(bad.stdout, /line 1 of the show block/);
  assert.equal(bad.stdout.match(/^::/gm).length, 1);
});
