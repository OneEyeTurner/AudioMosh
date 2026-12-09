// proof-keep.cjs: what a publish keeps on the proof branch. Run with `node --test .github/scripts/test/*.test.cjs`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { prune } = require("../proof-keep.cjs");

const SCRIPT = path.join(__dirname, "..", "proof-keep.cjs");
const REPO = "OneEyeTurner/AudioMosh";
const RAW = `https://raw.githubusercontent.com/${REPO}/proof`;
const img = (p) => `<img src="${RAW}/${p}" width="400">`;
const GALLERY = ["a-room.png", "b-bars.png", "c.gif", "c.webm", "d-stages.svg", "e.webp", "proof.json", "checks.txt"];
const NOW = Date.parse("2026-12-09T20:00:00Z");
const MIN = 60 * 1000;
const HOUR = 60 * MIN;
// iso(ms): a time as the GitHub API writes it.
const iso = (ms) => new Date(ms).toISOString().replace(/\.[0-9]{3}Z$/, "Z");
// shut(body, ago): a closed.json entry for a PR closed `ago` ms before NOW, a year ago by default.
const shut = (body, ago = 365 * 24 * HOUR) => ({ body, closed_at: iso(NOW - ago) });
// show(...names): a body whose show block declares those gallery files.
const show = (...names) => `## Show and tell\n\nWhat changes.\n\n\`\`\`show\n${names.map((f) => `${f}: the shot of ${f}`).join("\n")}\n\`\`\`\n`;

