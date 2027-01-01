// changes.cjs: says whether a PR changes anything that the build and test jobs of ci.yml read.
// Nothing under docs/design/ is: those are design notes and their images. A PR that changes only
// such files gets `code=false`, and ci.yml then skips its heavy jobs. Any doubt says `code=true`:
// an empty list, or one path anywhere else. A list that cannot be read fails the job, and ci.yml
// runs every job when this one fails.
//
// It also says whether the PR changes code that only macOS builds, as `mac=true`. The account
// runs at most 5 macOS jobs at once, so ci.yml tests a PR on macOS only then, or when the PR has
// the `mac` label (docs/releasing.md, When CI waits for a runner). Main's run tests every push on
// macOS, and `rust (macos-latest)` is not a required check, so a miss here costs a red main and
// no more. A path is macOS code when one of its parts names the OS: macos, apple, darwin, osa,
// or a .plist file. Add a word here when a macOS module gets a name without one.
//
//   node changes.cjs <changed files>
//     The changes job (.github/workflows/ci.yml). The changed files are NUL-separated, as
//     `git diff -z --name-only --no-renames` writes them. Prints `code=true` or `code=false`, then
//     `mac=true` or `mac=false`.
"use strict";

const fs = require("node:fs");

const designOnly = (paths) => paths.length > 0 && paths.every((p) => p.startsWith("docs/design/"));

const MAC_WORD = /(^|[^a-z])(macos|apple|darwin|osa)([^a-z]|$)|\.plist$/i;
const touchesMac = (paths) => paths.some((p) => MAC_WORD.test(p));

if (require.main === module) {
  const paths = fs.readFileSync(process.argv[2], "utf8").split("\0").filter(Boolean);
  console.log(`code=${!designOnly(paths)}`);
  console.log(`mac=${touchesMac(paths)}`);
}

module.exports = { designOnly, touchesMac };
