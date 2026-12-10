#!/usr/bin/env bash
# test_journeys.sh: proves how a journey in its own folder (../journeys/README.md) loads, runs, is kept to
# its own file names and reaches the gallery. It needs bash, git, jq and coreutils, and starts no app,
# plays no sound and opens no display: `import`, `identify` and `convert` are stubs. Exit 0 only when
# every assertion holds.
set -uo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git -C "$HERE" rev-parse --show-toplevel) || exit 1
FIX=$HERE/testdata/journeys
T=$(mktemp -d)
BAD=0

pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s\n     expected: %s\n' "$1" "$2"; BAD=$((BAD + 1)); }
# is <name> <expected> <actual>
is() { if [ "$2" = "$3" ]; then pass "$1"; else fail "$1" "$2, got $3"; fi; }
# has <name> <file> <fixed text>: a line of the file holds the text
has() { if grep -qF -- "$3" "$2" 2>/dev/null; then pass "$1"; else fail "$1" "$2 holds '$3'"; fi; }
lacks() { if grep -qF -- "$3" "$2" 2>/dev/null; then fail "$1" "$2 does not hold '$3'"; else pass "$1"; fi; }
# hasline <name> <file> <regex>
hasline() { if grep -qE -- "$3" "$2" 2>/dev/null; then pass "$1"; else fail "$1" "$2 has a line that matches $3"; fi; }

mkdir -p "$T/bin"
cat >"$T/bin/import" <<'EOF'
#!/bin/sh
for a; do last=$a; done
echo png >>"$last"
EOF
cat >"$T/bin/identify" <<'EOF'
#!/bin/sh
echo 64
EOF
cat >"$T/bin/convert" <<'EOF'
#!/bin/sh
for a; do last=$a; done
cp "$1" "$last"
EOF
chmod +x "$T/bin/import" "$T/bin/identify" "$T/bin/convert"

# The loader, in the real verify.sh, in a child shell: bash cannot unset a `readonly -f` function, and
# the child's EXIT trap clears $SECRET, so the ticket is copied before it exits. A made-up ticket sits in
# $SECRET from the start, as a real one would.
CHILD='
. "$SCRIPTS/verify.sh"
OUT=$T/$RUN/out; SECRET=$OUT/.secret; REPORT=$OUT/report.txt; JOURNEYS_DIR=$JD
mkdir -p -m 700 "$OUT" "$SECRET"; : >"$REPORT"; : >"$OUT/journeys.tsv"
printf "fixture-ticket\n" >"$SECRET/fixture.ticket"
shot a-lobby; rec_start a; rec_stop
mv "$REPORT" "$T/$RUN/lettered.txt"; : >"$REPORT"
run_journeys
cp "$SECRET/fine.ticket" "$T/$RUN/ticket.copy" 2>/dev/null
[ -z "$JOURNEY$JDIR" ] || echo "JOURNEY and JDIR stay set: $JOURNEY $JDIR" >"$T/$RUN/leak"
'
load() { # load <run> <journeys dir>: returns the child's exit status
  mkdir -p "$T/$1"
  (cd "$ROOT" && env -u VERIFY_CI PATH="$T/bin:$PATH" SCRIPTS="$HERE" T="$T" RUN="$1" JD="$2" \
    bash -c "$CHILD" "$HERE/test_journeys.sh" >"$T/$1/child.out" 2>&1)
}

load main "$FIX"
R=$T/main/out/report.txt
V=$T/main/out/journeys.tsv
TAB=$'\t'

if [ -e "$T/main/leak" ]; then fail "JOURNEY and JDIR are empty after the last journey" "$(cat "$T/main/leak")"; else pass "JOURNEY and JDIR are empty after the last journey"; fi
has "fine loads" "$R" "PASS fine loads from journeys/fine"
has "fine's shot is taken" "$R" "PASS screenshot fine-menu"
is "fine's ticket is filed away" "fixture-ticket" "$(cat "$T/main/ticket.copy" 2>/dev/null)"
has "fine's log redacts its ticket" "$T/main/out/fine-app.log" "E2E TICKET <redacted>"
has "fine's log keeps its other line" "$T/main/out/fine-app.log" "E2E HELLO fine"
lacks "fine's log holds no ticket" "$T/main/out/fine-app.log" "fixture-ticket"
has "fine failed no check" "$V" "fine${TAB}0"

