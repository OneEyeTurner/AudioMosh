// The pr-title check's linter and CLI. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { lint } = require("../pr-title.cjs");

const SCRIPT = path.join(__dirname, "..", "pr-title.cjs");
const ESC = String.fromCharCode(0x1b);
const RLO = String.fromCharCode(0x202e);
const bad = (title, re) => {
  const r = lint(title);
  assert.equal(r.ok, false, `${JSON.stringify(title)} should fail`);
  assert.ok(r.problems.some((p) => re.test(p)), `${JSON.stringify(title)}: no problem matches ${re}; got ${JSON.stringify(r.problems)}`);
  return r.problems;
};

test("good titles pass", () => {
  for (const t of [
    "feat(room): carry each member's alien avatar",
    "fix(capture): send Linux apps at full level",
    "ci(pr-title): check PR titles",
    "feat(app): show YouTube links in the queue",
    "feat(wire)!: drop audiomosh/9",
    "chore(release): ship 0.4.0",
    "fix(engine,core): embed the room id",
    "perf(codec/opus): reuse the encoder buffer",
    "docs(design): host migration",
    "refactor(core): split the wire module",
    "test(core): cover the invite gate",
    "build(app): pin the Tauri CLI",
    "feat(app): MPRIS metadata for the stage",
    "fix(share): proceed when the player is gone",
  ]) assert.deepEqual(lint(t), { ok: true, problems: [] }, t);
});

test("a title of exactly 60 characters passes and 61 fails", () => {
  const sixty = "fix(a): " + "x".repeat(52);
  assert.equal(sixty.length, 60);
  assert.equal(lint(sixty).ok, true);
  bad(sixty + "x", /61 characters/);
});

test("each rule fails with its own message", () => {
  bad("fix: stop the crash", /needs a scope/);
  bad("add a thing", /must have the form type\(scope\): subject/);
  bad("wibble(room): stop the crash", /type must be one of feat, fix/);
  const up = bad("Feat(room): stop the crash", /type must be lowercase/);
  assert.match(up.join("\n"), /"feat"/);
  bad("fix(Room): stop the crash", /scope must be lowercase/);
  bad("fix(room_x): stop the crash", /scope must be lowercase letters/);
  bad("fix(room) stop the crash", /followed by a colon/);
  bad("fix(room):stop the crash", /exactly one space/);
  bad("fix(room):  stop the crash", /exactly one space/);
  bad("fix(room): ", /needs a subject/);
  bad("fix(room):", /needs a subject/);
  const dot = bad("fix(room): stop the crash.", /not end with a period/);
  assert.match(dot.join("\n"), /"stop the crash"/);
  bad("fix(room): stop the crash (#12)", /PR or issue number/);
  bad("fix(room): stop the crash, see #12", /PR or issue number/);
  bad("fix(room): Stop the crash", /start lowercase/);
  bad("fix(room): Stop the crash", /start lowercase/);
});

test("each vague word fails, as a whole word in any case", () => {
  for (const [subject, word] of [["fix misc things", "misc"], ["updates to the lobby", "updates"], ["small tweaks", "tweaks"], ["followup on the lobby", "followup"], ["follow-up on the lobby", "follow-up"], ["address review", "address review"], ["wip on the lobby", "wip"], ["WIP lobby", "wip"], ["Misc cleanup", "misc"]]) {
    bad(`chore(room): ${subject}`, new RegExp(`vague word "${word}"`));
  }
  assert.equal(lint("chore(room): rename the wiper").ok, true);
  assert.equal(lint("chore(room): drop miscounted frames").ok, true);
  assert.equal(lint("chore(room): address the review hook").ok, true);
  // "updates" as a noun later in the subject says what changes; as the first word it does not.
  assert.equal(lint("feat(app): check for dev updates every 5 minutes").ok, true);
  // The same for follow-up: it names a feature when it is not the first word.
  assert.equal(lint("feat(app): show the follow-up prompt").ok, true);
  assert.equal(lint("fix(app): close the followup dialog").ok, true);
});

