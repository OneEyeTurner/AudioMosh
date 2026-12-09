// pr-title.cjs: lints a PR title. AudioMosh squash-merges each PR with its title as the commit
// subject on main, so every title becomes history as written. A title is untrusted input: this file
// reads it from the event payload, never runs it, and prints it only JSON-quoted after a prefix,
// cut to a bounded length, with control and bidi characters stripped and every `#[` broken, since the
// runner reads a legacy `##[name]` command anywhere in a line. The `::error` line names the rule and
// never the title, so a title cannot inject a workflow command. The step summary shows title text
// only inside code, so a title cannot add markup there either.
//
//   node pr-title.cjs check <event.json>
//     The pr-title job (.github/workflows/pr-title.yml). Fails when the title breaks the rule and
//     prints how to fix it.
//   node pr-title.cjs lint "<title>"
//     For a session to check a title before it opens a PR. Exit 0 when the title passes, 1 when not.
//
// The rule is `type(scope): subject`, at most 60 characters in all, because GitHub appends ` (#N)`
// and the commit subject should stay under 72.
"use strict";

const fs = require("node:fs");

const MAX_EVENT = 4 << 20; // bytes of event payload to read
const MAX_LEN = 60;
const MAX_SCAN = 1000; // characters of a title the checks look at; the rest only counts toward the length
const MAX_SHOWN = 120; // characters of the title a log line shows

const TYPES = ["feat", "fix", "perf", "refactor", "test", "ci", "docs", "build", "chore"];
const SCOPE = /^[a-z0-9][a-z0-9-]*(?:[,/][a-z0-9][a-z0-9-]*)*$/;
const VAGUE = ["misc", "tweaks", "wip", "address review"];
// Vague only as the subject's first word: "updates to X" says nothing, "check for updates" does, and
// "show the follow-up prompt" names a feature.
const VAGUE_FIRST = ["updates", "followup", "follow-up"];
// Capitalized first words that are proper nouns. Any all-caps word of 2+ letters, or a word with an
// inner capital (YouTube, AudioMosh), passes too.
const PROPER = new Set(["Discord", "Linux", "Windows", "YouTube", "GitHub", "AudioMosh", "PipeWire", "Tauri", "Svelte", "Spotify", "Opus", "Rust", "MPRIS", "SMTC", "ALPN", "Chrome", "Firefox", "Apple", "Google", "Microsoft", "Mac", "Android", "Node", "Cargo", "Git"]);
// Real imperatives that end in -ed or -ing.
const IMPERATIVE_OK = new Set(["need", "embed", "feed", "seed", "speed", "shed", "shred", "bleed", "breed", "reseed", "proceed", "exceed", "succeed", "bring", "string", "ring", "sing", "swing", "ping", "spring", "sling", "cling", "fling", "wring", "sting"]);
// Verbs a title starts with, and the forms that are not imperative: added, adds, adding, ...
const BASES = new Set(["add", "fix", "update", "remove", "change", "improve", "make", "move", "rename", "refactor", "bump", "create", "enable", "disable", "drop", "use", "ensure", "allow", "handle", "replace", "support", "show", "give", "take", "keep", "run", "build", "write", "switch", "split", "merge", "return", "stop", "start", "pass", "read", "delete", "clean", "implement", "introduce", "convert", "extract", "simplify", "tighten", "harden", "guard", "forget", "carry", "send", "play", "check", "limit", "load", "fail", "skip", "wait", "open", "close", "tell", "find", "prevent", "reduce", "avoid", "set", "get", "let", "put"]);
const IRREGULAR = { made: "make", took: "take", gave: "give", ran: "run", built: "build", wrote: "write", kept: "keep", began: "begin", sent: "send", found: "find", got: "get", told: "tell", forgot: "forget" };

// C0 and C1 controls, the soft hyphen, and the zero-width, invisible-operator, bidi and line-separator
// characters that could disguise text.
const RANGES = [[0x0, 0x1f], [0x7f, 0x9f], [0xad, 0xad], [0x61c, 0x61c], [0x200b, 0x200f], [0x2028, 0x202e], [0x2060, 0x2064], [0x2066, 0x2069], [0xfeff, 0xfeff]];
const CLASS = RANGES.map(([a, b]) => `${String.fromCharCode(a)}-${String.fromCharCode(b)}`).join("");
const STRIP = new RegExp(`[${CLASS}]`, "g");
const CONTROL = new RegExp(`[${CLASS}]`);