hasline "redefines fails to load, naming its file and the helper" "$R" \
  '^FAIL redefines loads from journeys/redefines: .*redefines/run\.sh.*shot: readonly function'
lacks "redefines does not run" "$R" "redefines ran"
has "redefines failed one check" "$V" "redefines${TAB}1"

is "borrows fails once for each name it borrows" 8 "$(grep -c '^FAIL borrows writes only files that start with its name' "$R")"
for n in fine-menu fine-app fine fine-card fine-window fine-clip fine-crop fine-box; do
  has "borrows is refused $n" "$R" "FAIL borrows writes only files that start with its name: $n is not borrows's"
done
has "borrows loads" "$R" "PASS borrows loads from journeys/borrows"
is "borrows leaves fine's screenshot to fine" 1 "$(grep -c '' "$T/main/out/fine-menu.png")"
has "borrows failed eight checks" "$V" "borrows${TAB}8"

has "clobbers writes its row under its own name" "$V" "clobbers${TAB}1"
lacks "clobbers' name for itself has no row" "$V" "zz${TAB}"

has "exittrap fails for the trap it set, as it sets it" "$R" \
  "FAIL exittrap leaves the EXIT trap to verify.sh: it called trap on EXIT; the trap stays cleanup"
has "exittrap failed one check" "$V" "exittrap${TAB}1"
has "a journey after exittrap still runs" "$R" "PASS screenshot fine-menu"
lacks "exittrap's trap never runs" "$R" "exittrap trap ran"
if [ -e "$T/main/out/.secret" ]; then fail "the cleanup of verify.sh runs at exit after the journeys that set a trap" "no $T/main/out/.secret"
else pass "the cleanup of verify.sh runs at exit after the journeys that set a trap"; fi

is "backtocleanup fails once for the trap it set, though it set cleanup again" 1 \
  "$(grep -c '^FAIL backtocleanup leaves the EXIT trap to verify.sh' "$R")"
has "backtocleanup failed one check" "$V" "backtocleanup${TAB}1"
lacks "backtocleanup's trap never runs" "$R" "backtocleanup trap ran"
has "a journey after backtocleanup still runs" "$R" "PASS fine loads from journeys/fine"

lacks "subtrap may set a trap in a subshell" "$R" "FAIL subtrap"
has "subtrap failed no check" "$V" "subtrap${TAB}0"
has "subtrap's subshell ran its own trap" "$R" "subtrap trap ran"

is "builtintrap fails once, after its run, for the trap builtin set" 1 "$(grep -c \
  "^FAIL builtintrap leaves the EXIT trap to verify.sh: it set an EXIT trap through builtin or command; verify.sh set cleanup again$" "$R")"
has "builtintrap failed one check" "$V" "builtintrap${TAB}1"
lacks "builtintrap's trap never runs" "$R" "builtintrap trap ran"

# A journey that exits during its run ends the whole run, so each runs alone.
exits() { # exits <journey in testdata/exits>
  mkdir -p "$T/$1/journeys"
  cp -r "$HERE/testdata/exits/$1" "$T/$1/journeys/"
  load "$1" "$T/$1/journeys"
  local rc=$? r=$T/$1/out/report.txt
  if [ "$rc" = 0 ]; then fail "$1 ends the run with a failure" "a non-zero exit, got 0"; else pass "$1 ends the run with a failure"; fi
  if [ -e "$T/$1/out/.secret" ]; then fail "the cleanup of verify.sh runs as $1 exits" "no $T/$1/out/.secret"
  else pass "the cleanup of verify.sh runs as $1 exits"; fi
  lacks "$1's trap never runs" "$r" "$1 trap ran"
  has "$1 fails for the trap it set" "$r" "FAIL $1 leaves the EXIT trap to verify.sh"
}
exits helperexit
exits unbound
exits lowerexit

hasline "claims fails to load for its gallery line 3" "$R" '^FAIL claims loads from journeys/claims: gallery line 3'
lacks "claims does not run" "$R" "claims ran"
has "claims failed one check" "$V" "claims${TAB}1"

is "x is one failed check" 1 "$(grep -c '^FAIL .*journeys/x' "$R")"
lacks "x does not run" "$R" "x ran"
lacks "x has no row" "$V" "x${TAB}"
lacks "the report names no temp folder" "$R" "$T"
lacks "the report names no checkout" "$R" "$ROOT"

