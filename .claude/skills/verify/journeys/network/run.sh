# network: the app joins a mosh host's room and sets how late it hears it, in Settings under Network.
# A mosh guest that joins prints every member's delay once, so one joins for each figure: mosh prints
# a member's delay again only when its level changes, not when the number does.

# network_ada <reader>: the delay the room listed for ada when <reader> joined.
network_ada() { sed -n 's/^latency "ada" [a-z]* \([0-9]*\) ms$/\1/p' "$OUT/network-$1.err" 2>/dev/null | head -n1; }
network_listed() { [ -n "$(network_ada "$1")" ]; }
# network_read <reader>: a mosh guest joins as <reader>, and READ becomes the delay it prints for ada.
network_read() {
  launch_mosh none "$SECRET/network.ticket" /dev/null "$OUT/network-$1.err" \
    join - --name "$1" --identity "$SECRET/network-$1.key" --relays disabled --duration 60
  local peer=$LAUNCHED
  wait_for 50 network_listed "$1"
  READ=$(network_ada "$1")
  # The page waits to see the reader in the room, so it stays a moment.
  sleep 3
  kill "$peer" 2>/dev/null; wait "$peer" 2>/dev/null
}

# network_line <secs> <line>: waits for the page to report <line>. Fails at once when the page has ended.
network_line() {
  wait_for "$1" has_line "$OUT/network-app.log" "\\($2\\|EXIT\\) "
  has_line "$OUT/network-app.log" "$2 "
}

# network_now <log>: true when Right now shows every figure, each in a range that only a wrong one
# leaves: a loopback trip under 500 ms, at most half the packets lost or late, 100 to 400 ms of buffer.
network_now() {
  local pct='(none|under 0\.1 %|([0-9]\.[0-9]|[1-4]?[0-9]) %)'
  grep -Eqx "E2E NOW To the host and back=\[(Under 1|[1-9]|[1-9][0-9]|[1-4][0-9][0-9]) ms, direct\] Packets lost, last 10 s=\[$pct\] Packets late, last 10 s=\[$pct\] Buffer=\[[1-3][0-9][0-9] ms of 200 ms\] Output device=\[AudioMosh is not playing to a device\.\] wireless=false" "$1"
}

# network_file <filter>: true when settings.json passes the jq filter.
network_file() { jq -e "$1" "$SECRET/network-app.key.settings.json" >/dev/null 2>&1; }
network_kept() { jq -c '{hearWithRoom, nudgeMs, buffer}' "$SECRET/network-app.key.settings.json" 2>/dev/null; }

