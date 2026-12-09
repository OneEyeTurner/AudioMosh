// proof-keep.cjs: prunes a checkout of the orphan branch `proof` before proof.sh publish commits it,
// and keeps every file a PR body links, so images pasted into a PR body outlive later pushes and the merge.
//
//   node proof-keep.cjs <tree> <dest> <repo> <open.json> <closed.json> <failed>
//     tree         the checkout, with the new gallery already copied to <dest>
//     dest         the gallery being published: pr-<N>/<sha> or main/<sha>
//     repo         owner/name, whose raw and blob URLs count as links
//     open.json    {"<N>": "<body>"} for every open PR
//     closed.json  {"<N>": {"body": "<body>", "closed_at": "<ISO 8601 UTC>"}} for each closed PR whose
//                  folder has no KEPT yet; closed_at is null for a PR that is gone
//     failed       numbers, one per line, of PR folders whose state or body could not be read
//
// Kept whole: <dest>, main's galleries that main/HISTORY and main/LATEST name, each main gallery an
// open PR shows as its before, and every folder of an open PR other than the one publishing, which its
// own next publish prunes. Every other folder keeps only the files PR bodies link (links() of
// show-and-tell.cjs), up to the caps below per body, and loses the rest. Every open PR's body counts,
// with a folder or without, such as a fork's. For GRACE_MS after a PR closes, its body is read at each
// publish, and it also keeps the files its show block names (parse() of show-and-tell.cjs) in its
// newest gallery and in the main gallery that one compares against, with their proof.json, within the
// same caps. So its author can still link the shots after a merge that came before them, or before its
// gallery published. After that, a closed PR's links are read once, from its body, into pr-<N>/KEPT,
// which later publishes read instead of asking GitHub again; a closed PR that never had a folder is
// never read. A closed PR that links nothing and holds nothing linked is deleted. While any PR folder's
// body is unread, nothing is pruned at all, since that body may link files anywhere.
// Bodies are untrusted: only links() reads them, and only paths that match its strict pattern and
// exist in the tree are kept.
//
// shortcut: every publish fetches and checks out the whole branch. At 21:20Z on 2026-12-09 it held
// 1.27 GB: 735 MB in pr-<N>/ folders, of which 678 MB is the whole galleries of 7 open PRs at about
// 97 MB each and 57 MB is kept for good in the 44 folders with KEPT, and 539 MB of main's galleries.
// Kept files grow it by up to MAX_BYTES with each merged PR that links images. Each PR closed in the
// last GRACE_MS holds up to MAX_BYTES more: 46 of the 111 PRs closed in the 48 hours before then
// declared shots, so at that rate the grace holds at most about 770 MB.
// The publish step took a median of 1.4 to 2.1 minutes in that day's busy hours. The runner has 14 GB
// of disk, and a publish writes the branch twice, once as a pack and once as files. Move whole
// galleries and kept files to release assets or another store, so a publish fetches only what it
// writes, when that median passes 3 minutes or the branch passes 3 GB.
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { links, parse, PROOF_PATH } = require("./show-and-tell.cjs");

const MAX_FILES = 24; // linked files kept per PR body
const MAX_BYTES = 16 << 20; // bytes of linked files kept per PR body: three GIFs of up to 5 MB, plus stills
const MAX_JSON = 32 << 20; // bytes read from open.json or closed.json
// How long a closed PR keeps the shots its show block names. A PR may merge before its gallery
// publishes, since the gallery is not a required check and waits for a runner, and its author links
// the images after that.
const GRACE_MS = 48 * 60 * 60 * 1000;
const CLOSED_AT = /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$/;
const PR_DIR = /^pr-([1-9][0-9]{0,5})$/;
const SHA = /^[0-9a-f]{7}$/;

const isDir = (p) => {
  try { return fs.lstatSync(p).isDirectory(); } catch { return false; }
};
const isFile = (p) => {
  try { return fs.lstatSync(p).isFile(); } catch { return false; }
};
const list = (p) => (isDir(p) ? fs.readdirSync(p) : []);
const readJson = (file) => {
  const st = fs.statSync(file);
  if (st.size > MAX_JSON) throw new Error(`${path.basename(file)} is over ${MAX_JSON} bytes`);
  const v = JSON.parse(fs.readFileSync(file, "utf8"));
  if (!v || typeof v !== "object" || Array.isArray(v)) throw new Error(`${path.basename(file)} is not an object`);
  return v;
};

