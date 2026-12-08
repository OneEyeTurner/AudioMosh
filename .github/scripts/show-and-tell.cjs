// show-and-tell.cjs: reads the `## Show and tell` section of a PR body, where a PR declares the
// shots that show its change. A PR body is untrusted input: this file parses it with the limits
// below, never runs it, and never prints it. Messages name line numbers and shot names that passed
// the shot pattern, never the body's own text, so a body cannot inject a workflow command.
//
//   node show-and-tell.cjs check <event.json> <changed files>
//     The show-and-tell job (.github/workflows/show-and-tell.yml). Fails when the PR changes code a
//     user sees or hears and its body declares no shot, no diagram and no `none: <reason>`, and
//     whenever a show block is malformed.
//   node show-and-tell.cjs parse <event.json>
//     The parsed section as JSON, for the proof job.
//
// The section, after `## Why` in the PR body:
//
//   ## Show and tell
//
//   Two or three sentences: what is new for the user, and why.
//
//   ```show
//   b-bars: the stage card while mosh host plays 440 Hz: the bars stand at the tone's band
//   c.gif: the whole queue journey, with the loop pressed on the stage bar
//   ```
//
// Each line is `<file>: <caption>`. The file is a gallery file of the proof job, named by its
// journey's letter and dashed words, with .png, .gif, .webp, .webm or .svg (.png when left out).
// `mermaid: <caption>` declares a ```mermaid block of the same section, which GitHub draws itself.
// `none: <reason>` alone says that nothing a user sees or hears changes.
"use strict";

const fs = require("node:fs");

const MAX_BODY = 65536; // GitHub's own limit on a PR body, in characters
const MAX_EVENT = 4 << 20; // bytes of event payload to read
const MAX_FILES_LIST = 1 << 20; // bytes of the changed-files list to read
const MAX_LINE = 1000; // a longer line is plain text: no heading, fence or comment is looked for in it
const MAX_ENTRY = 300;
const MAX_ENTRIES = 12;
const MAX_CAPTION = 200;
const MIN_CAPTION = 3;
const MIN_REASON = 10;
const MAX_MERMAID = 8192; // characters of one diagram's source
const FORMATS = ["png", "gif", "webp", "webm", "svg"];
// A gallery file: the journey's letter, dashed words, then an extension (png when left out).
const SHOT = /^([a-z])((?:-[a-z0-9]+)*)(?:\.(png|gif|webp|webm|svg))?$/;
const MAX_SHOT = 48;
// C0 and C1 controls except tab, and the bidi overrides, which could disguise a caption.
const CONTROL = /[\u0000-\u0008\u000a-\u001f\u007f-\u009f‎‏‪-‮⁦-⁩]/;
// The template's placeholders, such as <shot> or <why nothing changes>.
const PLACEHOLDER = /<(?:shot|file|caption|reason|journey|name|why[^<>]{0,80})>/i;

// Code a user sees or hears, by path. Tests are not, by name or folder. Rust unit tests live in the
// files they test, so a Rust test change still asks for a section, which can say `none: tests only`.
const CODE = /^(?:app\/src|app\/src-tauri\/src|crates\/[^/]+\/src)\//;
const TEST = /(?:\.(?:test|spec)\.[cm]?[jt]sx?$|(?:^|\/)(?:tests?|__tests__|testdata|fixtures)\/|(?:^|\/)tests?\.rs$)/;
const isCode = (path) => CODE.test(path) && !TEST.test(path);

