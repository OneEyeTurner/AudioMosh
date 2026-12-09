// What the changes job of ci.yml decides. Run with `node --test .github/scripts/test/`.
const test = require("node:test");
const assert = require("node:assert/strict");
const { designOnly } = require("../changes.cjs");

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