// A closed.json entry as {body, closedAt}: closedAt in epoch ms, or null for a PR that is gone. Null
// for an entry of any other shape.
function closedEntry(v) {
  if (!v || typeof v !== "object" || typeof v.body !== "string") return null;
  if (v.closed_at === null) return { body: v.body, closedAt: null };
  if (typeof v.closed_at !== "string" || !CLOSED_AT.test(v.closed_at)) return null;
  const closedAt = Date.parse(v.closed_at);
  return Number.isNaN(closedAt) ? null : { body: v.body, closedAt };
}

// The main gallery that a gallery's proof.json names as its before, or null.
function beforeOf(manifest) {
  try {
    const before = JSON.parse(fs.readFileSync(manifest, "utf8")).before;
    const m = typeof before === "string" && /\/main\/([0-9a-f]{7})\/$/.exec(before);
    return m ? m[1] : null;
  } catch {
    return null; // a broken manifest names no before
  }
}

// The files a closed PR's show block names, in each of its galleries that holds a proof.json and in
// the main gallery that one compares against, and those proof.json files. Its own publishes leave a
// proof.json only in its newest gallery, and this keeps it there, so later publishes find it again.
function declared(tree, n, body) {
  const names = parse(body).entries.filter((e) => e.kind === "file").map((e) => e.file);
  const paths = [];
  const manifests = [];
  for (const sha of list(path.join(tree, `pr-${n}`))) {
    const manifest = `pr-${n}/${sha}/proof.json`;
    if (!SHA.test(sha) || !isFile(path.join(tree, manifest))) continue;
    manifests.push(manifest);
    const before = beforeOf(path.join(tree, manifest));
    for (const dir of before ? [`pr-${n}/${sha}`, `main/${before}`] : [`pr-${n}/${sha}`]) {
      for (const f of names) if (PROOF_PATH.test(`${dir}/${f}`)) paths.push(`${dir}/${f}`);
    }
  }
  return { paths, manifests };
}

// The first of `paths` that exist, within the caps. Returns [kept, dropped].
function capped(tree, paths, maxFiles, maxBytes) {
  const kept = [];
  let bytes = 0;
  let dropped = 0;
  for (const p of paths) {
    const f = path.join(tree, p);
    if (!isFile(f)) continue;
    const size = fs.statSync(f).size;
    if (kept.length >= maxFiles || bytes + size > maxBytes) { dropped++; continue; }
    kept.push(p);
    bytes += size;
  }
  return [kept, dropped];
}

// Deletes every file under dir/<sha>/ whose branch path is not in keep, then the folders left empty.
function pruneFolder(tree, rel, keep) {
  const dir = path.join(tree, rel);
  let removed = 0;
  for (const name of list(dir)) {
    const p = `${rel}/${name}`;
    const f = path.join(tree, p);
    if (isDir(f)) {
      for (const inner of list(f)) {
        const q = `${p}/${inner}`;
        if (!keep.has(q)) { fs.rmSync(path.join(tree, q), { recursive: true, force: true }); removed++; }
      }
      if (!list(f).length) fs.rmdirSync(f);
    } else if (!keep.has(p)) {
      fs.rmSync(f, { force: true });
      removed++;
    }
  }
  return removed;
}