// add(dir, files): writes files into a checkout. Each entry is a path, or [path, content].
function add(dir, files) {
  for (const f of files) {
    const [p, c] = Array.isArray(f) ? f : [f, "x"];
    fs.mkdirSync(path.join(dir, path.dirname(p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), c);
  }
  return dir;
}
// tree(files): a temp checkout of the proof branch.
const tree = (files) => add(fs.mkdtempSync(path.join(os.tmpdir(), "proof-")), files);
const gallery = (folder, before) => GALLERY.map((f) => (f === "proof.json" && before ? [`${folder}/${f}`, JSON.stringify({ before })] : `${folder}/${f}`));
// Every file left, sorted, as branch paths.
function files(dir, rel = "") {
  const out = [];
  for (const name of fs.readdirSync(path.join(dir, rel))) {
    const p = rel ? `${rel}/${name}` : name;
    if (fs.statSync(path.join(dir, p)).isDirectory()) out.push(...files(dir, p));
    else out.push(p);
  }
  return out.sort();
}

test("a linked file survives a new push and the merge; an unlinked one is pruned", () => {
  const dir = tree([...gallery("pr-81/aaaaaaa"), ...gallery("main/1111111"), ["main/HISTORY", "1111111\n"], ["main/LATEST", "1111111\n"]]);
  const body = `## Show and tell\n\n${img("pr-81/aaaaaaa/b-bars.png")} ${img("pr-81/aaaaaaa/c.webm")}`;

  // A new push: the gallery of bbbbbbb lands beside aaaaaaa.
  add(dir, gallery("pr-81/bbbbbbb"));
  prune({ tree: dir, dest: "pr-81/bbbbbbb", repo: REPO, open: { 81: body } });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-81/aaaaaaa")), ["pr-81/aaaaaaa/b-bars.png", "pr-81/aaaaaaa/c.webm"]);
  assert.equal(files(dir).filter((p) => p.startsWith("pr-81/bbbbbbb")).length, GALLERY.length);

  // The merge: main publishes 2222222, and #81 is closed. Its body is read once, into KEPT.
  add(dir, [...gallery("main/2222222"), ["main/HISTORY", "2222222\n1111111\n"], ["main/LATEST", "2222222\n"]]);
  prune({ tree: dir, dest: "main/2222222", repo: REPO, open: {}, closed: { 81: shut(body) }, now: NOW });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-81/")), ["pr-81/KEPT", "pr-81/aaaaaaa/b-bars.png", "pr-81/aaaaaaa/c.webm"]);
  assert.equal(fs.readFileSync(path.join(dir, "pr-81/KEPT"), "utf8"), "pr-81/aaaaaaa/b-bars.png\npr-81/aaaaaaa/c.webm\n");

  // Later publishes read KEPT and never ask for the body again.
  add(dir, [["main/HISTORY", "3333333\n"], ["main/LATEST", "3333333\n"]]);
  prune({ tree: dir, dest: "main/3333333", repo: REPO, open: {}, closed: {} });
  assert.deepEqual(files(dir), ["main/HISTORY", "main/LATEST", "pr-81/KEPT", "pr-81/aaaaaaa/b-bars.png", "pr-81/aaaaaaa/c.webm"]);
});

test("the publishing PR keeps its new gallery whole, other open PRs stay as they are", () => {
  const dir = tree([...gallery("pr-81/aaaaaaa"), ...gallery("pr-81/bbbbbbb"), ...gallery("pr-82/ccccccc"), ...gallery("pr-82/ddddddd"), "pr-81/KEPT"]);
  prune({ tree: dir, dest: "pr-81/bbbbbbb", repo: REPO, open: { 81: "no links", 82: "" } });
  const left = files(dir);
  assert.equal(left.filter((p) => p.startsWith("pr-81/aaaaaaa")).length, 0);
  assert.equal(left.filter((p) => p.startsWith("pr-81/bbbbbbb")).length, GALLERY.length);
  assert.ok(!left.includes("pr-81/KEPT"), "a reopened PR's KEPT goes");
  assert.equal(left.filter((p) => p.startsWith("pr-82/")).length, 2 * GALLERY.length);
});

test("main keeps HISTORY, LATEST and open PRs' befores whole, and of the rest only linked files", () => {
  const dir = tree([
    ...gallery("main/1111111"), ...gallery("main/2222222"), ...gallery("main/3333333"), ...gallery("main/4444444"),
    ["main/HISTORY", "1111111\nnot-a-sha\n"], ["main/LATEST", "1111111\n"],
    ...gallery("pr-82/ccccccc", `${RAW}/main/2222222/`), ...gallery("pr-83/eeeeeee"),
  ]);
  prune({
    tree: dir, dest: "pr-82/ccccccc", repo: REPO,
    open: { 82: "", 83: img("main/3333333/a-room.png") + img("main/3333333/missing.png") },
  });
  const left = files(dir).filter((p) => p.startsWith("main/"));
  assert.equal(left.filter((p) => p.startsWith("main/1111111/")).length, GALLERY.length);
  assert.equal(left.filter((p) => p.startsWith("main/2222222/")).length, GALLERY.length);
  assert.deepEqual(left.filter((p) => p.startsWith("main/3333333/")), ["main/3333333/a-room.png"]);
  assert.deepEqual(left.filter((p) => p.startsWith("main/4444444/")), []);
  assert.ok(left.includes("main/HISTORY") && left.includes("main/LATEST"));
});

test("a closed PR that links nothing is removed; one whose files others link keeps them", () => {
  const dir = tree([...gallery("pr-70/aaaaaaa"), ...gallery("pr-71/bbbbbbb"), ...gallery("pr-72/ccccccc")]);
  prune({
    tree: dir, dest: "pr-72/ccccccc", repo: REPO,
    open: { 72: img("pr-71/bbbbbbb/e.webp") }, closed: { 70: shut("## Why\n\nNo images."), 71: shut("") }, now: NOW,
  });
  const left = files(dir);
  assert.ok(!left.some((p) => p.startsWith("pr-70/")));
  assert.deepEqual(left.filter((p) => p.startsWith("pr-71/")), ["pr-71/KEPT", "pr-71/bbbbbbb/e.webp"]);
  assert.equal(fs.readFileSync(path.join(dir, "pr-71/KEPT"), "utf8"), "");
});

test("an unread body prunes nothing at all, since it may link files anywhere", () => {
  // #69 is closed with an empty KEPT, and only #70's body keeps its image alive.
  const dir = tree([...gallery("pr-69/9999999"), ["pr-69/KEPT", ""], ...gallery("pr-70/aaaaaaa"), ...gallery("main/4444444"),
    ...gallery("pr-72/bbbbbbb"), ...gallery("pr-72/ccccccc")]);
  const n = files(dir).length;
  const report = prune({ tree: dir, dest: "pr-72/ccccccc", repo: REPO, open: { 72: "" }, failed: ["70"] });
  assert.equal(files(dir).length, n);
  assert.deepEqual(report, ["nothing pruned: the body of #70 is unread, and may link files anywhere"]);
  // A folder with no KEPT and no body given counts as unread too.
  prune({ tree: dir, dest: "pr-72/ccccccc", repo: REPO, open: { 72: "" } });
  assert.equal(files(dir).length, n);
});

test("an open PR with no folder, such as a fork's, keeps what its body links", () => {
  const dir = tree([...gallery("main/4444444"), ...gallery("pr-72/ccccccc"), ["main/HISTORY", "1111111\n"]]);
  prune({ tree: dir, dest: "pr-72/ccccccc", repo: REPO, open: { 72: "", 90: img("main/4444444/a-room.png"), "x": img("main/4444444/c.gif") } });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("main/4444444/")), ["main/4444444/a-room.png"]);
});