LJ=$T/links/journeys
mkdir -p "$LJ/filelink" "$T/links/far"
cp -r "$FIX/fine" "$LJ/"
printf 'run() { say "far ran"; }\n' >"$T/links/far/run.sh"
printf 'what  a journey kept outside journeys\n' >"$T/links/far/gallery"
printf '# far\n' >"$T/links/far/README.md"
ln -s "$T/links/far" "$LJ/linked"
cp "$T/links/far/gallery" "$T/links/far/README.md" "$LJ/filelink/"
ln -s "$T/links/far/run.sh" "$LJ/filelink/run.sh"
load links "$LJ"
R=$T/links/out/report.txt
has "a folder that is a link is one failed check" "$R" "FAIL journey folders are named for a journey: journeys/linked: a link, not a folder"
has "a run.sh that is a link does not load" "$R" "FAIL filelink loads from journeys/filelink: journeys/filelink/run.sh is missing or a link"
lacks "nothing is sourced through a link" "$R" "far ran"
has "a journey beside the links still loads" "$R" "PASS fine loads from journeys/fine"
lacks "a linked folder has no row" "$T/links/out/journeys.tsv" "linked${TAB}"

# A journeys/ that is itself a link to a folder that holds one whole journey.
RL=$T/rootlink
mkdir -p "$RL/far/solo"
printf ': >"$OUT/solo.sourced"\nrun() { say "solo ran"; }\n' >"$RL/far/solo/run.sh"
printf 'what  a journey behind a linked journeys folder\n' >"$RL/far/solo/gallery"
printf '# solo\n' >"$RL/far/solo/README.md"
ln -s "$RL/far" "$RL/journeys"
load rootlink "$RL/journeys"
R=$T/rootlink/out/report.txt
has "a journeys folder that is a link is one failed check" "$R" "FAIL journey folders are named for a journey: journeys: a link, not a folder"
if [ -e "$T/rootlink/out/solo.sourced" ]; then fail "nothing is sourced through a linked journeys folder" "no solo.sourced"
else pass "nothing is sourced through a linked journeys folder"; fi
lacks "a journey behind a linked journeys folder does not run" "$R" "solo ran"
lacks "a journey behind a linked journeys folder has no row" "$T/rootlink/out/journeys.tsv" "solo${TAB}"

mkdir -p "$T/empty"
load none "$T/empty"
is "a lettered journey's helpers take its names as before" "PASS screenshot a-lobby: target/verify/a-lobby.png, 64 colors" "$(cat "$T/none/lettered.txt")"
is "no folder journey adds nothing to the report" 0 "$(wc -c <"$T/none/out/report.txt")"
is "no folder journey leaves journeys.tsv empty" 0 "$(wc -c <"$T/none/out/journeys.tsv")"

# ci.sh gallery on a faked target/verify, in a scratch repository, as ci.sh takes all from its root.
REPO=$T/repo
S=$REPO/.claude/skills/verify
mkdir -p "$S/scripts" "$S/journeys" "$REPO/target/verify"
git -C "$REPO" init -q
cp "$HERE/ci.sh" "$HERE/journeys.sh" "$S/scripts/"
O=$REPO/target/verify
cat >"$O/report.txt" <<'EOF'
verify run 2026-12-09T00:00:00Z commit abc1234 root /somewhere
--- A: the app hosts
PASS A tone
--- B: mosh hosts
FAIL B level
--- fine: a folder journey that does everything right
FAIL a check with no journey's name
RESULT FAIL (2 failed checks)
EOF
printf 'fine\t0\nclaims\t1\n' >"$O/journeys.tsv"
echo png >"$O/fine-menu.png"
echo png >"$O/claims-own.png"

gallery() { (cd "$REPO" && PATH="$T/bin:$PATH" bash "$S/scripts/ci.sh" gallery >"$T/gallery.out" 2>&1); }
J=$O/proof/proof.json
q() { jq -r "$1" "$J"; }

gallery; is "ci.sh gallery exits 0 with no folder journey" 0 "$?"
is "with no folder journey the gallery lists lettered journeys alone" true \
  "$(q '(.journeys | length > 0) and all(.journeys[]; .id | test("^[A-Z]$"))')"
alone=$(q '.journeys | tojson')
lettered=$(q '.journeys | length')