// prune({tree, dest, repo, open, closed, failed, now}): see the top of the file. now is the time in
// epoch ms. Returns a report of lines that hold only numbers and counts.
function prune({ tree, dest, repo, open = {}, closed = {}, failed = [], now = Date.now(), maxFiles = MAX_FILES, maxBytes = MAX_BYTES }) {
  const report = [];
  const destMatch = /^(?:pr-([1-9][0-9]{0,5})|main)\/([0-9a-f]{7})$/.exec(dest);
  if (!destMatch) throw new Error("bad dest");
  const current = destMatch[1] || null;
  const failedSet = new Set(failed.map(String));

  // Each body's links: every open PR's, and each PR folder's: a closed PR's from its body, with its
  // declared shots, until the grace ends, then once more into KEPT, and after that from KEPT.
  const prs = list(tree).map((d) => PR_DIR.exec(d)).filter(Boolean).map((m) => m[1]);
  const keep = new Set();
  const kept = {}; // closed PR -> its links, to write to KEPT
  const skip = new Set(); // PR folders whose body could not be read
  const grace = new Set(); // PRs closed less than GRACE_MS ago
  for (const n of new Set([...prs, ...Object.keys(open).filter((k) => /^[1-9][0-9]{0,5}$/.test(k))])) {
    let paths;
    const keptFile = path.join(tree, `pr-${n}`, "KEPT");
    if (Object.hasOwn(open, n)) paths = links(open[n], repo);
    else if (Object.hasOwn(closed, n)) {
      const c = closedEntry(closed[n]);
      if (!c) { skip.add(n); continue; }
      paths = links(c.body, repo);
      if (c.closedAt !== null && now - c.closedAt < GRACE_MS) {
        grace.add(n);
        const d = declared(tree, n, c.body);
        // A file both linked and declared counts once against the caps.
        paths = [...new Set([...paths, ...d.paths])];
        d.manifests.forEach((p) => keep.add(p));
      }
    } else if (isFile(keptFile)) paths = fs.readFileSync(keptFile, "utf8").split("\n").filter((p) => PROOF_PATH.test(p));
    else { skip.add(n); continue; }
    const [mine, dropped] = capped(tree, paths, maxFiles, maxBytes);
    mine.forEach((p) => keep.add(p));
    if (!Object.hasOwn(open, n) && !grace.has(n)) kept[n] = mine;
    const what = grace.has(n) ? `linked or declared files, closed less than ${GRACE_MS / 3600000} h ago` : "linked files";
    if (mine.length || dropped || grace.has(n)) report.push(`pr-${n}: keeps ${mine.length} ${what}${dropped ? `, drops ${dropped} past the cap` : ""}`);
  }
  for (const n of failedSet) skip.add(n);
  if (skip.size) {
    report.push(`nothing pruned: the body of ${[...skip].map((n) => `#${n}`).join(", ")} is unread, and may link files anywhere`);
    return report;
  }

  // PR folders.
  for (const n of prs) {
    const rel = `pr-${n}`;
    if (Object.hasOwn(open, n) && n !== current) continue;
    if (n === current) {
      // The publishing PR: its new gallery whole, its older ones down to their linked files.
      const own = new Set(keep);
      for (const name of list(path.join(tree, rel))) if (`${rel}/${name}` === dest) list(path.join(tree, dest)).forEach((f) => own.add(`${dest}/${f}`));
      pruneFolder(tree, rel, own);
      continue;
    }
    if (grace.has(n)) {
      // Closed less than GRACE_MS ago: its linked and declared files, with no KEPT yet.
      pruneFolder(tree, rel, keep);
      continue;
    }
    // A closed PR: its linked files and KEPT, which records its body's links for good.
    const mine = kept[n] || [];
    pruneFolder(tree, rel, new Set([...keep, `${rel}/KEPT`]));
    if (!list(path.join(tree, rel)).filter((f) => f !== "KEPT").length && !mine.length) {
      fs.rmSync(path.join(tree, rel), { recursive: true, force: true });
      report.push(`${rel}: closed, links nothing, removed`);
    } else {
      fs.writeFileSync(path.join(tree, rel, "KEPT"), mine.map((p) => p + "\n").join(""));
    }
  }

  // main/: whole galleries that main or an open PR shows, linked files of the rest.
  const whole = new Set();
  for (const f of ["HISTORY", "LATEST"]) {
    const p = path.join(tree, "main", f);
    if (isFile(p)) fs.readFileSync(p, "utf8").split("\n").filter((s) => SHA.test(s)).forEach((s) => whole.add(s));
  }
  if (!current) whole.add(destMatch[2]);
  for (const n of prs) {
    if (!Object.hasOwn(open, n)) continue;
    for (const sha of list(path.join(tree, `pr-${n}`))) {
      const j = path.join(tree, `pr-${n}`, sha, "proof.json");
      const before = isFile(j) && beforeOf(j);
      if (before) whole.add(before);
    }
  }
  const mainKeep = new Set(keep);
  for (const name of list(path.join(tree, "main"))) {
    if (!isDir(path.join(tree, "main", name))) { mainKeep.add(`main/${name}`); continue; }
    if (whole.has(name)) list(path.join(tree, "main", name)).forEach((f) => mainKeep.add(`main/${name}/${f}`));
  }
  pruneFolder(tree, "main", mainKeep);
  return report;
}

function main(argv) {
  const [tree, dest, repo, openFile, closedFile, failedFile] = argv;
  if (!failedFile) {
    console.error("usage: proof-keep.cjs <tree> <dest> <repo> <open.json> <closed.json> <failed>");
    return 2;
  }
  const failed = fs.readFileSync(failedFile, "utf8").split("\n").filter((l) => /^[1-9][0-9]{0,5}$/.test(l));
  const report = prune({ tree, dest, repo, open: readJson(openFile), closed: readJson(closedFile), failed });
  for (const line of report) console.log(line);
  return 0;
}

if (require.main === module) process.exitCode = main(process.argv.slice(2));

module.exports = { prune, MAX_FILES, MAX_BYTES };