test("a first word that is not imperative fails", () => {
  const added = bad("feat(room): Added the avatar", /imperative/);
  assert.match(added.join("\n"), /"add the avatar"/);
  bad("feat(room): added the avatar", /imperative/);
  bad("feat(room): adds the avatar", /imperative/);
  bad("fix(room): fixing the crash", /imperative/);
  bad("fix(room): fixes the crash", /imperative/);
  // A -s word may start a sentence ("checks run twice"), so there is no guessed fix to try.
  const third = bad("fix(room): checks run twice on join", /imperative/);
  assert.doesNotMatch(third.join("\n"), /Try/);
  assert.doesNotMatch(bad("fix(room): adds the avatar", /imperative/).join("\n"), /Try/);
  for (const w of ["updated", "updating", "removed", "removes", "changed", "changes", "improved", "improves", "made", "makes", "moved", "moves", "renamed", "refactored", "bumped", "bumps", "created", "creates", "enabled", "enables"]) {
    bad(`chore(room): ${w} the thing`, /imperative/);
  }
  bad("chore(room): tokenized the thing", /imperative/);
  bad("chore(room): tokenizing the thing", /imperative/);
  for (const w of ["need", "embed", "feed", "seed", "speed", "shed", "proceed", "exceed", "succeed", "bring", "string", "ring", "sing", "swing", "ping", "spring"]) {
    assert.equal(lint(`chore(room): ${w} the thing`).ok, true, w);
  }
});

test("a capitalized first word passes only as a proper noun, acronym or inner capital", () => {
  for (const w of ["Discord", "Linux", "Windows", "YouTube", "GitHub", "AudioMosh", "PipeWire", "Tauri", "Svelte", "Spotify", "Opus", "Rust", "MPRIS", "SMTC", "ALPN", "OCR", "ABCs", "FooBar"]) {
    assert.equal(lint(`fix(share): ${w} links open`).ok, true, w);
  }
  // A shouted verb is not an acronym.
  for (const w of ["ADD", "FIX", "FIXES", "REMOVE"]) {
    const p = bad(`fix(share): ${w} the link`, /start lowercase/);
    assert.match(p.join("\n"), new RegExp(`"${w.toLowerCase()} the link"`));
  }
  bad("fix(share): Links open", /start lowercase/);
  bad("fix(share): A link opens", /start lowercase/);
});

test("several problems are all reported", () => {
  const p = lint("Fix(Room): Added misc stuff (#12).").problems;
  assert.ok(p.length >= 5, JSON.stringify(p));
});

