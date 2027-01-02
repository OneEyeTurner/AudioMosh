#!/usr/bin/env bash
# proof.sh prepare|verdict|publish: the proof job's manifest, comment and upload (.github/workflows/ci.yml).
#   prepare  completes target/verify/proof/proof.json with the PR, commit and URLs, and writes
#            comment.md. Reads only public URLs. Run proof-scan.sh after it, before publish.
#   verdict  puts the journeys' result in the PR's sticky comment before the scan and the publish, so
#            it can be read even when they never finish. It sends the result line and each journey's
#            name and pass or fail, and no file of the gallery. Needs GH_TOKEN.
#   publish  pushes the gallery to the orphan branch `proof`, under pr-<N>/<short sha>/ or
#            main/<short sha>/, then creates or edits the PR's sticky comment. Needs GH_TOKEN.
# The branch is always one parentless commit, force-pushed, so old galleries leave no history behind.
# It keeps the newest gallery of each open PR, main's last 3 and those open PRs compare against, and
# of every other gallery only the files a PR body links, so images pasted into a PR body outlive later
# pushes and the merge. For 48 hours after a PR closes, it also keeps the shots its show block names,
# so its author can still paste them. proof-keep.cjs does that pruning.
# A publish downloads no image: it fetches the branch's trees and the few small files the pruning reads,
# and stands an empty file of the right size in for every other (stubs). So its cost does not grow
# with the branch, and losing the push to another publisher costs seconds.
# Env: PROOF_REPO (owner/name), PROOF_SHA (the PR's head commit, or main's), PROOF_PR (empty on main),
#      PROOF_RUN (the run's URL).
set -euo pipefail
# A failed command substitution, such as a gh api call, stops the script too.
shopt -s inherit_errexit

cd "$(git rev-parse --show-toplevel)"
P=$PWD/target/verify/proof
KEEP=$PWD/.github/scripts/proof-keep.cjs
BRANCH=proof
MARK='<!-- audiomosh-proof -->'
KEEP_MAIN=3

