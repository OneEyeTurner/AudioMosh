# layout: the room page as a member looks at it. The app hosts and shares a tone, three mosh guests
# join and dj's queued beat takes the stage. The page measures the two bars, the stage card's right
# column, the stage visuals' canvas, the saucers' layer and what shows of each saucer, a parked sky,
# the chat window and the line under the link box (layout.js).

# layout_shot <secs> <name>: shoots the window once the page reports SHOT_<name>.
layout_shot() { wait_for "$1" has_line "$OUT/layout-app.log" "SHOT_$2 " && shot "layout-$2"; }

# layout_ok <check> <least> <line>: at least <least> lines start with <line>, and each ends ok=true.
layout_ok() {
  local log=$OUT/layout-app.log n bad
  n=$(grep -c "^E2E $3" "$log" 2>/dev/null); n=${n:-0}
  bad=$(grep "^E2E $3" "$log" 2>/dev/null | grep -v ' ok=true$' | head -n1)
  [ "$n" -ge "$2" ] && [ -z "$bad" ]
  check "layout $1" $? "${bad:-$n lines: $(grep "^E2E $3" "$log" 2>/dev/null | tail -n1)}"
}

run() {
  say "--- layout: the bars' controls share a height, the stage card's column lines up under every look, a visual reaches past the card, the saucers fly under the page in its open space alone, show over none of it and park, the chat window hides the aliens' own lines, and the line under the link box goes by itself"
  local log=$OUT/layout-app.log beat=$OUT/layout-beat.wav web=$OUT/layout-web js link
  python3 "$HERE/beat.py" make "$beat"; check "layout beat fixture" $?
  mkdir -p "$web" && cp "$beat" "$web/layout-link.wav" && start_web "$web"
  wait_for 10 has_file "$web.port"; check "layout a local server for the pasted link" $?
  link=http://127.0.0.1:$(cat "$web.port")/layout-link.wav
  pipe layout-app
  js=$(cat "$E2E/lib.js" "$JDIR/layout.js")
  printf '%s' "${js//__LINK__/$link}" >"$OUT/layout-script.js"
  rec_start layout
  # The app plays the stage into a WAV, so dj's beat counts as playing and moves the visuals.
  MOSH_E2E_ROLL=400 APP_TIMEOUT=330 launch_app "wav:$OUT/layout-app.wav" "$OUT/layout-script.js" "$SECRET/layout-app.key" "$OUT/layout-app.fifo" "$OUT/layout-app.err"
  local app=$LAUNCHED
  layout_shot 90 column-bars
  layout_shot 30 column-moons
  layout_shot 30 room
  wait_for 60 has_file "$SECRET/layout.ticket"; check "layout app hosted (ticket issued)" $?
  [ -s "$SECRET/layout.ticket" ] || { kill "$app" 2>/dev/null; rec_stop; return; }
  # dj brings the beat, words and a reaction. dj and bo speak on their own, so the chat holds lines no one typed.
  launch_mosh none "$SECRET/layout.ticket" /dev/null "$OUT/layout-dj.err" \
    join - --name dj --identity "$SECRET/layout-dj.key" --relays disabled --duration 300 --listen solo:0:0 \
    --queue "$beat" --queue "$beat" --play-queue --chatter lively --chatter-roll 400 --say="hello from dj" --react comet
  launch_mosh none "$SECRET/layout.ticket" /dev/null "$OUT/layout-bo.err" \
    join - --name bo --identity "$SECRET/layout-bo.key" --relays disabled --duration 300 --listen solo:0:0 --chatter lively --chatter-roll 400 --react ufo
  launch_mosh none "$SECRET/layout.ticket" /dev/null "$OUT/layout-cy.err" \
    join - --name cy --identity "$SECRET/layout-cy.key" --relays disabled --duration 300 --listen solo:0:0 --love --menu library
  local s
  for s in wide-moons wide-sparks wide-aurora wide-river narrow-moons narrow-aurora saucers open-wave open-mosh open-conga chat-all chat aloft settings parked added added-gone; do layout_shot 90 "$s"; done
  wait "$app"; local rc=$?
  rec_stop
  check "layout app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/layout-app.err"
  ! grep -q '^E2E \(PARTFAIL\|FAIL\) ' "$log"; check "layout no part of the page's script failed" $? "$(grep '^E2E \(PARTFAIL\|FAIL\) ' "$log" | head -n3 | paste -sd ';' -)"
  layout_ok "the top bar's and the chat bar's controls share one height and one center line, sharing or not, and one height in a narrow window" 6 "BARS "
  layout_ok "the stage card's column lines up under each of the 11 looks on a live share" 11 "COLUMN kind=live "
  grep -q '^E2E STAGE queued=true ' "$log"; check "layout dj's queued track took the stage" $? "$(grep '^E2E STAGE ' "$log")"
  layout_ok "the stage card's column lines up under each of the 11 looks on a queued track" 11 "COLUMN kind=queue "
  layout_ok "the look picker keeps one place under every look and on both kinds of stage" 1 "PLACES "
  layout_ok "Moons, Sparks, Aurora and River reach into the gutter, fade before the ground goes on and cover no text" 4 "VISUAL where=wide "
  layout_ok "Moons and Aurora do the same in a 640 px window" 2 "VISUAL where=narrow "
  layout_ok "every saucer in the window lies under the page and takes no click" 1 "SKY "
  layout_ok "cy's alien, at work in Library, hovers under the page too and takes no click" 1 "WORKER "
  layout_ok "in the dark theme with two rows the 1100 x 720 page has no open space a saucer fits, so no saucer shows, and none shows over the page" 1 "CROWDED "
  layout_ok "with one row every pattern flies in the open space under the list: saucers show, none over a row, a control, a card, a bar or a line of text, and none hides while it flies" 1 "SEEN "
  layout_ok "the chat window lists typed words, a reaction and an alien's own line, with the switch off" 1 "CHAT_ALL "
  layout_ok "the switch hides the lines no member typed, takes the focus and is saved" 1 "CHAT_HAND "
  grep -q '^E2E SETTINGS park=false off=true labels=Park the aliens|Keep aliens off the controls$' "$log"; check "layout Settings shows both alien settings at their defaults" $? "$(grep '^E2E SETTINGS ' "$log")"
  layout_ok "a flying saucer shows in open sky, parked saucers hold their place while the beat plays and show there too, none shows over the page, and Motion is left alone" 1 "PARK "
  layout_ok "the line under the link box says Added, a screen reader hears it, and it goes by itself after about 6 s" 1 "ADDED "
}