test("a hostile title is bounded and never reaches the start of an output line", () => {
  const hostile = "fix(room): ::error::pwned\n::set-output name=x::y" + ESC + "[31m " + RLO + "evil" + "A".repeat(10000) + "\n::error::again";
  const r = lint(hostile);
  assert.equal(r.ok, false);
  for (const p of r.problems) {
    assert.ok(p.length < 500, "a problem is bounded");
    assert.ok(!/\n/.test(p) && !new RegExp(`[${ESC}${RLO}]`).test(p));
    assert.ok(!p.startsWith("::"));
  }
  const out = cli("check", hostile, 7);
  assert.equal(out.status, 1);
  assert.ok(out.stdout.length < 6000, `stdout is ${out.stdout.length} characters`);
  for (const text of [out.stdout, out.summary]) {
    assert.ok(!new RegExp(`[${ESC}${RLO}]`).test(text));
    const cmds = text.split("\n").filter((l) => l.startsWith("::"));
    // Only the one error line the script writes, and it holds no title text.
    assert.deepEqual(cmds.length, text === out.stdout ? 1 : 0);
  }
  assert.match(out.stdout, /^::error title=PR title::[^\n]*$/m);
  assert.doesNotMatch(out.stdout.split("\n").find((l) => l.startsWith("::error")), /pwned|AAAA/);
  assert.match(out.stdout, /^title: "/m);
});

// The runner reads the legacy `##[name]data` command anywhere in a line, not only at its start
// (ActionCommand.TryParse in actions/runner), so no printed line may hold `##[`.
test("a title cannot raise a ##[ command on any line", () => {
  for (const title of [
    "feat(ui): show ##[error]spoofed annotation",
    "feat(ui): hide ##[add-mask]secret",
    "feat(ui): show ###[warning]x and #[#[error]y",
    "Feat(ui): show ##[error]spoofed.",
    "fix(ui): ##[error]" + "#".repeat(200) + "[x]",
  ]) {
    const out = cli("check", title, 7);
    for (const text of [out.stdout, out.summary, ...lint(title).problems]) {
      assert.doesNotMatch(text, /##\[/, `${JSON.stringify(title)} printed ${JSON.stringify(text)}`);
    }
  }
  assert.match(cli("check", "feat(ui): show ##[error]spoofed annotation", 7).stdout, /^title: "feat\(ui\): show ## \[error\]spoofed annotation"$/m);
});

// A soft hyphen or an invisible operator prints as nothing, so `##` U+00AD `[error]` reads as `##[error]`.
test("a title's invisible characters never print", () => {
  for (const c of [0xad, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064]) {
    const title = `feat(ui): show ##${String.fromCharCode(c)}[error]spoofed`;
    const out = cli("check", title, 7);
    for (const text of [out.stdout, out.summary, ...lint(title).problems]) {
      assert.doesNotMatch(text, /[\u00ad\u2060-\u2064]/, `U+${c.toString(16)} printed ${JSON.stringify(text)}`);
    }
    assert.match(out.stdout, /^title: "feat\(ui\): show ## \[error\]spoofed"$/m);
  }
});

// liveText(md): the markdown a step summary renders as markup: everything outside code fences and
// code spans.
const liveText = (md) => md.replace(/^```[^]*?^```$/gm, "").replace(/`[^`\n]*`/g, "");

test("the summary shows title text only inside code", () => {
  const title = "Fix(ui): show ![x](https://e.example/p.png) and <b>bold</b> [y](https://e.example).";
  const out = cli("check", title, 7);
  assert.equal(out.status, 1);
  assert.match(out.summary, /Try "fix"/);
  assert.match(out.summary, /e\.example/);
  assert.doesNotMatch(liveText(out.summary), /e\.example|<b>|Try "/);
});

function cli(cmd, title, number) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pr-title-"));
  const ev = path.join(dir, "event.json");
  const summary = path.join(dir, "summary.md");
  fs.writeFileSync(ev, JSON.stringify({ pull_request: { number, title }, repository: { full_name: "OneEyeTurner/AudioMosh" } }));
  const r = spawnSync(process.execPath, [SCRIPT, cmd, ev], { encoding: "utf8", env: { ...process.env, GITHUB_STEP_SUMMARY: summary } });
  const out = { status: r.status, stdout: r.stdout, stderr: r.stderr, summary: fs.existsSync(summary) ? fs.readFileSync(summary, "utf8") : "" };
  fs.rmSync(dir, { recursive: true, force: true });
  return out;
}

test("the check CLI passes a good title", () => {
  const r = cli("check", "ci(pr-title): check PR titles", 91);
  assert.equal(r.status, 0);
  assert.match(r.stdout, /pr-title: OK/);
  assert.match(r.summary, /PR title: OK/);
});

test("the check CLI fails a bad title and names the fix with the PR number", () => {
  const r = cli("check", "Fix stuff", 91);
  assert.equal(r.status, 1);
  assert.match(r.stdout, /^::error title=PR title::The title must have the form/m);
  assert.match(r.stdout, /gh pr edit 91 --title "type\(scope\): subject"/);
  assert.match(r.stdout, /gh api -X PATCH repos\/OneEyeTurner\/AudioMosh\/pulls\/91 -f title='type\(scope\): subject'/);
  // The REST form comes first: cloud sessions refuse `gh pr`.
  assert.ok(r.stdout.indexOf("gh api -X PATCH") < r.stdout.indexOf("gh pr edit"));
  assert.ok(r.summary.indexOf("gh api -X PATCH") < r.summary.indexOf("gh pr edit"));
  assert.match(r.stdout, /^title: "Fix stuff"$/m);
  assert.match(r.summary, /PR title: FAIL/);
  assert.match(r.summary, /gh pr edit 91/);
});

test("the check CLI survives a missing title and a missing number", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pr-title-"));
  const ev = path.join(dir, "event.json");
  fs.writeFileSync(ev, "{}");
  const r = spawnSync(process.execPath, [SCRIPT, "check", ev], { encoding: "utf8" });
  fs.rmSync(dir, { recursive: true, force: true });
  assert.equal(r.status, 1);
  assert.match(r.stdout, /gh pr edit <number>/);
});

test("the lint CLI exits 0 or 1, and 2 on bad usage", () => {
  const run = (...args) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: "utf8" });
  assert.equal(run("lint", "fix(room): stop the crash").status, 0);
  const r = run("lint", "Fix the crash.");
  assert.equal(r.status, 1);
  assert.match(r.stdout, /Problem:/);
  assert.equal(run("lint").status, 2);
  assert.equal(run("nope").status, 2);
});