// show(text): text safe to print: controls and bidi stripped, backticks softened, `#[` broken to
// `# [`, cut to MAX_SHOWN.
function show(text) {
  const t = String(text).replace(STRIP, "").replace(/`/g, "'").replace(/#\[/g, "# [");
  return t.length > MAX_SHOWN ? t.slice(0, MAX_SHOWN - 1) + "…" : t;
}
const q = (text) => JSON.stringify(show(text));

// baseOf(word): the base verb a non-imperative form comes from, or null.
function baseOf(w) {
  if (IRREGULAR[w]) return IRREGULAR[w];
  const cands = [];
  const stems = (stem) => {
    cands.push(stem, stem + "e");
    if (stem.length > 2 && stem.at(-1) === stem.at(-2)) cands.push(stem.slice(0, -1));
  };
  if (w.endsWith("ing")) stems(w.slice(0, -3));
  else if (w.endsWith("ied")) cands.push(w.slice(0, -3) + "y");
  else if (w.endsWith("ed")) stems(w.slice(0, -2));
  else if (w.endsWith("ies")) cands.push(w.slice(0, -3) + "y");
  else if (w.endsWith("es")) cands.push(w.slice(0, -2), w.slice(0, -1));
  else if (w.endsWith("s")) cands.push(w.slice(0, -1));
  return cands.find((c) => BASES.has(c) && c !== w) || null;
}

// An all-caps word is an acronym unless it is a verb shouted: ADD, FIX, FIXES.
const isAcronym = (w) => /^[A-Z][A-Z0-9]*[A-Z][A-Z0-9]*$/.test(w) && !BASES.has(w.toLowerCase()) && !baseOf(w.toLowerCase());
const innerCapital = (w) => w !== w.toUpperCase() && /^[A-Za-z][a-z0-9]*[A-Z]/.test(w);
const isProper = (w) => PROPER.has(w) || isAcronym(w) || innerCapital(w);

// rules(title): [{rule, fix}] for each rule the title breaks. `rule` is fixed text that never holds
// the title, so it is safe for a `::error` line. `fix` is a corrected example built from the title,
// printed only through show().
function rules(raw) {
  const out = [];
  const add = (rule, fix) => out.push({ rule, fix: fix || "" });
  const title = typeof raw === "string" ? raw : "";
  const len = [...title].length;
  if (len > MAX_LEN) add(`The title is ${len} characters; the limit is ${MAX_LEN}, because GitHub appends " (#N)" and the commit subject should stay under 72. Cut words.`);
  if (CONTROL.test(title)) add("The title holds a control or bidi character, such as a line break. Use one plain line.");
  const t = title.slice(0, MAX_SCAN).replace(STRIP, "");

  const m = /^([A-Za-z]*)(?:\(([^()]*)\))?(!)?(:)?([^]*)$/.exec(t);
  const [, type, scope, , colon, rest] = m;
  if (scope === undefined && !colon) {
    add("The title must have the form type(scope): subject, such as feat(room): carry each member's avatar.");
    return out;
  }
  const goodType = TYPES.includes(type);
  if (!type) add(`The title must start with a type: ${TYPES.join(", ")}.`);
  else if (!goodType && TYPES.includes(type.toLowerCase())) add("The type must be lowercase.", `Try ${q(type.toLowerCase())} as the type.`);
  else if (!goodType) add(`The type must be one of ${TYPES.join(", ")}. Use chore for releases, dependencies and anything else.`);
  const typeEg = goodType ? type : TYPES.includes(type.toLowerCase()) ? type.toLowerCase() : "feat";
  if (scope === undefined) add("The title needs a scope in parentheses after the type, such as fix(capture): ...", `Try ${q(`${typeEg}(scope): ...`)}, naming the area the change touches.`);
  else if (!SCOPE.test(scope)) {
    if (scope && SCOPE.test(scope.toLowerCase())) add("The scope must be lowercase.", `Try ${q(`${typeEg}(${scope.toLowerCase()})`)}.`);
    else add("The scope must be lowercase letters, digits and hyphens, such as room or pr-title, with several joined by , or /.");
  }
  if (!colon) add("The scope must be followed by a colon, as in type(scope): subject.");

  let subject = rest;
  if (colon) {
    if (rest !== "" && !/^ [^ ]/.test(rest) && !/^ *$/.test(rest)) {
      add("The colon must be followed by exactly one space.");
      subject = rest.replace(/^ +/, "");
    } else subject = rest.replace(/^ /, "");
  }
  subject = subject.trim();
  if (!subject) {
    if (colon) add("The title needs a subject after the colon, saying plainly what changes.");
    return out;
  }

  if (/\.$/.test(subject)) add("The subject must not end with a period.", `Try ${q(subject.replace(/\.+$/, ""))} as the subject.`);
  if (/#\d+/.test(subject)) add("The subject must not hold a PR or issue number such as #123; GitHub appends the PR number itself.");
  const lower = subject.toLowerCase();
  for (const w of VAGUE) {
    if (new RegExp(`(?<![a-z0-9-])${w.replace(" ", " +")}(?![a-z0-9-])`, "i").test(lower)) add(`The subject must not use the vague word "${w}"; say plainly what changes.`);
  }
  for (const w of VAGUE_FIRST) {
    if (new RegExp(`^${w}(?![a-z0-9-])`).test(lower)) add(`The subject must not start with the vague word "${w}"; say plainly what changes.`);
  }

  const first = /^[A-Za-z0-9]+/.exec(subject);
  const word = first ? first[0] : "";
  if (/^[A-Z]/.test(word) && !isProper(word)) {
    const allCaps = word === word.toUpperCase();
    const lowered = allCaps ? word.toLowerCase() + subject.slice(word.length) : subject[0].toLowerCase() + subject.slice(1);
    add("The subject must start lowercase, unless its first word is a proper noun or an acronym.", `Try ${q(lowered)} as the subject.`);
  }
  if (word && !isProper(word)) {
    const w = word.toLowerCase();
    const base = baseOf(w);
    // A -s word may open a sentence ("checks run twice"), so the guessed fix could be wrong: no "Try".
    const thirdPerson = /s$/.test(w);
    const rule = "The subject must be imperative: start with the bare verb, as in \"add\", not \"added\", \"adds\" or \"adding\".";
    if (base) add(rule, thirdPerson ? "" : `Try ${q(base + subject.slice(word.length))} as the subject.`);
    else if (/^[a-z]{3,}(ed|ing)$/.test(w) && !IMPERATIVE_OK.has(w)) add("The subject must be imperative: start with the bare verb, as in \"add\", not \"added\" or \"adding\".");
  }
  return out;
}

// lint(title): { ok, problems }. Each problem is one rule and, where there is one, a corrected example.
function lint(title) {
  const problems = rules(title).map((r) => (r.fix ? `${r.rule} ${r.fix}` : r.rule));
  return { ok: !problems.length, problems };
}

const RULE_TEXT = `A PR title becomes the commit subject on main when the PR is squash-merged, so it is history as
written. Write it as type(scope): subject, at most ${MAX_LEN} characters in all (GitHub appends " (#N)").
Type: ${TYPES.join(", ")}; add ! after the scope for a breaking change. Scope: required, lowercase,
letters, digits and hyphens, several joined by , or /. Subject: one space after the colon, imperative
mood, lowercase unless the first word is a proper noun or acronym, no trailing period, no PR or issue
number, and no vague words (${VAGUE.join(", ")}, or ${VAGUE_FIRST.join(", ")} as the first word).`;

// The REST form first: cloud sessions refuse `gh pr`.
const fixCommands = (n, repo) =>
  `gh api -X PATCH repos/${repo}/pulls/${n} -f title='type(scope): subject'\n` +
  `gh pr edit ${n} --title "type(scope): subject"`;

function readLimited(file, max) {
  const st = fs.statSync(file);
  if (st.size > max) throw new Error(`${file} is ${st.size} bytes, over ${max}`);
  return fs.readFileSync(file, "utf8");
}

function eventOf(file) {
  const ev = JSON.parse(readLimited(file, MAX_EVENT)) || {};
  const pr = ev.pull_request || {};
  const repo = ev.repository && typeof ev.repository.full_name === "string" ? ev.repository.full_name : "";
  return {
    title: typeof pr.title === "string" ? pr.title : "",
    number: Number.isSafeInteger(pr.number) && pr.number > 0 ? pr.number : null,
    repo: /^[A-Za-z0-9_.-]{1,100}\/[A-Za-z0-9_.-]{1,100}$/.test(repo) ? repo : "OWNER/REPO",
  };
}

function check(eventFile) {
  const { title, number, repo } = eventOf(eventFile);
  const summary = process.env.GITHUB_STEP_SUMMARY;
  const found = rules(title);
  if (!found.length) {
    console.log("pr-title: OK.");
    console.log(`title: ${q(title)}`);
    if (summary) fs.appendFileSync(summary, `### PR title: OK\n\n\`\`\`\ntitle: ${q(title)}\n\`\`\`\n`);
    return 0;
  }
  const n = number === null ? "<number>" : number;
  const problems = found.map((r) => `Problem: ${r.fix ? `${r.rule} ${r.fix}` : r.rule}`);
  const fix = fixCommands(n, repo);
  console.log(`::error title=PR title::${found[0].rule}`);
  console.log(["pr-title: FAIL.", `title: ${q(title)}`, "", ...problems, "", RULE_TEXT, "", "Fix it with either of these, then the check runs again:", "", fix.replace(/^/gm, "    ")].join("\n"));
  if (summary) {
    fs.appendFileSync(summary, `### PR title: FAIL\n\n\`\`\`\ntitle: ${q(title)}\n\`\`\`\n\n${found.map((r) => `- ${r.rule}${r.fix ? ` \`${r.fix}\`` : ""}`).join("\n")}\n\n${RULE_TEXT}\n\nFix it with either of these:\n\n\`\`\`bash\n${fix}\n\`\`\`\n`);
  }
  return 1;
}

function lintCli(title) {
  const found = rules(title);
  if (!found.length) {
    console.log("pr-title: OK.");
    return 0;
  }
  console.log(["pr-title: FAIL.", ...found.map((r) => `Problem: ${r.fix ? `${r.rule} ${r.fix}` : r.rule}`), "", RULE_TEXT].join("\n"));
  return 1;
}

function main(argv) {
  const [cmd, arg] = argv;
  if (cmd === "check" && arg && argv.length === 2) return check(arg);
  if (cmd === "lint" && arg !== undefined && argv.length === 2) return lintCli(arg);
  console.error('usage: pr-title.cjs check <event.json> | pr-title.cjs lint "<title>"');
  return 2;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { lint, rules, show, TYPES, VAGUE, MAX_LEN };
