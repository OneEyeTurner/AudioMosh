// changes.cjs: says whether a PR changes anything that the build and test jobs of ci.yml read.
// Nothing under docs/design/ is: those are design notes and their images. A PR that changes only
// such files gets `code=false`, and ci.yml then skips its heavy jobs. Any doubt says `code=true`:
// an empty list, or one path anywhere else. A list that cannot be read fails the job, and ci.yml
// runs every job when this one fails.
//
//   node changes.cjs <changed files>
//     The changes job (.github/workflows/ci.yml). The changed files are NUL-separated, as
//     `git diff -z --name-only --no-renames` writes them. Prints `code=true` or `code=false`.
"use strict";

const fs = require("node:fs");

const designOnly = (paths) => paths.length > 0 && paths.every((p) => p.startsWith("docs/design/"));

if (require.main === module) {
  const paths = fs.readFileSync(process.argv[2], "utf8").split("\0").filter(Boolean);
  console.log(`code=${!designOnly(paths)}`);
}

module.exports = { designOnly };