// The headings and fenced blocks of a Markdown text, as GitHub reads them: nothing inside a fence
// or an HTML comment block counts, and an unclosed fence or comment runs to the end.
function scan(text) {
  const lines = text.split(/\r\n|\r|\n/);
  const out = [];
  let fence = null;
  let comment = false;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    if (fence) {
      const close = l.length <= MAX_LINE && /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(l);
      if (close && close[1][0] === fence.mark[0] && close[1].length >= fence.mark.length) {
        out.push(fence.block);
        fence = null;
      } else fence.block.lines.push(l);
      continue;
    }
    if (comment) {
      if (l.includes("-->")) comment = false;
      continue;
    }
    if (l.length > MAX_LINE) continue;
    if (/^ {0,3}<!--/.test(l)) {
      comment = !l.slice(l.indexOf("<!--") + 4).includes("-->");
      continue;
    }
    const open = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(l);
    if (open && !(open[1][0] === "`" && open[2].includes("`"))) {
      const info = open[2].trim().split(/\s+/)[0].toLowerCase();
      fence = { mark: open[1], block: { type: "fence", info, lines: [], line: i + 1 } };
      continue;
    }
    const h = /^ {0,3}(#{1,6})(?=[ \t]|$)(.*)$/.exec(l);
    if (h) {
      // Drop inline comments and a closing run of #, then compare words.
      let t = h[2].replace(/<!--.*?-->/g, " ").trim();
      if (/(^|[ \t])#+$/.test(t)) t = t.replace(/#+$/, "");
      out.push({ type: "heading", level: h[1].length, text: t.trim().replace(/\s+/g, " "), line: i + 1 });
    }
  }
  if (fence) out.push(fence.block);
  return out;
}

const isSection = (b) => b.type === "heading" && b.level === 2 && b.text.toLowerCase() === "show and tell";

// parse(body): the section's declared entries.
//   found    the body has a `## Show and tell` heading
//   entries  [{kind: "file", file, journey, caption}] or [{kind: "mermaid", caption, source}]
//   none     the reason, when the block says `none: <reason>`
//   errors   what is wrong, each naming the line of the show block. Any error fails the check.
//   declared true when the section declares a shot, a diagram or none, with no error
function parse(body) {
  const res = { found: false, entries: [], none: null, errors: [], declared: false };
  if (typeof body !== "string") body = "";
  if (body.length > MAX_BODY) {
    res.errors.push(`the body is ${body.length} characters, over GitHub's limit of ${MAX_BODY}`);
    return res;
  }
  const blocks = scan(body);
  const starts = blocks.map((b, i) => (isSection(b) ? i : -1)).filter((i) => i >= 0);
  if (!starts.length) return res;
  res.found = true;
  if (starts.length > 1) res.errors.push(`the body has ${starts.length} \`## Show and tell\` sections; keep one`);
  let end = blocks.findIndex((b, i) => i > starts[0] && b.type === "heading" && b.level <= 2);
  if (end < 0) end = blocks.length;
  const inside = blocks.slice(starts[0] + 1, end);
  const shows = inside.filter((b) => b.type === "fence" && b.info === "show");
  const mermaids = inside.filter((b) => b.type === "fence" && b.info === "mermaid");
  if (shows.length > 1) res.errors.push(`the section has ${shows.length} \`show\` blocks; keep one`);
  if (!shows.length) return res;

  const err = (n, what) => res.errors.push(`line ${n} of the show block ${what}`);
  const seen = new Set();
  let diagrams = 0;
  shows[0].lines.forEach((raw, k) => {
    const n = k + 1;
    const t = raw.trim();
    if (!t) return;
    if (t.length > MAX_ENTRY) return err(n, `is over ${MAX_ENTRY} characters`);
    if (PLACEHOLDER.test(t)) return err(n, "still holds a placeholder such as <shot> or <reason>; replace it");
    const m = /^([^\s:]+)[ \t]*:(.*)$/.exec(t);
    if (!m) return err(n, 'is not "<file>: <caption>", "mermaid: <caption>" or "none: <reason>"');
    const key = m[1];
    const text = m[2].trim().replace(/\t/g, " ");
    if (CONTROL.test(text)) return err(n, "holds a control or bidi character");
    if (key === "none") {
      if (res.none !== null) return err(n, "repeats none");
      if (text.length < MIN_REASON) return err(n, `needs a reason of at least ${MIN_REASON} characters after none:`);
      if (text.length > MAX_CAPTION) return err(n, `has a reason over ${MAX_CAPTION} characters`);
      res.none = text;
      return;
    }
    if (text.length < MIN_CAPTION) return err(n, `needs a caption of at least ${MIN_CAPTION} characters`);
    if (text.length > MAX_CAPTION) return err(n, `has a caption over ${MAX_CAPTION} characters`);
    if (key === "mermaid") {
      const src = mermaids[diagrams];
      diagrams++;
      if (!src) return err(n, "declares a diagram, but the section holds no ```mermaid block for it");
      const source = src.lines.join("\n");
      if (source.length > MAX_MERMAID) return err(n, `declares a diagram over ${MAX_MERMAID} characters`);
      res.entries.push({ kind: "mermaid", caption: text, source });
      return;
    }
    const s = key.length <= MAX_SHOT && SHOT.exec(key);
    if (!s) {
      const ext = /\.([a-z0-9]{1,5})$/i.exec(key);
      if (ext && !FORMATS.includes(ext[1].toLowerCase())) return err(n, `names a .${ext[1].toLowerCase()} file; use ${FORMATS.map((f) => "." + f).join(", ")}`);
      return err(n, "does not name a gallery file such as c-repeat, b-spec.png or c.webm");
    }
    const file = s[3] ? key : key + ".png";
    if (seen.has(file)) return err(n, `repeats ${file}`);
    seen.add(file);
    res.entries.push({ kind: "file", file, journey: s[1], caption: text });
  });
  if (res.none !== null && res.entries.length) res.errors.push("the show block mixes none with shots; none goes alone");
  if (res.entries.length > MAX_ENTRIES) res.errors.push(`the show block declares ${res.entries.length} entries, over the limit of ${MAX_ENTRIES}`);
  res.declared = !res.errors.length && (res.entries.length > 0 || res.none !== null);
  return res;
}

const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
// The strict shape of a file on the proof branch that a body may keep alive.
const PROOF_PATH = /^(?:pr-[1-9][0-9]{0,5}|main)\/[0-9a-f]{7}\/[a-z0-9][a-z0-9._-]{0,63}\.(?:png|gif|webp|webm|svg)$/;

// links(body, repo): the proof branch files a body links, in order, without repeats, such as
// pr-78/d6a3f10/b-bars.png. Reads raw.githubusercontent.com and github.com raw or blob URLs of the
// branch `proof` of `repo` (owner/name). Anything else, and any path outside PROOF_PATH, is ignored.
function links(body, repo) {
  if (typeof body !== "string" || !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) return [];
  const r = escapeRe(repo);
  const re = new RegExp(
    `(?:raw\\.githubusercontent\\.com/${r}|github\\.com/${r}/(?:raw|blob))/(?:refs/heads/)?proof/([A-Za-z0-9._/-]{1,100})`,
    "gi",
  );
  const out = [];
  for (const m of body.slice(0, MAX_BODY).matchAll(re)) {
    // A sentence's full stop is not part of the link.
    const p = m[1].replace(/\.+$/, "");
    if (PROOF_PATH.test(p) && !out.includes(p)) out.push(p);
  }
  return out;
}

// check(body, paths): the show-and-tell job's verdict for a PR body and the files the PR changes.
function check(body, paths) {
  const show = parse(body);
  const code = paths.filter(isCode);
  const problems = [...show.errors];
  if (!problems.length && code.length && !show.declared) {
    problems.push(
      !show.found
        ? "the body has no `## Show and tell` section"
        : "the `## Show and tell` section has no ```show block that declares a shot, a diagram or `none: <reason>`",
    );
  }
  return { ok: !problems.length, code, show, problems };
}

// What to add, shown by a failing check.
const EXAMPLE = `## Show and tell

Two or three sentences: what is new for the user, and why.

\`\`\`show
b-bars: the stage card while mosh host plays 440 Hz: the bars stand at the tone's band
c.gif: the whole queue journey, with the loop pressed on the stage bar
\`\`\``;
const NONE = `\`\`\`show
none: <why nothing a user sees or hears changes>
\`\`\``;
const RULES = `Each line is \`<file>: <caption>\`. The file is a gallery file of the proof job: the journey's
letter, dashed words, then .png, .gif, .webp, .webm or .svg (.png when left out), such as a SHOTS
entry of .claude/skills/verify/scripts/ci.sh. \`mermaid: <caption>\` declares a \`\`\`mermaid block of
the same section. For a change nobody sees or hears, such as a refactor, CI or docs, the block says:`;
const AFTER = `After the proof gallery publishes, paste its images under the block. See the verify skill,
.claude/skills/verify/SKILL.md (Show and tell).`;
const indent = (t) => t.replace(/^(?=.)/gm, "    ");
const HELP = `Add this to the PR body, right after \`## Why\`:\n\n${indent(EXAMPLE)}\n\n${RULES}\n\n${indent(NONE)}\n\n${AFTER}`;
const HELP_MD = `Add this to the PR body, right after \`## Why\`:\n\n\`\`\`\`markdown\n${EXAMPLE}\n\`\`\`\`\n\n${RULES}\n\n\`\`\`\`markdown\n${NONE}\n\`\`\`\`\n\n${AFTER}`;

// Only paths of plain characters reach the log.
const safePath = (p) => (/^[A-Za-z0-9._/@+-]{1,200}$/.test(p) ? p : "(a path with unusual characters)");

function readLimited(file, max) {
  const st = fs.statSync(file);
  if (st.size > max) throw new Error(`${file} is ${st.size} bytes, over ${max}`);
  return fs.readFileSync(file, "utf8");
}

function bodyOf(eventFile) {
  const ev = JSON.parse(readLimited(eventFile, MAX_EVENT));
  const body = ev && ev.pull_request ? ev.pull_request.body : null;
  return typeof body === "string" ? body : "";
}

function main(argv) {
  const [cmd, eventFile, filesFile] = argv;
  if (cmd === "parse" && eventFile) {
    process.stdout.write(JSON.stringify(parse(bodyOf(eventFile))) + "\n");
    return 0;
  }
  if (cmd !== "check" || !eventFile || !filesFile) {
    console.error("usage: show-and-tell.cjs check <event.json> <changed files> | parse <event.json>");
    return 2;
  }
  const paths = readLimited(filesFile, MAX_FILES_LIST).split("\n").map((l) => l.trim()).filter(Boolean);
  const v = check(bodyOf(eventFile), paths);
  const summary = process.env.GITHUB_STEP_SUMMARY;
  if (v.ok) {
    const s = v.show;
    const what = s.none !== null
      ? "none, with a reason"
      : s.entries.length
        ? s.entries.map((e) => (e.kind === "file" ? e.file : "a mermaid diagram")).join(", ")
        : "nothing, and no code a user sees or hears changed";
    console.log(`show-and-tell: OK. Declared: ${what}.`);
    if (summary) fs.appendFileSync(summary, `### Show and tell: OK\n\nDeclared: ${what}.\n`);
    return 0;
  }
  const lines = [];
  if (v.code.length) {
    const shown = v.code.slice(0, 5).map(safePath).join(", ");
    const more = v.code.length > 5 ? `, and ${v.code.length - 5} more` : "";
    lines.push(`This PR changes code a user sees or hears (${shown}${more}).`);
  }
  for (const p of v.problems) lines.push(`Problem: ${p}.`);
  console.log(`::error title=Show and tell::${v.problems[0]}. See the job log for what to add.`);
  console.log(["show-and-tell: FAIL.", ...lines, "", HELP].join("\n"));
  if (summary) {
    fs.appendFileSync(summary, `### Show and tell: FAIL\n\n${lines.join("\n\n")}\n\n${HELP_MD}\n`);
  }
  return 1;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { parse, links, check, isCode, scan, FORMATS, MAX_BODY, MAX_ENTRIES, PROOF_PATH };