test("the caps hold per body, in link order", () => {
  const dir = tree([...gallery("pr-70/aaaaaaa"), ["pr-70/aaaaaaa/big.png", "y".repeat(100)], ...gallery("pr-72/ccccccc")]);
  const body = ["a-room.png", "big.png", "b-bars.png", "c.gif", "c.webm"].map((f) => img(`pr-70/aaaaaaa/${f}`)).join("\n");
  prune({ tree: dir, dest: "pr-72/ccccccc", repo: REPO, open: { 72: "" }, closed: { 70: shut(body) }, now: NOW, maxFiles: 3, maxBytes: 50 });
  // big.png passes the byte cap and is dropped; the file cap stops at three.
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-70/aaaaaaa")), ["pr-70/aaaaaaa/a-room.png", "pr-70/aaaaaaa/b-bars.png", "pr-70/aaaaaaa/c.gif"]);
});

test("hostile bodies and KEPT lines keep nothing outside the pattern", () => {
  const dir = tree([...gallery("pr-70/aaaaaaa"), ["pr-70/KEPT", "pr-70/aaaaaaa/a-room.png\n../../etc/passwd\npr-70/aaaaaaa/proof.json\n"],
    ...gallery("pr-71/bbbbbbb"), ...gallery("pr-72/ccccccc"), "outside.txt", "pr-x/aaaaaaa/a.png"]);
  const evil = [
    `${RAW}/pr-71/bbbbbbb/../../outside.txt`, `${RAW}/pr-71/bbbbbbb/proof.json`, `https://raw.githubusercontent.com/evil/repo/proof/pr-71/bbbbbbb/c.gif`,
    `${RAW}/pr-71/bbbbbbb/C.GIF`, `${RAW}/pr-71/bbbbbbb`,
  ].join(" ");
  prune({ tree: dir, dest: "pr-72/ccccccc", repo: REPO, open: { 72: "" }, closed: { 71: shut(evil) }, now: NOW });
  const left = files(dir);
  assert.deepEqual(left.filter((p) => p.startsWith("pr-70/")), ["pr-70/KEPT", "pr-70/aaaaaaa/a-room.png"]);
  assert.ok(!left.some((p) => p.startsWith("pr-71/")));
  // Only pr-<N> and main/ are pruned: anything else on the branch is left alone.
  assert.ok(left.includes("outside.txt") && left.includes("pr-x/aaaaaaa/a.png"));
  assert.throws(() => prune({ tree: dir, dest: "../x", repo: REPO }), /bad dest/);
});

