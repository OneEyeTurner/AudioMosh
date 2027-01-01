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
// no more. A changed Rust or Cargo file is macOS code when it holds `target_os = "macos"`, on
// the base branch or in the PR: the changes job lists those files with git grep. So is a path when one of its
// parts names the OS: macos, apple, darwin, osa, or a .plist file. A macOS module with neither,
// gated only by its parent's `mod` line, is invisible here: give it `#![cfg(target_os = "macos")]`.
//
//   node changes.cjs <changed files> [<macOS files>]
//     The changes job (.github/workflows/ci.yml). The changed files are NUL-separated, as
//     `git diff -z --name-only --no-renames` writes them. The macOS files are NUL-separated
//     too, each as `<commit>:<path>`, as `git grep -lz <pattern> <commit>...` writes them. Prints `code=true` or `code=false`, then
//     `mac=true` or `mac=false`.
"use strict";

const fs = require("node:fs");

const designOnly = (paths) => paths.length > 0 && paths.every((p) => p.startsWith("docs/design/"));

const MAC_WORD = /(^|[^a-z])(macos|apple|darwin|osa)([^a-z]|$)|\.plist$/i;
const touchesMac = (paths, macFiles = []) => {
  const mac = new Set(macFiles);
  return paths.some((p) => MAC_WORD.test(p) || mac.has(p));
};
const list = (file) => fs.readFileSync(file, "utf8").split("\0").filter(Boolean);

if (require.main === module) {
  const paths = list(process.argv[2]);
  const macFiles = process.argv[3] ? list(process.argv[3]).map((f) => f.slice(f.indexOf(":") + 1)) : [];
  console.log(`code=${!designOnly(paths)}`);
  console.log(`mac=${touchesMac(paths, macFiles)}`);
}

module.exports = { designOnly, touchesMac };