cp -r "$FIX/." "$S/journeys/"
gallery; is "ci.sh gallery exits 0" 0 "$?"
is "the lettered journeys come first, each as it is with no folder journey" "$alone" "$(q ".journeys[:$lettered] | tojson")"
is "the folder journeys follow, by name" "backtocleanup borrows builtintrap claims clobbers exittrap fine redefines subtrap" "$(q ".journeys[$lettered:] | map(.id) | join(\" \")")"
is "A passes on its grep" true "$(q '.journeys[] | select(.id == "A") | .pass')"
is "B fails on its grep" false "$(q '.journeys[] | select(.id == "B") | .pass')"
is "fine's what is its gallery's" "a folder journey that does everything right" "$(q '.journeys[] | select(.id == "fine") | .what')"
is "fine's files are its shot and the caption" '[["fine-menu.png","the menu of the fine journey"]]' \
  "$(q '.journeys[] | select(.id == "fine") | .files' | jq -c .)"
is "fine passes by journeys.tsv, though an unnamed check failed" true "$(q '.journeys[] | select(.id == "fine") | .pass')"
is "claims has its own shot, not fine's" '[["claims-own.png","a shot of its own"]]' \
  "$(q '.journeys[] | select(.id == "claims") | .files' | jq -c .)"
is "claims fails by journeys.tsv" false "$(q '.journeys[] | select(.id == "claims") | .pass')"
is "a journey with no row fails" false "$(q '.journeys[] | select(.id == "borrows") | .pass')"
is "x is no journey" 0 "$(q '[.journeys[] | select(.id == "x")] | length')"

printf 'fine\t1\n' >"$O/journeys.tsv"
gallery
is "fine fails once its row says 1" false "$(q '.journeys[] | select(.id == "fine") | .pass')"

mv "$O/journeys.tsv" "$T/journeys.tsv.off"
gallery; is "ci.sh gallery exits 0 with no journeys.tsv" 0 "$?"
is "fine fails with no journeys.tsv" false "$(q '.journeys[] | select(.id == "fine") | .pass')"
is "A still passes with no journeys.tsv" true "$(q '.journeys[] | select(.id == "A") | .pass')"

mv "$S/journeys" "$S/journeys.far"
ln -s "$S/journeys.far" "$S/journeys"
gallery; is "ci.sh gallery exits 0 with a linked journeys folder" 0 "$?"
is "the gallery lists no journey through a linked journeys folder" "" \
  "$(q '[.journeys[].id | select(test("^[A-Z]$") | not)] | join(" ")')"

P3=$T/p3
mkdir -p "$P3"
# shellcheck disable=SC1091 # found through $HERE at run time
. "$HERE/journeys.sh"
REAL=$JOURNEYS_DIR
is "JOURNEYS_DIR is beside scripts" "$(dirname "$HERE")/journeys" "$REAL"
JOURNEYS_DIR=$P3/journeys

for n in transfer transfer-menu transfer-a-b; do
  owns transfer "$n" && pass "transfer owns $n" || fail "transfer owns $n" "true"
done
for n in transfers m-menu transfer- transfe "" other-transfer; do
  owns transfer "$n" && fail "transfer does not own '$n'" "false" || pass "transfer does not own '$n'"
done

is "no journeys folder at all names nothing" "" "$(journey_names 2>&1)"
mkdir -p "$P3/journeys/ab" "$P3/journeys/z9" "$P3/journeys/x" "$P3/journeys/Bad" "$P3/journeys/a-b" \
  "$P3/journeys/abcdefghijklmnopqrstuvwxy" "$P3/journeys/abcdefghijklmnopqrstuvwx" "$P3/journeys/9lives"
: >"$P3/journeys/file"
is "journey_names lists the names a journey may have" "ab abcdefghijklmnopqrstuvwx z9" "$(journey_names 2>/dev/null | tr '\n' ' ' | sed 's/ $//')"
journey_names >/dev/null 2>"$T/names.err"; is "journey_names returns 1 for the others" 1 "$?"
for n in x Bad a-b 9lives abcdefghijklmnopqrstuvwxy; do has "journey_names names journeys/$n" "$T/names.err" "journeys/$n:"; done
lacks "journey_names says nothing of a file" "$T/names.err" "journeys/file"
JOURNEYS_DIR=$RL/journeys
is "journey_names names no journey through a linked journeys folder" "" "$(journey_names 2>/dev/null)"
journey_names >/dev/null 2>"$T/names.err"; is "journey_names returns 1 for a linked journeys folder" 1 "$?"
is "journey_names names the linked journeys folder" "journeys: a link, not a folder" "$(cat "$T/names.err")"
JOURNEYS_DIR=$P3/journeys