test("the CLI reads its files as proof.sh writes them", () => {
  const dir = tree([...gallery("pr-81/aaaaaaa"), ...gallery("pr-81/bbbbbbb"), ...gallery("pr-70/ccccccc"), ...gallery("pr-71/ddddddd")]);
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "proof-work-"));
  fs.writeFileSync(path.join(work, "open.json"), JSON.stringify({ 81: img("pr-81/aaaaaaa/d-stages.svg") }));
  fs.writeFileSync(path.join(work, "closed.json"), JSON.stringify({ 70: shut(img("pr-70/ccccccc/a-room.png")), 71: { body: "", closed_at: iso(Date.now() - 6 * MIN) } }));
  fs.writeFileSync(path.join(work, "failed"), "");
  const r = spawnSync(process.execPath, [SCRIPT, dir, "pr-81/bbbbbbb", REPO, ...["open.json", "closed.json", "failed"].map((f) => path.join(work, f))], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /pr-81: keeps 1 linked files/);
  assert.match(r.stdout, /pr-70: keeps 1 linked files/);
  // The CLI reads the clock: #71 closed 6 minutes ago, and declares nothing yet.
  assert.match(r.stdout, /pr-71: keeps 0 linked or declared files, closed less than 48 h ago/);
  assert.ok(!r.stdout.includes("<img"), "the report holds no body text");
  const left = files(dir);
  assert.deepEqual(left.filter((p) => p.startsWith("pr-70/")), ["pr-70/KEPT", "pr-70/ccccccc/a-room.png"]);
  assert.deepEqual(left.filter((p) => p.startsWith("pr-81/aaaaaaa")), ["pr-81/aaaaaaa/d-stages.svg"]);
  assert.deepEqual(left.filter((p) => p.startsWith("pr-71/")), ["pr-71/ddddddd/proof.json"]);
  assert.equal(spawnSync(process.execPath, [SCRIPT], { encoding: "utf8" }).status, 2);
});

test("a PR closed 6 minutes ago keeps the shots its show block names, before it links any", () => {
  // #187 merged at 19:16 and its gallery published at 19:22; the next publish came at 19:42. Its gallery
  // compares against main/1111111, which main no longer keeps whole.
  const dir = tree([...gallery("pr-187/aaaaaaa", `${RAW}/main/1111111/`), ...gallery("main/1111111"), ...gallery("main/2222222"),
    ["main/HISTORY", "2222222\n"], ["main/LATEST", "2222222\n"]]);
  const body = show("a-room", "c.gif");
  const report = prune({ tree: dir, dest: "main/2222222", repo: REPO, open: {}, closed: { 187: shut(body, 6 * MIN) }, now: NOW });
  const want = ["main/1111111/a-room.png", "main/1111111/c.gif", "pr-187/aaaaaaa/a-room.png", "pr-187/aaaaaaa/c.gif", "pr-187/aaaaaaa/proof.json"];
  const mine = () => files(dir).filter((p) => p.startsWith("pr-187/") || p.startsWith("main/1111111/"));
  assert.deepEqual(mine(), want);
  assert.deepEqual(report, ["pr-187: keeps 4 linked or declared files, closed less than 48 h ago"]);
  // No KEPT yet, so the next publish reads the body again, and finds the gallery by its proof.json.
  prune({ tree: dir, dest: "main/2222222", repo: REPO, open: {}, closed: { 187: shut(body, 2 * HOUR) }, now: NOW });
  assert.deepEqual(mine(), want);
});

test("a PR closed long ago that links nothing loses its folder", () => {
  const dir = tree([...gallery("pr-187/aaaaaaa"), ...gallery("main/1111111"), ["main/HISTORY", "1111111\n"]]);
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 187: shut(show("a-room"), 48 * HOUR + MIN) }, now: NOW });
  assert.ok(!files(dir).some((p) => p.startsWith("pr-187")));
});

