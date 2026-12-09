// What the changes job of ci.yml decides. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const { designOnly } = require("../changes.cjs");

const SCRIPT = path.join(__dirname, "..", "changes.cjs");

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
  ];
  for (const paths of code) assert.equal(designOnly(paths), false, JSON.stringify(paths));
});

test("the CLI reads the NUL-separated list that git diff -z writes", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "changes-"));
  const run = (paths) => {
    const file = path.join(dir, "changed.txt");
    fs.writeFileSync(file, paths.map((p) => `${p}\0`).join(""));
    return spawnSync(process.execPath, [SCRIPT, file], { encoding: "utf8" });
  };
  assert.equal(run(["docs/design/a.md", "docs/design/b c.md"]).stdout, "code=false\n");
  assert.equal(run(["docs/design/a.md", "crates/mosh-core/src/room.rs"]).stdout, "code=true\n");
  assert.equal(run([]).stdout, "code=true\n");
  const missing = spawnSync(process.execPath, [SCRIPT, path.join(dir, "none.txt")], { encoding: "utf8" });
  fs.rmSync(dir, { recursive: true, force: true });
  assert.equal(missing.status, 1);
  assert.equal(missing.stdout, "");
});