gal() { mkdir -p "$P3/journeys/tt"; printf '%s\n' "$1" >"$P3/journeys/tt/gallery"; }
gal $'# a comment\n\nwhat  what it shows\ntone  440 tt-heard.wav\nshot  tt-menu the menu: open\nclip  tt-close 20,15,10 the card closing'
out=$(gallery_lines tt 2>&1); rc=$?
is "a good gallery returns 0" 0 "$rc"
is "a good gallery parses to tab lines" \
  $'what\twhat it shows\ntone\t440\ttt-heard.wav\nshot\ttt-menu\tthe menu: open\nclip\ttt-close\t20,15,10\tthe card closing' "$out"
gal $'what\ttabs\tbetween words\nshot\ttt-menu\ta caption\twith a tab'
is "a tab in the file reads as a blank" $'what\ttabs between words\nshot\ttt-menu\ta caption with a tab' "$(gallery_lines tt 2>&1)"

refuses() { # refuses <name> <gallery text> <text stderr holds> <text stdout lacks>
  gal "$2"
  local so se rc
  so=$(gallery_lines tt 2>"$T/g.err"); rc=$?
  se=$(cat "$T/g.err")
  is "$1: returns 1" 1 "$rc"
  case $se in *"$3"*) pass "$1: says '$3'" ;; *) fail "$1: says '$3'" "stderr holds it, got '$se'" ;; esac
  case $so in *"$4"*) fail "$1: prints no refused line" "stdout holds no '$4'" ;; *) pass "$1: prints no refused line" ;; esac
}
refuses "an unknown first word" $'what w\nbogus x' "gallery line 2" bogus
refuses "a second what" $'what w\nwhat again' "gallery line 2" again
refuses "no what" 'shot  tt-menu a caption' "no what line" "zzz"
refuses "an empty what" 'what' "gallery line 1" "zzz"
refuses "a second tone" $'what w\ntone 440 tt-a.wav\ntone 330 tt-b.wav' "gallery line 3" tt-b
refuses "a tone with hz that is not digits" $'what w\ntone 4x0 tt-a.wav' "gallery line 2" tt-a
refuses "a tone with another journey's wav" $'what w\ntone 440 other-a.wav' "gallery line 2" other-a
refuses "a tone wav that is the bare name" $'what w\ntone 440 tt.wav' "gallery line 2" "tt.wav"
refuses "a tone wav that is not a wav" $'what w\ntone 440 tt-a.mp3' "gallery line 2" "tt-a.mp3"
refuses "a shot that is the bare journey name" $'what w\nshot tt a caption' "gallery line 2" "caption"
refuses "a shot of another journey" $'what w\nshot other-menu a caption' "gallery line 2" other-menu
refuses "a shot with capitals" $'what w\nshot tt-Menu a caption' "gallery line 2" "tt-Menu"
refuses "a shot with no caption" $'what w\nshot tt-menu' "gallery line 2" "tt-menu"
refuses "a clip of another journey" $'what w\nclip other-x 20 a caption' "gallery line 2" other-x
refuses "a clip with frame rates that are not digits" $'what w\nclip tt-x 20;15 a caption' "gallery line 2" "20;15"
refuses "a clip with a trailing comma" $'what w\nclip tt-x 20, a caption' "gallery line 2" "tt-x"
refuses "a clip with no caption" $'what w\nclip tt-x 20' "gallery line 2" "tt-x"

mkdir -p "$P3/journeys/nogallery"
gallery_lines nogallery >/dev/null 2>"$T/g.err"; is "a missing gallery returns 1" 1 "$?"
has "a missing gallery says so" "$T/g.err" "gallery: no such file"
ln -s "$P3/journeys/tt/gallery" "$P3/journeys/nogallery/gallery"
gallery_lines nogallery >/dev/null 2>"$T/g.err"; is "a gallery that is a link returns 1" 1 "$?"
has "a gallery that is a link is no file of the journey's" "$T/g.err" "gallery: no such file"