[[ $PROOF_REPO =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || { echo "bad PROOF_REPO" >&2; exit 2; }
[[ $PROOF_SHA =~ ^[0-9a-f]{40}$ ]] || { echo "bad PROOF_SHA" >&2; exit 2; }
[[ ${PROOF_PR:-} =~ ^[0-9]*$ ]] || { echo "bad PROOF_PR" >&2; exit 2; }
PR=${PROOF_PR:-}
SHORT=${PROOF_SHA:0:7}
if [ -n "$PR" ]; then DEST=pr-$PR/$SHORT; else DEST=main/$SHORT; fi
RAW=https://raw.githubusercontent.com/$PROOF_REPO/$BRANCH
BASE=$RAW/$DEST/
GIT_URL=https://github.com/$PROOF_REPO.git

# img <url> <alt> <width>
img() { printf '<img src="%s" alt="%s" width="%s">' "$1" "$2" "$3"; }

prepare() {
  [ -s "$P/proof.json" ] || { echo "no $P/proof.json: ci.sh did not finish" >&2; exit 1; }
  # main's newest gallery, for the before and after. Absent until main has published one.
  local latest before='' main_json='{}'
  latest=$(curl -fsSL "$RAW/main/LATEST" 2>/dev/null | head -c 7 || true)
  if [[ $latest =~ ^[0-9a-f]{7}$ ]] && [ "$latest" != "$SHORT" ]; then
    before=$RAW/main/$latest/
    main_json=$(curl -fsSL "${before}proof.json" 2>/dev/null || echo '{}')
    jq -e . >/dev/null 2>&1 <<<"$main_json" || main_json='{}'
  fi
  jq -c --arg pr "$PR" --arg commit "$SHORT" --arg base "$BASE" --arg before "$before" --arg run "$PROOF_RUN" \
    '{v, pr: ($pr | tonumber? // null), commit: $commit, result, base: $base,
      before: (if $before == "" then null else $before end), run: $run, journeys}' \
    "$P/proof.json" >"$P/proof.json.tmp"
  mv "$P/proof.json.tmp" "$P/proof.json"
  echo "proof.json: $(wc -c <"$P/proof.json") bytes"

  local result ok icon
  result=$(jq -r .result "$P/proof.json")
  ok=$([ "$result" = "RESULT OK" ] && echo 1 || echo 0)
  icon=$([ "$ok" = 1 ] && echo "✅" || echo "❌")
  {
    echo "$MARK"
    echo "### $icon Proof gallery for \`$SHORT\`: ${result#RESULT }"
    echo
    echo "The verify skill's journeys, run in CI on the build of this commit merged into main, with sound only into a null sink."
    echo "[proof.json](${BASE}proof.json) · [checks](${BASE}checks.txt) · [run]($PROOF_RUN) · [all files](https://github.com/$PROOF_REPO/tree/$BRANCH/$DEST)"
    echo
    if [ -n "$before" ]; then
      echo "**Before and after:** each journey's room, and E's level chart, on main \`$latest\` and in this PR."
      echo
      echo "| | main \`$latest\` | this PR \`$SHORT\` |"
      echo "|---|---|---|"
      jq -r '.journeys[] | [.id, ([.files[][0] | select(test("-(room|queue|song1|levels)\\.png$"))][0] // "")] | @tsv' "$P/proof.json" |
        while IFS=$'\t' read -r id f; do
          m="none" t="none"
          [ -n "$f" ] && t=$(img "$BASE$f" "$id in this PR" 400)
          [ -n "$f" ] && jq -e --arg f "$f" '[.journeys[]?.files[]?[0]] | index($f)' >/dev/null <<<"$main_json" &&
            m=$(img "$before$f" "$id on main" 400)
          echo "| $id | $m | $t |"
        done
      echo
    else
      echo "_No gallery from main yet, so no before and after._"
      echo
    fi
    local n i
    n=$(jq '.journeys | length' "$P/proof.json")
    for ((i = 0; i < n; i++)); do
      jq -r --argjson i "$i" '.journeys[$i] |
        "#### \(if .pass then "✅" else "❌" end) \(.id): \(.what)\n",
        (if .freq then "Heard \(.freq) Hz (sent \(.hz) Hz) · quietest second RMS \(.rms) · purity \(.purity)\n" else "No tone was measured.\n" end)' \
        "$P/proof.json"
      jq -r --argjson i "$i" '.journeys[$i].files[] | @tsv' "$P/proof.json" |
        while IFS=$'\t' read -r f cap; do
          case $f in
            *.gif) printf '\n\n%s\n\n' "$(img "$BASE$f" "$cap" 720)" ;;
            *-spec.png | *-heard.png | *-wave.png) printf '%s ' "$(img "$BASE$f" "$cap" 440)" ;;
            *) printf '%s ' "$(img "$BASE$f" "$cap" 360)" ;;
          esac
        done
      printf '\n\n'
    done
    echo "<details><summary>All checks</summary>"
    echo
    echo '```text'
    cat "$P/checks.txt"
    echo '```'
    echo "</details>"
  } >"$P/comment.md"
  echo "comment.md: $(wc -c <"$P/comment.md") bytes"
}

