# stagesound: what a guest hears of the stage. The app joins a Queue room as a guest and owns no song.
# `mosh host` records the stage at 100% as the reference, ann queues a quiet song, bo a loud one and cy
# a long one, and the app records what it plays at 30%. See README.md.

# stagesound_peer <name> <song>: a `mosh join` peer that queues the song and plays no sound; sets LAUNCHED.
stagesound_peer() {
  launch_mosh none "$SECRET/stagesound.ticket" /dev/null "$OUT/stagesound-$1.err" \
    join - --name "$1" --identity "$SECRET/stagesound-$1.key" --listen stage --relays disabled --duration 300 \
    --queue "$OUT/stagesound-$2.wav"
}

# stagesound_script <phase> <ticket>: the app's script for the phase, with the ticket, in $SECRET.
stagesound_script() {
  local js; js=$(cat "$E2E/lib.js" "$JDIR/stagesound.js")
  js=${js//__PHASE__/$1}
  printf '%s' "${js//__TICKET__/$2}" >"$SECRET/stagesound-$1.js"
}

# stagesound_wait <secs> <step> <log> <line>: waits for the app's line, or fails a check that names the step.
stagesound_wait() {
  wait_for "$1" has_line "$3" "$4" && return 0
  check "stagesound app reaches $2" 1 "no '$4' line in $(basename "$3") after $1 s"
  return 1
}

run() {
  say "--- stagesound: a guest sets the stage to 30% and hears a quiet and a loud song as loud as each other, at that level, through a restart, and changes the effects of another member's song"
  local log=$OUT/stagesound-app.log again=$OUT/stagesound-again.log
  local songs; songs=$(python3 -I "$JDIR/stagesound.py" tracks "$OUT" 2>&1)
  check "stagesound writes its four songs" $? "$(paste -sd'|' <<<"$songs")"
  pipe stagesound-host stagesound
  pipe stagesound-app stagesound-app
  pipe stagesound-again stagesound-again
  launch_mosh "wav:$OUT/stagesound-ref.wav" /dev/null "$OUT/stagesound-host.fifo" "$OUT/stagesound-host.err" \
    host --name host --mode queue --relays disabled --identity "$SECRET/stagesound-host.key" --duration 300
  local host=$LAUNCHED app= app2= rc=1 rc2=1
  local peers=() stopped=1
  wait_for 30 has_file "$SECRET/stagesound.ticket"; check "stagesound host ready (ticket issued)" $?
  [ -s "$SECRET/stagesound.ticket" ] || { kill "$host" 2>/dev/null; return; }
  local t; t=$(<"$SECRET/stagesound.ticket")
  stagesound_script first "$t"
  stagesound_script again "$t"
  t=
  rec_start stagesound
  # The first launch: the level, then three songs of three owners, then the effects of the third.
  while :; do
    APP_TIMEOUT=170 launch_app "wav:$OUT/stagesound-app.wav" "$SECRET/stagesound-first.js" "$SECRET/stagesound-app.key" "$OUT/stagesound-app.fifo" "$OUT/stagesound-app.err"
    app=$LAUNCHED
    stagesound_wait 90 "its joined room and the 30% level" "$log" LEVEL_SET || break
    stagesound_peer ann quiet; peers+=("$LAUNCHED")
    stagesound_wait 60 "ann's song in the queue" "$log" "QUEUED 1" || break
    stagesound_peer bo loud; peers+=("$LAUNCHED")
    stagesound_wait 60 "bo's song in the queue" "$log" "QUEUED 2" || break
    stagesound_peer cy fx; peers+=("$LAUNCHED")
    stagesound_wait 150 "the effects of cy's song" "$log" EFFECTS || break
    shot stagesound-effects
    stopped=0
    break
  done
  [ -n "$app" ] && { [ "$stopped" = 0 ] || kill "$app" 2>/dev/null; wait "$app"; rc=$?; }
  # The second launch: the same identity and settings, one more song by another member.
  stopped=1
  while [ "$rc" = 0 ]; do
    APP_TIMEOUT=110 launch_app "wav:$OUT/stagesound-app2.wav" "$SECRET/stagesound-again.js" "$SECRET/stagesound-app.key" "$OUT/stagesound-again.fifo" "$OUT/stagesound-again.err"
    app2=$LAUNCHED
    stagesound_wait 90 "the room again" "$again" RESTART || break
    stagesound_peer dee after; peers+=("$LAUNCHED")
    stagesound_wait 90 "dee's song on stage" "$again" "TRACK title=stagesound-after" || break
    shot stagesound-level
    stopped=0
    break
  done
  [ -n "$app2" ] && { [ "$stopped" = 0 ] || kill "$app2" 2>/dev/null; wait "$app2"; rc2=$?; }
  rec_stop
  kill -INT "$host" "${peers[@]}" 2>/dev/null; wait "$host" "${peers[@]}" 2>/dev/null
  sleep 0.5
  check "stagesound first launch exit 0" "$rc" "exit $rc"
  check "stagesound second launch exit 0" "$rc2" "exit $rc2"
  [ -s "$OUT/stagesound-app2.wav" ] || return
  local r line
  r=$(python3 -I "$JDIR/stagesound.py" check "$log" "$again" "$OUT/stagesound-ref.wav" "$OUT/stagesound-app.wav" "$OUT/stagesound-app2.wav" "$OUT" 2>&1)
  while IFS= read -r line; do say "stagesound $line"; done < <(grep -v '^check ' <<<"$r")
  grep -q '^check ' <<<"$r" || check "stagesound measures its recordings" 1 "$(tail -n 3 <<<"$r" | paste -sd'|')"
  while IFS= read -r line; do
    line=${line#check }
    case $line in
      ok\ *) line=${line#ok }; check "${line%%: *}" 0 "${line#*: }" ;;
      *) line=${line#FAIL }; check "${line%%: *}" 1 "${line#*: }" ;;
    esac
  done < <(grep '^check ' <<<"$r")
}
