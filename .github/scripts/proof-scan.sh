#!/usr/bin/env bash
# proof-scan.sh <dir>: fail when anything in <dir>, which the proof job is about to publish, could
# show a room ticket or a local path. Text: every file, binaries included. Pixels: OCR of every PNG
# and of every distinct GIF frame. It first reads a canary image that holds a fake ticket at the UI's
# text size, so an OCR that cannot read tickets fails the scan instead of passing it.
# Needs ImageMagick, tesseract and ffmpeg. Prints file names only, never what matched.
set -uo pipefail

dir=${1:?usage: proof-scan.sh <dir>}
# Tickets start mosh2, and 0.2 wrote mosh1. OCR reads the 1 as 1, l, i or | and the 2 as 2 or z. The
# header's masked ticket reads as mosh2eeeeeeee, eight letters, and stays clear.
TICKET='mosh[0-9il|z][a-z0-9]{16,}'
PATHS='/home/|/Users/|/root/|/tmp/|runner/work|[A-Za-z]:\\Users'
tmp=$(mktemp -d)
trap 'rm -r -f -- "$tmp"' EXIT
fail=0

# One thread per tesseract: parallel instances with OpenMP threads each slow to a crawl.
export OMP_THREAD_LIMIT=1
# ocr <image>: the text tesseract reads. Fails when the OCR fails or takes over 2 minutes.
ocr() { set -o pipefail; convert "$1" -resize 200% -colorspace gray png:- | timeout 120 tesseract - - --psm 11 2>/dev/null; }
# ocr_hit <image> <regex>: prints the image's name when its text matches, or when it cannot be read.
ocr_hit() { local t; t=$(ocr "$1") || { echo "$(basename "$1") (unreadable)"; return; }; grep -Eiq "$2" <<<"$t" && basename "$1"; }
export -f ocr ocr_hit

canary="mosh2$(head -c 30 /dev/urandom | base32 | tr -d '=' | tr 'A-Z' 'a-z' | head -c 44)"
convert -size 1100x200 xc:'#0f1117' -font DejaVu-Sans-Mono -pointsize 13 -fill '#e5e7eb' \
  -annotate +380+100 "$canary" "$tmp/canary.png"
if ! ocr "$tmp/canary.png" | grep -Eiq "$TICKET"; then
  echo "FAIL the OCR cannot read the canary ticket, so it cannot vouch for the images"
  exit 1
fi
echo "PASS the OCR reads a canary ticket"

if grep -raEil "$TICKET" "$dir"; then echo "FAIL ticket text in the files above"; fail=1; fi
if grep -raEl "$PATHS" "$dir"; then echo "FAIL a local path in the files above"; fail=1; fi

: >"$tmp/list"
for f in "$dir"/*.png; do [ -e "$f" ] && echo "$f" >>"$tmp/list"; done
for g in "$dir"/*.gif; do
  [ -e "$g" ] || continue
  # mpdecimate drops frames that barely differ from the one before, so a long static stretch costs one OCR.
  ffmpeg -nostdin -loglevel error -i "$g" -vf mpdecimate -fps_mode vfr "$tmp/$(basename "$g" .gif)-%05d.png" || fail=1
done
for f in "$tmp"/*-[0-9]*.png; do [ -e "$f" ] && echo "$f" >>"$tmp/list"; done
hits=$(xargs -P "$(nproc)" -I{} bash -c 'ocr_hit "$1" "$2"' _ {} "$TICKET" <"$tmp/list")
if [ -n "$hits" ]; then
  printf 'FAIL OCR found ticket text in, or could not read: %s\n' "$hits"
  fail=1
fi
echo "OCR read $(wc -l <"$tmp/list") images"
[ "$fail" = 0 ] && echo "PASS nothing to publish shows a ticket or a local path"
exit "$fail"
