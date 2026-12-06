#!/usr/bin/env bash
# proof-scan.sh <dir>: fail when anything in <dir>, which the proof job is about to publish, could
# show a room ticket or a local path. Text: every file, binaries included. Pixels: OCR of every PNG
# and of every distinct GIF frame. It first reads fixed canary images that hold fake tickets at the UI's
# text size, so an OCR that cannot read tickets fails the scan instead of passing it.
# Needs ImageMagick, tesseract and ffmpeg. Prints file names only, never what matched.
set -uo pipefail

dir=${1:?usage: proof-scan.sh <dir>}
# OCR reads the 1 of mosh1 as 1, l, i or |. The header's masked ticket reads as moshle*eeee and stays clear.
TICKET='mosh[1il|][a-z0-9]{16,}'
PATHS='/home/|/Users/|/root/|/tmp/|runner/work|[A-Za-z]:\\Users'
tmp=$(mktemp -d)
mkdir "$tmp/canaries" "$tmp/frames"
trap 'rm -r -f -- "$tmp"' EXIT
fail=0

# One thread per tesseract: parallel instances with OpenMP threads each slow to a crawl.
export OMP_THREAD_LIMIT=1
# ocr <image>: the text tesseract reads. Fails when the OCR fails or takes over 2 minutes.
ocr() { set -o pipefail; convert "$1" -resize 200% -colorspace gray png:- | timeout 120 tesseract - - --psm 11 2>/dev/null; }
# ocr_hit <image> <regex>: prints the image's name when its text matches, or when it cannot be read.
ocr_hit() { local t; t=$(ocr "$1") || { echo "$(basename "$1") (unreadable)"; return; }; grep -Eiq "$2" <<<"$t" && basename "$1"; }
# canary_read <image> <regex>: succeeds only when the OCR reads the image and its text matches.
canary_read() { local t; t=$(ocr "$1") && grep -Eiq "$2" <<<"$t"; }
export -f ocr ocr_hit canary_read

# Fake ticket bodies, fixed so that a run never fails on an unlucky string. The OCR splits about one
# random ticket in five into words, which TICKET rightly does not match, so a random canary failed
# about one run in five. These are the first strings of base32(sha256("audiomosh canary <n>")), n = 0,
# 4 and 6, that tesseract 5.3 and 5.5 read in all six renderings below. Together they hold every base32
# character. The OCR must read each of them, drawn as the UI draws text (DejaVu Sans Mono at 12, 13 and
# 14 px, dark on light and light on dark), or the scan fails. Bodies only, so the repo holds no mosh1 string.
CANARIES=(aqwzzrrgmaaxynod7bkrz46kgjbx7derpnsyaxopng3s oifnbi62zzl34hqzpsgreedh7ezhubkhcc7gfzrnki2a
  ntas7oh5ryvee3yf72qgu7agllttovmym2mdzqi74lox)
: >"$tmp/canaries.list"
for i in "${!CANARIES[@]}"; do
  for pt in 12 13 14; do
    for scheme in "dark #0f1117 #e5e7eb" "light #ffffff #111827"; do
      read -r name bg fg <<<"$scheme"
      f=$tmp/canaries/canary-$i-$pt-$name.png
      convert -size 1100x200 xc:"$bg" -font DejaVu-Sans-Mono -pointsize "$pt" -fill "$fg" \
        -annotate +380+100 "mosh1${CANARIES[$i]}" "$f"
      echo "$f" >>"$tmp/canaries.list"
    done
  done
done
missed=$(xargs -P "$(nproc)" -I{} bash -c 'canary_read "$1" "$2" || basename "$1"' _ {} "$TICKET" <"$tmp/canaries.list")
if [ -n "$missed" ]; then
  printf 'FAIL the OCR cannot read these canaries, so it cannot vouch for the images: %s\n' "$(tr '\n' ' ' <<<"$missed")"
  exit 1
fi
echo "PASS the OCR reads all $(wc -l <"$tmp/canaries.list") canaries"

if grep -raEil "$TICKET" "$dir"; then echo "FAIL ticket text in the files above"; fail=1; fi
if grep -raEl "$PATHS" "$dir"; then echo "FAIL a local path in the files above"; fail=1; fi

: >"$tmp/list"
for f in "$dir"/*.png; do [ -e "$f" ] && echo "$f" >>"$tmp/list"; done
for g in "$dir"/*.gif; do
  [ -e "$g" ] || continue
  # mpdecimate drops frames that barely differ from the one before, so a long static stretch costs one OCR.
  ffmpeg -nostdin -loglevel error -i "$g" -vf mpdecimate -fps_mode vfr "$tmp/frames/$(basename "$g" .gif)-%05d.png" || fail=1
done
for f in "$tmp"/frames/*.png; do [ -e "$f" ] && echo "$f" >>"$tmp/list"; done
hits=$(xargs -P "$(nproc)" -I{} bash -c 'ocr_hit "$1" "$2"' _ {} "$TICKET" <"$tmp/list")
if [ -n "$hits" ]; then
  printf 'FAIL OCR found ticket text in, or could not read: %s\n' "$hits"
  fail=1
fi
echo "OCR read $(wc -l <"$tmp/list") images"
[ "$fail" = 0 ] && echo "PASS nothing to publish shows a ticket or a local path"
exit "$fail"
