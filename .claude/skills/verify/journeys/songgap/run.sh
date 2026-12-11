# songgap: round robin, one song a turn. bo shares mpv, which plays two songs back to back, with the
# hand-off set to Pause. Each time bo's song ends the turn passes to ada's queue, and cy records the
# stage. The check reads from cy's recording what the room hears of the two songs. See README.md.

# songgap_peer <name> <stderr> <output> <mosh args...>: a `mosh join` peer on the journey's ticket; sets LAUNCHED.
songgap_peer() {
  local name=$1 err=$2 out=$3; shift 3
  launch_mosh "$out" "$SECRET/songgap.ticket" /dev/null "$err" \
    join - --name "$name" --identity "$SECRET/songgap-$name.key" --listen stage --relays disabled --duration 150 "$@"
}

# songgap_turns <host stderr>: how many of bo's turns have started, by the stage the host's room lines end with.
songgap_turns() {
  awk '/^(joined as member 0: )?host "ada", / { now = ($NF == "bo:0"); if (now && !was) n++; was = now } END { print n + 0 }' "$1" 2>/dev/null
}
songgap_played() { [ "$(songgap_turns "$1")" -ge "$2" ]; } # songgap_played <host stderr> <turns>

run() {
  media_sink songgap || return
  local sink=$MEDIA_SINK ipc=$MPV_DIR/songgap.sock media=$OUT/songgap-media
  say "--- songgap: a player's song ends, the round robin turn passes, and the room misses nothing of either song"
  local made; made=$(python3 -I "$JDIR/songgap.py" tracks "$OUT" 2>&1)
  check "songgap writes its songs" $? "$(paste -sd'|' <<<"$made")"
  wait_for 10 null_sink "$sink"; check "songgap $sink is a null sink" $?
  pipe songgap-host
  launch_mosh none /dev/null "$OUT/songgap-host.fifo" "$OUT/songgap-host.err" \
    host --name ada --turns in-turn --relays disabled --identity "$SECRET/songgap-ada.key" --duration 150 \
    --queue "$OUT/songgap-other-long.wav" --queue "$OUT/songgap-other.wav" --queue "$OUT/songgap-other.wav" \
    --queue "$OUT/songgap-other.wav" --queue "$OUT/songgap-other.wav"
  local host=$LAUNCHED
  wait_for 30 has_file "$SECRET/songgap.ticket"; check "songgap host ready (ticket issued)" $?
  [ -s "$SECRET/songgap.ticket" ] || { kill "$host" 2>/dev/null; return; }
  # mpv plays the two songs in a loop, into the null sink, and is turned up there so the share has sound.
  launch_player "$sink" "$ipc" "$OUT/songgap-mpv.log" --loop-playlist=inf "$media/first.flac" "$media/second.flac"
  local mpv=$LAUNCHED
  wait_for 10 test -S "$ipc"; check "songgap mpv started" $?
  loud_player "$mpv" "$ipc" "$OUT/songgap-loud"; check "songgap mpv plays at full volume into the null sink" $? "$(cat "$OUT/songgap-loud" 2>/dev/null)"
  songgap_peer bo "$OUT/songgap-bo.err" none --publish app:mpv --show-playing --handoff pause
  local bo=$LAUNCHED
  songgap_peer cy "$OUT/songgap-cy.err" "wav:$OUT/songgap-heard.wav"
  local cy=$LAUNCHED
  # ada's long song, then bo, ada, bo, ada, bo, ada: three of bo's turns end on a song's end.
  wait_for 120 songgap_played "$OUT/songgap-host.err" 4
  check "songgap bo's fourth turn starts" $? "$(songgap_turns "$OUT/songgap-host.err") turns of bo"
  sleep 3
  quiet_player "$mpv" "$ipc"
  kill -INT "$cy" "$bo" "$host" 2>/dev/null; wait "$cy" "$bo" "$host" 2>/dev/null
  kill "$mpv" 2>/dev/null
  [ -s "$OUT/songgap-heard.wav" ]; check "songgap cy recorded the stage" $? || return
  local r line
  r=$(python3 -I "$JDIR/songgap.py" check "$OUT/songgap-heard.wav" "$OUT/songgap-heard.png" 2>&1)
  while IFS= read -r line; do say "songgap $line"; done < <(grep -v '^check ' <<<"$r")
  grep -q '^check ' <<<"$r" || check "songgap measures its recording" 1 "$(tail -n 3 <<<"$r" | paste -sd'|')"
  while IFS= read -r line; do
    line=${line#check }
    case $line in
      ok\ *) line=${line#ok }; check "${line%%: *}" 0 "${line#*: }" ;;
      *) line=${line#FAIL }; check "${line%%: *}" 1 "${line#*: }" ;;
    esac
  done < <(grep '^check ' <<<"$r")
}
