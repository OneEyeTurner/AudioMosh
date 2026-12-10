# Sourced by verify.sh and ci.sh, never run. A journey can live in its own folder,
# journeys/<name>/ beside scripts/ (journeys/README.md). It needs HERE, the scripts directory.
# It starts nothing and writes nothing.
JOURNEYS_DIR=$(dirname "$HERE")/journeys

# journey_names: prints each folder of journeys/ that has a journey's name, one a line, in glob order.
# Any other folder is named on stderr, and then it returns 1. A journeys/ that is a link names nothing.
journey_names() {
  local d n rc=0
  if [ -L "${JOURNEYS_DIR%/}" ]; then echo "journeys: a link, not a folder" >&2; return 1; fi
  for d in "$JOURNEYS_DIR"/*/; do
    [ -d "$d" ] || continue
    n=$(basename "$d")
    if [ -L "${d%/}" ]; then
      echo "journeys/$n: a link, not a folder" >&2; rc=1
    elif [[ $n =~ ^[a-z][a-z0-9]{1,23}$ ]]; then
      printf '%s\n' "$n"
    else
      echo "journeys/$n: not a journey's name (a letter, then 1 to 23 of a-z and 0-9)" >&2; rc=1
    fi
  done
  return "$rc"
}

# in_folder <id>: true for a folder journey. Its name has two characters or more, and a lettered
# journey's id has one.
in_folder() { [ "${#1}" -gt 1 ]; }

own_file() { [ -f "$JOURNEYS_DIR/$1/$2" ] && [ ! -L "$JOURNEYS_DIR/$1/$2" ]; }

# owns <journey> <name>: true when <name> is a file name the journey may write.
owns() { [ "$2" = "$1" ] || [[ $2 == "$1"-?* ]]; }

# gallery_lines <journey>: the journey's `gallery` file, parsed. One tab-separated line per entry:
#   what<TAB><text>
#   tone<TAB><hz><TAB><wav file>
#   shot<TAB><name><TAB><caption>
#   clip<TAB><name><TAB><fps,fps,...><TAB><caption>
# A line it refuses goes to stderr as "gallery line <N>: <why>" and is not printed; then it returns 1.
# A tab in the file reads as a blank.
gallery_lines() {
  local j=$1 f=$JOURNEYS_DIR/$1/gallery n=0 rc=0 line kind a b rest what= tone=
  own_file "$j" gallery || { echo "gallery: no such file journeys/$j/gallery" >&2; return 1; }
  while IFS= read -r line || [ -n "$line" ]; do
    n=$((n + 1)); line=${line//$'\t'/ }
    [[ $line =~ ^[[:space:]]*(#|$) ]] && continue
    read -r kind rest <<<"$line"
    case $kind in
      what)
        if [ -n "$what" ]; then echo "gallery line $n: a second what" >&2; rc=1
        elif [ -z "$rest" ]; then echo "gallery line $n: what has no text" >&2; rc=1
        else what=1; printf 'what\t%s\n' "$rest"; fi ;;
      tone)
        read -r a b <<<"$rest"
        if [ -n "$tone" ]; then echo "gallery line $n: a second tone" >&2; rc=1
        elif ! [[ $a =~ ^[0-9]+$ ]]; then echo "gallery line $n: tone hz is not digits" >&2; rc=1
        elif ! [[ $b =~ ^$j(-[a-z0-9]+)+\.wav$ ]]; then echo "gallery line $n: tone wav is not $j-<words>.wav" >&2; rc=1
        else tone=1; printf 'tone\t%s\t%s\n' "$a" "$b"; fi ;;
      shot)
        read -r a b <<<"$rest"
        if ! [[ $a =~ ^$j(-[a-z0-9]+)+$ ]]; then echo "gallery line $n: shot name is not $j-<words>" >&2; rc=1
        elif [ -z "$b" ]; then echo "gallery line $n: shot has no caption" >&2; rc=1
        else printf 'shot\t%s\t%s\n' "$a" "$b"; fi ;;
      clip)
        read -r a b rest <<<"$rest"
        if ! [[ $a =~ ^$j(-[a-z0-9]+)+$ ]]; then echo "gallery line $n: clip name is not $j-<words>" >&2; rc=1
        elif ! [[ $b =~ ^[0-9]+(,[0-9]+)*$ ]]; then echo "gallery line $n: clip frame rates are not digits joined by commas" >&2; rc=1
        elif [ -z "$rest" ]; then echo "gallery line $n: clip has no caption" >&2; rc=1
        else printf 'clip\t%s\t%s\t%s\n' "$a" "$b" "$rest"; fi ;;
      *) echo "gallery line $n: unknown first word '$kind'" >&2; rc=1 ;;
    esac
  done <"$f"
  [ -n "$what" ] || { echo "gallery: no what line" >&2; rc=1; }
  return "$rc"
}