run() {
  say "--- network: Smooth and a 200 ms nudge put the app 350 ms later for the whole room, and Balanced and no nudge put it back"
  local log=$OUT/network-app.log READ='' before late back js t
  pipe network-host
  pipe network-app network-none # the app hosts nothing, so this ticket never comes
  launch_mosh none /dev/null "$OUT/network-host.fifo" "$OUT/network-host.err" \
    host --name h --publish tone:440 --relays disabled --identity "$SECRET/network-host.key" --duration 600
  local host=$LAUNCHED
  wait_for 30 has_file "$SECRET/network.ticket"; check "network mosh host ready (ticket issued)" $?
  [ -s "$SECRET/network.ticket" ] || return
  # bo joins first and so is the next host: that chip would hide the figure on ada's row.
  launch_mosh none "$SECRET/network.ticket" /dev/null "$OUT/network-bo.err" \
    join - --name bo --identity "$SECRET/network-bo.key" --relays disabled --duration 600
  local bo=$LAUNCHED
  wait_for 50 grep -q '^latency "bo" ' "$OUT/network-bo.err"; check "network a mosh guest is in the room before the app" $?
  t=$(<"$SECRET/network.ticket"); js=$(cat "$E2E/lib.js" "$JDIR/network.js")
  printf '%s' "${js//__TICKET__/$t}" >"$SECRET/network-script.js"; t=
  rec_start network
  # A WAV, because an app with no output reports no delay.
  APP_TIMEOUT=590 launch_app "wav:$OUT/network-app.wav" "$SECRET/network-script.js" "$SECRET/network-app.key" "$OUT/network-app.fifo" "$OUT/network-app.err"
  local app=$LAUNCHED
  wait_for 60 has_line "$log" LOBBY && shot network-lobby
  network_line 200 BEFORE && network_read r1; before=$READ READ=
  network_line 60 SETTINGS && shot network-settings
  network_line 60 NOW && shot network-now
  network_line 30 SMOOTH && shot network-smooth
  network_file '.buffer == "smooth" and .nudgeMs == 200 and .hearWithRoom == false'
  check "network settings.json keeps Smooth and a nudge of 200 ms, the switch off" $? "$(network_kept)"
  network_line 200 LATE && shot network-room && network_read r2; late=$READ READ=
  network_line 60 HEAR && shot network-hear
  network_file '.buffer == "balanced" and .nudgeMs == 0 and .hearWithRoom == true'
  check "network settings.json keeps Balanced, no nudge and the switch on" $? "$(network_kept)"
  network_line 200 BACK && network_read r3; back=$READ
  wait "$app"; local rc=$?
  rec_stop
  kill "$bo" "$host" 2>/dev/null; wait "$bo" "$host" 2>/dev/null
  rm -f -- "$OUT/network-app.wav" # minutes of a tone
  check "network app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/network-app.err"
  ! grep -q '^E2E FAIL ' "$log"; check "network the page's script ran to its end" $? "$(grep '^E2E FAIL ' "$log" | head -n1)"

  grep -qx 'E2E SETTINGS hear=false nudge=0 said="No nudge" buffer=balanced line=""' "$log"
  check "network a new install has the switch off, no nudge and Balanced" $? "$(grep '^E2E SETTINGS ' "$log")"
  network_now "$log"
  check "network Right now shows the trip, the packets and the buffer as figures in range, and no device for a WAV" $? "$(grep '^E2E NOW ' "$log")"
  grep -qx 'E2E SMOOTH saved=true hear=false nudge=200 said="200 ms later" buffer=smooth line=""' "$log"
  check "network Smooth and a nudge of 200 ms show as picked and are saved" $? "$(grep '^E2E SMOOTH ' "$log")"
  # Smooth alone adds 150 ms and the nudge alone 200, so 60 ms either way still needs both.
  [ -n "$before" ] && [ -n "$late" ] && [ $((late - before)) -ge 290 ] && [ $((late - before)) -le 410 ]
  check "network the room lists the app about 350 ms later with both" $? "a mosh guest read ${before:-none} ms, then ${late:-none} ms; the app's own row: $(grep '^E2E LATE ' "$log")"
  [ -n "$before" ] && [ -n "$back" ] && [ $((back - before)) -ge -60 ] && [ $((back - before)) -le 60 ]
  check "network Balanced and no nudge put the listed delay back" $? "a mosh guest read ${before:-none} ms at first and ${back:-none} ms at the end; the app's own row: $(grep '^E2E BACK ' "$log")"
  grep -qx 'E2E BALANCED saved=true hear=false nudge=0 said="No nudge" buffer=balanced line=""' "$log"
  check "network Balanced and no nudge show as picked and are saved" $? "$(grep '^E2E BALANCED ' "$log")"
  grep -qx 'E2E HEAR saved=true hear=true nudge=0 said="No nudge" buffer=balanced line="Starts when an app you share is on stage\."' "$log"
  check "network the switch on with nothing shared says it starts when an app you share is on stage" $? "$(grep '^E2E HEAR ' "$log")"
  grep -qx 'E2E OFF saved=true hear=false nudge=0 said="No nudge" buffer=balanced line=""' "$log" && network_file '.hearWithRoom == false'
  check "network the switch turns off again, and its line goes" $? "$(grep '^E2E OFF ' "$log")"
}