# open_prs <file>: writes every open PR's body to <file>, as {"<number>": "<body>"}. Pages go through
# files, never arguments: a page of bodies can pass the kernel's limit on one argument.
open_prs() {
  local page=1 dir
  dir=$(dirname "$1")/open
  mkdir -p "$dir"
  while :; do
    # A failed call must stop the publish: a short list would prune open PRs' galleries and links.
    gh api "repos/$PROOF_REPO/pulls?state=open&per_page=100&page=$page" \
      --jq '[.[] | {key: (.number | tostring), value: (.body // "")}] | from_entries' >"$dir/$page.json" || return 1
    [ "$(jq length "$dir/$page.json")" -gt 0 ] || break
    page=$((page + 1))
  done
  jq -s 'add' "$dir"/*.json >"$1"
}

# recent_closed <file>: writes {"<number>": {body, closed_at}} for each PR closed and updated in the
# last 48 hours, from the list of closed PRs, the most recently updated first. Each such PR keeps the
# shots its show block names, and its body is read at every publish, so they are read 100 to a call.
recent_closed() {
  local page=1 dir
  dir=$(dirname "$1")/closed
  rm -r -f -- "$dir"; mkdir -p "$dir"
  echo '{}' >"$dir/0.json"
  while [ "$page" -le 5 ]; do
    gh api "repos/$PROOF_REPO/pulls?state=closed&sort=updated&direction=desc&per_page=100&page=$page" \
      --jq '{more: (length == 100 and (.[-1].updated_at | fromdate) > now - 172800),
        prs: ([.[] | select((.updated_at | fromdate) > now - 172800)
          | {key: (.number | tostring), value: {body: (.body // ""), closed_at}}] | from_entries)}' >"$dir/$page.json" || return 1
    jq -e .more "$dir/$page.json" >/dev/null || break
    page=$((page + 1))
  done
  jq -s 'map(.prs // .) | add' "$dir"/*.json >"$1"
}

# closed_bodies <tree> <open.json> <closed.json> <failed>: the body and close time of each closed PR
# that still has a folder without KEPT, so proof-keep.cjs can keep its declared shots while it closed
# recently, and then record its links. One closed earlier, or missing from the list, is asked for on
# its own. A PR that is not closed after all (it opened after open.json was read) or whose body cannot
# be read goes to <failed>, and then this publish prunes nothing.
closed_bodies() {
  local d n
  echo '{}' >"$3"; : >"$4"
  # The list saves calls; without it, each PR is asked for on its own.
  recent_closed "$3.recent" || echo '{}' >"$3.recent"
  for d in "$1"/pr-*/; do
    [ -d "$d" ] || continue
    n=${d%/}; n=${n##*/pr-}
    [[ $n =~ ^[1-9][0-9]{0,5}$ ]] || continue
    jq -e --arg n "$n" 'has($n)' "$2" >/dev/null && continue
    [ -e "$d/KEPT" ] && continue
    if jq -e --arg n "$n" 'has($n)' "$3.recent" >/dev/null; then
      jq --slurpfile r "$3.recent" --arg n "$n" '. + {($n): $r[0][$n]}' "$3" >"$3.new" && mv "$3.new" "$3"
    elif gh api "repos/$PROOF_REPO/pulls/$n" --jq 'select(.state == "closed") | {(.number | tostring): {body: (.body // ""), closed_at}}' >"$3.one" 2>"$3.err" &&
      [ -s "$3.one" ]; then
      jq -s 'add' "$3" "$3.one" >"$3.new" && mv "$3.new" "$3"
    elif grep -q 'HTTP 404' "$3.err"; then
      # A PR that is gone links nothing and has no close time to wait from.
      jq --arg n "$n" '. + {($n): {body: "", closed_at: null}}' "$3" >"$3.new" && mv "$3.new" "$3"
    else
      echo "$n" >>"$4"
    fi
  done
  rm -f -- "$3.one" "$3.err" "$3.recent"
}

# stubs: fills the work tree of a fetch without blobs so that proof-keep.cjs sees every file of commit
# $old, which is already in the index. The files that the pruning reads or this script rewrites
# (manifests, KEPT, main's HISTORY and LATEST, the README) are fetched in one request and written.
# Every other file becomes an empty file of its real size, which GitHub's tree listing gives, and is
# marked skip-worktree: git then keeps its blob as it is and never reads the stand-in, so a file
# must never be written over one. Uses $work, $old and the array g of the caller.
stubs() {
  local size path
  gh api "repos/$PROOF_REPO/git/trees/$old?recursive=1" >"$work/tree.json"
  jq -e '.truncated == false' "$work/tree.json" >/dev/null ||
    { echo "GitHub cut the listing of $BRANCH short; a publish cannot size its files" >&2; return 1; }
  jq -r '.tree[] | select(.type == "blob") | "\(.size)\t\(.path)"' "$work/tree.json" | LC_ALL=C sort -t$'\t' -k2 >"$work/sizes"
  "${g[@]}" ls-files | LC_ALL=C sort >"$work/paths"
  # The listing and the fetched trees are the same commit, so they name the same files.
  cut -f2- "$work/sizes" | cmp -s - "$work/paths" ||
    { echo "GitHub's listing of $BRANCH does not match the fetched commit" >&2; return 1; }
  # A second run of the same commit writes over its files in $DEST, so those are no stand-ins.
  for path in "$P"/*; do
    "${g[@]}" rm -q --cached --ignore-unmatch -- ":(literal)$DEST/$(basename "$path")"
  done
  "${g[@]}" ls-files -s -- README.md main/HISTORY main/LATEST ':(glob)pr-*/KEPT' ':(glob)*/*/proof.json' >"$work/read"
  if [ -s "$work/read" ]; then
    cut -d' ' -f2 "$work/read" | sort -u | "${g[@]}" fetch -q --no-tags --stdin "$GIT_URL"
    cut -f2- "$work/read" | "${g[@]}" checkout-index --stdin
  fi
  : >"$work/stubs"
  "${g[@]}" ls-files | LC_ALL=C sort >"$work/paths"
  while IFS=$'\t' read -r path size; do
    [ -e "$work/w/$path" ] && continue
    mkdir -p "$work/w/$(dirname "$path")"
    truncate -s "$size" "$work/w/$path"
    echo "$path" >>"$work/stubs"
  done < <(LC_ALL=C join -t$'\t' -1 2 -2 1 "$work/sizes" "$work/paths")
  "${g[@]}" update-index --skip-worktree --stdin <"$work/stubs"
}

# comment <file>: creates the PR's sticky comment from <file>, or edits it in place, so it stays put.
# It is the bot's last comment that holds the marker.
comment() {
  local id='' page=1 got found
  while :; do
    got=$(gh api "repos/$PROOF_REPO/issues/$PR/comments?per_page=100&page=$page")
    [ "$(jq length <<<"$got")" -gt 0 ] || break
    found=$(jq -r --arg m "$MARK" '.[] | select(.user.login == "github-actions[bot]" and (.body | contains($m))) | .id' <<<"$got" | tail -n1)
    [ -n "$found" ] && id=$found
    page=$((page + 1))
  done
  if [ -n "$id" ]; then
    gh api -X PATCH "repos/$PROOF_REPO/issues/comments/$id" -F "body=@$1" --jq .html_url
  else
    gh api "repos/$PROOF_REPO/issues/$PR/comments" -F "body=@$1" --jq .html_url
  fi
}

# current: fails when the PR has moved on to a newer commit, whose own run writes the comment and the gallery.
current() {
  local head
  # Callers test this function, which turns errexit off in it: a failed call must still stop the script.
  head=$(gh api "repos/$PROOF_REPO/pulls/$PR" --jq .head.sha) || exit 1
  [[ $head =~ ^[0-9a-f]{40}$ ]] || { echo "could not read the head of PR #$PR" >&2; exit 1; }
  [ "$head" = "$PROOF_SHA" ] || { echo "PR #$PR moved on to ${head:0:7}; not publishing $SHORT"; return 1; }
}

verdict() {
  [ -n "$PR" ] || return 0
  [ -s "$P/proof.json" ] || { echo "no $P/proof.json: ci.sh did not finish" >&2; exit 1; }
  current || return 0
  local result icon
  # Only these words leave the runner before the scan: a result line of the shape verify.sh prints,
  # and journey names.
  result=$(jq -r .result "$P/proof.json")
  [[ $result =~ ^RESULT\ (OK|FAIL)[\ (),a-z0-9]*$ ]] || result="RESULT FAIL (no result line)"
  icon=$([ "$result" = "RESULT OK" ] && echo "✅" || echo "❌")
  {
    echo "$MARK"
    echo "### $icon Proof gallery for \`$SHORT\`: ${result#RESULT }"
    echo
    echo "The journeys have run. Their images are being scanned and published, and replace this note when they are. If it stays, the [run]($PROOF_RUN) says why, and its \`proof\` artifact holds the gallery."
    echo
    jq -r '.journeys[] | select(.id | test("^[A-Za-z0-9_-]{1,40}$")) | "\(if .pass then "✅" else "❌" end) \(.id)"' "$P/proof.json" | paste -sd' ' | sed 's/ \(✅\|❌\)/ · \1/g'
  } >"$P/../verdict.md"
  comment "$P/../verdict.md"
}

publish() {
  # A newer push replaces this gallery. Never let a late run overwrite it.
  if [ -n "$PR" ]; then current || return 0; fi
  local main_head work old attempt
  work=$(mktemp -d)
  main_head=$(gh api "repos/$PROOF_REPO/commits/main" --jq .sha)
  # Git reads the token through gh, so it never sits in a URL or the git config.
  local g=(git -c credential.helper= -c 'credential.helper=!gh auth git-credential' -c user.name='github-actions[bot]'
    -c user.email='41898282+github-actions[bot]@users.noreply.github.com' -C "$work/w")
  for attempt in 1 2 3 4 5; do
    rm -r -f -- "$work/w"; git init -q "$work/w"
    old=$("${g[@]}" ls-remote "$GIT_URL" "refs/heads/$BRANCH" | cut -f1)
    # Read after the branch, so a PR that published before it is in the list.
    rm -r -f -- "$work/open"
    open_prs "$work/open.json" || { echo "could not list open PRs; not publishing" >&2; exit 1; }
    if [ -n "$old" ]; then
      "${g[@]}" fetch -q --depth=1 --filter=blob:none "$GIT_URL" "$old"
      "${g[@]}" read-tree "$old"
      stubs
    fi
    (
      cd "$work/w"
      if [ -z "$PR" ]; then
        { echo "$SHORT"; grep -vx "$SHORT" main/HISTORY 2>/dev/null || true; } | head -n "$KEEP_MAIN" >"$work/history"
        mkdir -p main; mv "$work/history" main/HISTORY
        # A main run that finishes after a newer push never takes LATEST back.
        [ "$PROOF_SHA" = "$main_head" ] && echo "$SHORT" >main/LATEST
      fi
      mkdir -p "$DEST"
      cp "$P"/* "$DEST"/
      cat >README.md <<EOF
# AudioMosh proof galleries

Written by the \`proof\` job of \`.github/workflows/ci.yml\`; see \`docs/releasing.md\`. Do not commit here.
Each push replaces this branch with one commit. \`pr-<N>/<sha>/\` holds the newest gallery of each open PR,
\`main/<sha>/\` the last $KEEP_MAIN of main and those open PRs compare against, and \`main/LATEST\` names main's newest. Each such folder has \`proof.json\`.
Every other folder keeps only the images a PR body links, so they outlive later pushes and the merge.
For 48 hours after a PR closes, its folder also keeps the shots its show block names.
\`pr-<N>/KEPT\` lists what a closed PR's body links.
EOF
    )
    # The newest galleries stay whole, and of the rest only the files a PR body links.
    closed_bodies "$work/w" "$work/open.json" "$work/closed.json" "$work/failed"
    node "$KEEP" "$work/w" "$DEST" "$PROOF_REPO" "$work/open.json" "$work/closed.json" "$work/failed"
    # A stand-in that the pruning deleted leaves the commit. git add does not look at the others.
    "${g[@]}" ls-files -t | sed -n 's/^S //p' | while IFS= read -r f; do [ -e "$work/w/$f" ] || echo "$f"; done |
      "${g[@]}" update-index --force-remove --stdin
    "${g[@]}" add -A
    "${g[@]}" commit -q -m "proof: $DEST"
    if "${g[@]}" push -q --force-with-lease="refs/heads/$BRANCH:$old" "$GIT_URL" "HEAD:refs/heads/$BRANCH"; then
      echo "published $DEST"; break
    fi
    [ "$attempt" = 5 ] && { echo "could not push $BRANCH after 5 attempts" >&2; exit 1; }
    sleep $((attempt * 3))
  done
  rm -r -f -- "$work"

  [ -n "$PR" ] || return 0
  comment "$P/comment.md"
}

case ${1:-} in
  prepare) prepare ;;
  verdict) verdict ;;
  publish) publish ;;
  *) echo "usage: proof.sh prepare|verdict|publish" >&2; exit 2 ;;
esac
