#!/usr/bin/env bash
# proof-scan.sh <dir>: fail when anything in <dir>, which the proof job is about to publish, could
# show a room ticket or a local path. Text: every file, binaries included. Pixels: OCR of every PNG
# and of every distinct GIF frame. It first reads fixed canary images that hold fake tickets at the UI's
# text size, so an OCR that cannot read tickets fails the scan instead of passing it.
# Every OCR step passes only on a positive count of images read, never on silence, so a run whose
# OCR never ran fails. Needs ImageMagick, tesseract and ffmpeg. Prints file names only, never what matched.
set -uo pipefail

dir=${1:?usage: proof-scan.sh <dir>}
# Tickets start mosh2, and 0.2 wrote mosh1. OCR reads the 1 as 1, l, i or | and the 2 as 2 or z. The
# header's masked ticket reads as mosh2eeeeeeee, eight letters, and stays clear.
TICKET='mosh[0-9il|z][a-z0-9]{16,}'
PATHS='/home/|/Users/|/root/|/tmp/|runner/work|[A-Za-z]:\\Users'
tmp=$(mktemp -d) && mkdir "$tmp/canaries" "$tmp/frames" || { echo "FAIL no temp directory for the scan"; exit 1; }
trap 'rm -r -f -- "$tmp"' EXIT
fail=0

# Count the CPUs first: GNU nproc obeys OMP_THREAD_LIMIT and would report 1.
JOBS=$(nproc 2>/dev/null)
[[ $JOBS =~ ^[1-9][0-9]*$ ]] || JOBS=1
# One thread per tesseract: parallel instances with OpenMP threads each slow to a crawl.
export OMP_THREAD_LIMIT=1
# ocr <image>: the text tesseract reads. Fails when the OCR fails or takes over 2 minutes.
ocr() { set -o pipefail; convert "$1" -resize 200% -colorspace gray png:- | timeout 120 tesseract - - --psm 11 2>/dev/null; }
# verdict <image> <regex>: prints "hit", "clean" or "unreadable", then the image's name.
verdict() {
  local t
  if ! t=$(ocr "$1"); then echo "unreadable $(basename "$1")"
  elif grep -Eiq "$2" <<<"$t"; then echo "hit $(basename "$1")"
  else echo "clean $(basename "$1")"; fi
}
export -f ocr verdict
# ocr_all <list>: one verdict line per image in the list, in parallel.
ocr_all() { xargs -P "$JOBS" -I{} bash -c 'verdict "$1" "$2"' _ {} "$TICKET" <"$1"; }

# Fake ticket bodies, fixed so that a run never fails on an unlucky string. The OCR splits about one
# random ticket in five into words, which TICKET rightly does not match, so a random canary failed
# about one run in five. Each is the first 44 characters of base32(sha256("audiomosh canary <n>")),
# for n = 0, 4 and 6: strings that tesseract 5.3 and 5.5 read in all six renderings below, after
# the mosh2 prefix that tickets carry. Together they hold every base32 character. Each is drawn as
# the UI draws text (DejaVu Sans Mono at 12, 13 and 14 px, dark on light and light on dark), and the
# OCR must read all 18 images. Bodies only, so the repo holds no ticket-shaped string.
CANARIES=(aqwzzrrgmaaxynod7bkrz46kgjbx7derpnsyaxopng3s oifnbi62zzl34hqzpsgreedh7ezhubkhcc7gfzrnki2a
  ntas7oh5ryvee3yf72qgu7agllttovmym2mdzqi74lox)
want=$((${#CANARIES[@]} * 6))
: >"$tmp/canaries.list"
for i in "${!CANARIES[@]}"; do
  for pt in 12 13 14; do
    for scheme in "dark #0f1117 #e5e7eb" "light #ffffff #111827"; do
      read -r name bg fg <<<"$scheme"
      f=$tmp/canaries/canary-$i-$pt-$name.png
      convert -size 1100x200 xc:"$bg" -font DejaVu-Sans-Mono -pointsize "$pt" -fill "$fg" \
        -annotate +380+100 "mosh2${CANARIES[$i]}" "$f"
      echo "$f" >>"$tmp/canaries.list"
    done
  done
done
res=$(ocr_all "$tmp/canaries.list")
got=$(grep -c '^hit ' <<<"$res")
if [ "$got" != "$want" ]; then
  printf 'FAIL the OCR read %s of %s canaries, so it cannot vouch for the images. Not read: %s\n' \
    "$got" "$want" "$(grep -v '^hit ' <<<"$res" | cut -d' ' -f2 | tr '\n' ' ')"
  exit 1
fi
echo "PASS the OCR reads all $want canaries"

# text_scan <what> <grep flags> <regex>: fails on a match and on a read error. GNU grep exits 2 when
# it cannot read a file, even when it also matched another, so only exit 1 (no match, no error) passes.
text_scan() {
  local rc
  grep "$2" -- "$3" "$dir"
  rc=$?
  case $rc in
    1) ;;
    0) echo "FAIL $1 in the files above"; fail=1 ;;
    *) echo "FAIL the scan for $1 could not read every file (grep exit $rc)"; fail=1 ;;
  esac
}
text_scan "ticket text" -raEil "$TICKET"
text_scan "a local path" -raEl "$PATHS"

# The images to read, counted from the files themselves so a short list cannot pass.
: >"$tmp/list"
want=0
for f in "$dir"/*.png; do [ -e "$f" ] && { echo "$f" >>"$tmp/list"; want=$((want + 1)); }; done
for g in "$dir"/*.gif; do
  [ -e "$g" ] || continue
  b=$(basename "$g" .gif)
  # mpdecimate drops frames that barely differ from the one before, so a long static stretch costs one OCR.
  ffmpeg -nostdin -loglevel error -i "$g" -vf mpdecimate -fps_mode vfr "$tmp/frames/$b-%05d.png" || fail=1
  compgen -G "$tmp/frames/$b-[0-9][0-9][0-9][0-9][0-9].png" >/dev/null || { echo "FAIL no frames from $b.gif"; fail=1; }
done
for f in "$tmp"/frames/*.png; do [ -e "$f" ] && { echo "$f" >>"$tmp/list"; want=$((want + 1)); }; done
res=$(ocr_all "$tmp/list")
clean=$(grep -c '^clean ' <<<"$res")
bad=$(grep -E '^(hit|unreadable) ' <<<"$res" | tr '\n' ' ')
[ -n "$bad" ] && { echo "FAIL OCR found ticket text in, or could not read: $bad"; fail=1; }
[ "$clean" = "$want" ] || { echo "FAIL the OCR read $clean of $want images clean"; fail=1; }
echo "OCR read $want images"
[ "$fail" = 0 ] && echo "PASS nothing to publish shows a ticket or a local path"
exit "$fail"