test("the grace keeps only the newest gallery's declared files, within the caps, after what the body links", () => {
  // aaaaaaa is an older gallery, already down to what the body linked; bbbbbbb is the newest, with its proof.json.
  const dir = tree([["pr-187/aaaaaaa/a-room.png", "x"], ["pr-187/aaaaaaa/b-bars.png", "x"], ...gallery("pr-187/bbbbbbb"),
    ...gallery("main/1111111"), ["main/HISTORY", "1111111\n"]]);
  const body = `${img("pr-187/aaaaaaa/a-room.png")}\n\n${show("b-bars", "c.gif", "c.webm", "e.webp", "z-missing")}`;
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 187: shut(body, HOUR) }, now: NOW, maxFiles: 3 });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-187/")),
    ["pr-187/aaaaaaa/a-room.png", "pr-187/bbbbbbb/b-bars.png", "pr-187/bbbbbbb/c.gif", "pr-187/bbbbbbb/proof.json"]);
});

test("a file both linked and declared counts once against the caps", () => {
  const dir = tree([...gallery("pr-187/aaaaaaa"), ...gallery("main/1111111"), ["main/HISTORY", "1111111\n"]]);
  const body = `${img("pr-187/aaaaaaa/b-bars.png")}\n\n${show("b-bars", "c.gif")}`;
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 187: shut(body, HOUR) }, now: NOW, maxFiles: 2 });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-187/")), ["pr-187/aaaaaaa/b-bars.png", "pr-187/aaaaaaa/c.gif", "pr-187/aaaaaaa/proof.json"]);
});

test("the images an author links within the grace outlive it", () => {
  const dir = tree([...gallery("pr-187/ccccccc", `${RAW}/main/2222222/`), ...gallery("main/1111111"), ...gallery("main/2222222"),
    ["main/HISTORY", "1111111\n"], ["main/LATEST", "1111111\n"]]);
  const linked = show("b-bars", "e.webp") + img("pr-187/ccccccc/b-bars.png") + img("main/2222222/a-room.png");
  // 47 hours after the close: the declared and the linked files.
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 187: shut(linked, 47 * HOUR) }, now: NOW });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-187/")),
    ["pr-187/ccccccc/b-bars.png", "pr-187/ccccccc/e.webp", "pr-187/ccccccc/proof.json"]);
  assert.deepEqual(files(dir).filter((p) => p.startsWith("main/2222222/")),
    ["main/2222222/a-room.png", "main/2222222/b-bars.png", "main/2222222/e.webp"]);
  // 48 hours after: its body is read into KEPT, and only the linked files stay.
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 187: shut(linked, 48 * HOUR) }, now: NOW });
  assert.deepEqual(files(dir).filter((p) => p.startsWith("pr-187/")), ["pr-187/KEPT", "pr-187/ccccccc/b-bars.png"]);
  assert.deepEqual(files(dir).filter((p) => p.startsWith("main/2222222/")), ["main/2222222/a-room.png"]);
});

test("a closed entry with no body or a close time of another shape prunes nothing", () => {
  const dir = tree([...gallery("pr-70/aaaaaaa"), ...gallery("pr-71/bbbbbbb"), ...gallery("main/1111111"), ["main/HISTORY", "1111111\n"]]);
  const n = files(dir).length;
  for (const bad of ["", { closed_at: null }, { body: "", closed_at: "2026-12-09" }, { body: "", closed_at: 1765310000000 }, { body: "", closed_at: "2026-13-45T99:99:99Z" }]) {
    const report = prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 70: shut(""), 71: bad }, now: NOW });
    assert.equal(files(dir).length, n, JSON.stringify(bad));
    assert.deepEqual(report, ["nothing pruned: the body of #71 is unread, and may link files anywhere"]);
  }
  // A PR that is gone has no close time, and links nothing.
  prune({ tree: dir, dest: "main/1111111", repo: REPO, open: {}, closed: { 70: shut(""), 71: { body: "", closed_at: null } }, now: NOW });
  assert.ok(!files(dir).some((p) => p.startsWith("pr-70") || p.startsWith("pr-71")));
});