COMMAND_START='(^|[;&|({]|\$\(|(then|do|else|!)[[:space:]])[[:space:]]*'
WRAPPERS='(([A-Za-z_][A-Za-z0-9_]*=[^[:space:]]*|env|timeout|nice|nohup|setsid|exec|stdbuf|-[^[:space:]]*|[0-9]+[smhd]?|"\$\{[A-Za-z_][A-Za-z0-9_]*\[@\]\}")[[:space:]]+)*'
PLAYER='(mpv|pw-play|pw-cat|paplay|aplay|ffplay|"?\$\{?(APP|MOSH)\}?"?)'
WORD_END='([[:space:];&|)>]|$)'
STARTS=$COMMAND_START$WRAPPERS$PLAYER$WORD_END
TRAPS=$COMMAND_START'(builtin|command)[[:space:]]+(-[^[:space:]]+[[:space:]]+)*trap'$WORD_END
LOUDER='"(set_property|set|add|multiply|cycle|cycle-values)"[[:space:]]*,[[:space:]]*"(ao-)?volume"'
lint_lines() { grep -nE "$2" "$1" | grep -vE '^[0-9]+:[[:space:]]*#' | sed "s|^|$1:|; s|:\([0-9]*\):|:\1: $3: |"; }
lint_journeys() {
  local JOURNEYS_DIR=$1 n f
  {
    find "$1" -mindepth 1 -type l | sed 's|$|: a link|'
    journey_names 2>&1 >/dev/null
    for n in $(journey_names 2>/dev/null); do
      for f in run.sh gallery README.md; do own_file "$n" "$f" || echo "$n: no $f"; done
      bash -n "$1/$n/run.sh" 2>&1 | sed "s/^/$n: /"
      gallery_lines "$n" 2>&1 >/dev/null | sed "s/^/$n: /"
    done
    for f in "$1"/*/*.sh; do
      [ -f "$f" ] || continue
      lint_lines "$f" "$STARTS" "starts a player, the app or mosh; use launch_player, launch_tone, launch_app or launch_mosh"
      lint_lines "$f" "$LOUDER" "turns mpv up itself; use loud_player and quiet_player"
      lint_lines "$f" "$TRAPS" "calls builtin or command trap; leave the EXIT trap to verify.sh"
    done
  } | sed "s|$1/|journeys/|g"
}

JOURNEYS_DIR=$REAL
LD=$T/lint/journeys
mkdir -p "$T/lint/far"
cp -r "$HERE/testdata/lint/journeys" "$T/lint/"
printf 'print("far")\n' >"$T/lint/far/test_far.py"
ln -s "$T/lint/far" "$LD/linked"
ln -s "$T/lint/far/test_far.py" "$LD/starts/test_far.py"
lint_journeys "$LD" >"$T/lint.out" 2>&1
has "the lint refuses a folder that is a link" "$T/lint.out" "journeys/linked: a link"
has "the lint refuses a file that is a link" "$T/lint.out" "journeys/starts/test_far.py: a link"
every_line() { seq -s' ' "$(grep -c '' "$LD/starts/$1")"; }
refused() { sed -n "s|^journeys/starts/$1:\([0-9]*\): $2.*|\1|p" "$T/lint.out" | tr '\n' ' ' | sed 's/ $//'; }
is "the lint refuses each line of starts/direct.sh, which starts a player, the app or mosh" \
  "$(every_line direct.sh)" "$(refused direct.sh "starts a player")"
is "the lint refuses each line of starts/louder.sh, which turns mpv up itself" \
  "$(every_line louder.sh)" "$(refused louder.sh "turns mpv up itself")"
is "the lint refuses each line of starts/traps.sh, which calls builtin or command trap" \
  "$(every_line traps.sh)" "$(refused traps.sh "calls builtin or command trap")"
lacks "the lint allows each line of starts/run.sh" "$T/lint.out" "journeys/starts/run.sh:"
lacks "the lint names no temp folder" "$T/lint.out" "$T"
lint_journeys "$RL/journeys" >"$T/lint.out" 2>&1
has "the lint refuses a journeys folder that is a link" "$T/lint.out" "journeys: a link"

is "each folder of the real journeys/ is a whole journey" "" "$(lint_journeys "$REAL")"

if [ "$BAD" = 0 ]; then echo "all assertions held"; else echo "$BAD assertions failed"; exit 1; fi
