# signin: a YouTube video that asks for a sign-in. The app hosts, turns on YouTube links from a folder
# that stands in for the releases (tools_fixture), and pastes the video's link with "Use my browser's
# YouTube sign-in" off, on with Chrome and on with Firefox (signin.js). No browser and no account is
# read: the fake yt-dlp answers by its arguments alone.

# signin_ytdlp <out>: writes <out>/signin-ytdlp.sh, the script MOSH_FAKE_YTDLP names. It keeps each
# run's arguments in <out>/signin-run-<n>.args. Without --cookies-from-browser it answers as yt-dlp
# answers an age-restricted video. With chrome it finds no cookie store, and names a path as yt-dlp
# does. With any other browser it downloads <out>/signin-song.wav.
signin_ytdlp() {
  local d=$1
  cat >"$d/signin-ytdlp.sh" <<EOF || return 1
#!/bin/sh
D='$d'
EOF
  cat >>"$d/signin-ytdlp.sh" <<'EOF' || return 1
n=$(ls "$D"/signin-run-*.args 2>/dev/null | wc -l)
printf '%s\n' "$@" >"$D/signin-run-$((n + 1)).args"
browser= prev= last=
for a; do
  [ "$prev" = --cookies-from-browser ] && browser=$a
  prev=$a last=$a
done
[ "$last" = 'https://www.youtube.com/watch?v=AudioMosh18' ] || { echo "ERROR: journey signin's yt-dlp was asked for something else" >&2; exit 1; }
case $browser in
  '')
    echo 'ERROR: [youtube] AudioMosh18: Sign in to confirm your age. This video may be inappropriate for some users. Use --cookies-from-browser or --cookies for the authentication. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp  for how to manually pass cookies. Also see  https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies  for tips on effectively exporting YouTube cookies' >&2
    exit 1 ;;
  chrome)
    echo 'ERROR: could not find chrome cookies database in "/home/ada/.config/google-chrome"' >&2
    exit 1 ;;
  *)
    echo 'audiomosh-meta {"title": "Night Shift (Uncut)", "duration": 3, "ext": "wav"}' >&2
    cat "$D/signin-song.wav" ;;
esac
EOF
  chmod +x "$d/signin-ytdlp.sh"
}

# signin_args <n>: run <n>'s arguments on one line, joined by blanks.
signin_args() { paste -sd' ' "$OUT/signin-run-$1.args" 2>/dev/null; }

run() {
  say "--- signin: a video that asks for a sign-in says so with the switch off, and downloads through the browser's sign-in with it on"
  local log=$OUT/signin-app.log settings=$SECRET/signin-app.key.settings.json
  python3 -I - "$OUT/signin-song.wav" <<'PY'
import sys, wave, numpy as np
t = np.arange(48000 * 3) / 48000
x = (0.3 * np.sin(2 * np.pi * 440 * t) * 32767).astype("<i2")
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(x.tobytes())
PY
  check "signin song fixture" $?
  tools_fixture "$OUT/signin-tools"; check "signin stand-in for the yt-dlp and Deno releases" $?
  signin_ytdlp "$OUT"; check "signin a yt-dlp that asks for a sign-in, with no network" $?
  pipe signin-app
  cat "$E2E/lib.js" "$JDIR/signin.js" >"$OUT/signin-script.js"
  rec_start signin
  MOSH_FAKE_YTDLP=$OUT/signin-ytdlp.sh MOSH_E2E_TOOLS=$OUT/signin-tools launch_app none "$OUT/signin-script.js" "$SECRET/signin-app.key" "$OUT/signin-app.fifo" "$OUT/signin-app.err"
  local app=$LAUNCHED
  wait_for 90 has_line "$log" "OFF " && shot signin-off
  wait_for 60 has_line "$log" "UNREAD " && shot signin-unread
  wait_for 60 has_line "$log" "PICKED " && shot signin-setting
  wait_for 60 has_line "$log" "SIGNED_IN " && shot signin-room
  wait "$app"; local rc=$?
  rec_stop
  check "signin app exit 0" "$rc" "exit $rc"
  app_errors_to_job_log "$rc" "$OUT/signin-app.err"
  ! grep -q '^E2E FAIL ' "$log"; check "signin the page's script ran to its end" $? "$(grep '^E2E FAIL ' "$log" | head -n1)"

  grep -qx "E2E OFF queued=false leaks=false error=YouTube asks for a sign-in for this video. Turn on Use my browser's YouTube sign-in in Settings, Library, YouTube links." "$log"
  check "signin with the switch off the box names the cause and the setting, and none of yt-dlp's advice" $? "$(grep '^E2E OFF ' "$log")"
  grep -qx "E2E SETTING checked=false browser=false name=Use my browser's YouTube sign-in" "$log"
  check "signin Settings shows the switch off, by its name, and no browser list yet" $? "$(grep '^E2E SETTING ' "$log")"
  grep -qx 'E2E ON checked=true saved=true,firefox list=select shown=firefox options=firefox,brave,chrome,chromium,edge,opera,vivaldi,whale' "$log"
  check "signin turned on, it saves and lists the eight browsers yt-dlp reads on Linux, Firefox first, in a select" $? "$(grep '^E2E ON ' "$log")"
  grep -qx "E2E UNREAD queued=false leaks=false error=yt-dlp could not read Chrome's cookies. A browser can lock or encrypt them, as Chrome often does on Windows. Pick Firefox in Settings, Library, YouTube links, and sign in to YouTube there." "$log"
  check "signin a cookie store yt-dlp cannot read says so in plain words, with no path and none of yt-dlp's text" $? "$(grep '^E2E UNREAD ' "$log")"
  grep -qx 'E2E PICKED checked=true shown=firefox saved=firefox' "$log"
  check "signin the browser picked is saved" $? "$(grep '^E2E PICKED ' "$log")"
  grep -qx 'E2E SIGNED_IN queued=true title=Night Shift (Uncut) error=none' "$log"
  check "signin with Firefox picked the song downloads and queues" $? "$(grep '^E2E SIGNED_IN ' "$log")"

  # Five runs: one with the switch off, then a plain run and a run with cookies for each browser.
  local n; n=$(find "$OUT" -maxdepth 1 -name 'signin-run-*.args' | wc -l)
  [ "$n" = 5 ]; check "signin yt-dlp ran five times: once with the switch off, twice for each browser" $? "$n runs"
  local plain=0 r
  for r in 1 2 4; do grep -q -- '--cookies' "$OUT/signin-run-$r.args" 2>/dev/null || plain=$((plain + 1)); done
  [ "$plain" = 3 ]; check "signin every first run carries no cookies argument" $? "$plain of 3"
  [ "$(grep -c -- '--cookies' "$OUT/signin-run-3.args" 2>/dev/null)" = 1 ] && [[ " $(signin_args 3) " == *" --cookies-from-browser chrome "* ]]
  check "signin the second run for Chrome carries --cookies-from-browser chrome, once" $? "$(signin_args 3 | grep -o -- '--cookies[^ ]* [^ ]*')"
  [ "$(grep -c -- '--cookies' "$OUT/signin-run-5.args" 2>/dev/null)" = 1 ] && [[ " $(signin_args 5) " == *" --cookies-from-browser firefox "* ]]
  check "signin the second run for Firefox carries --cookies-from-browser firefox, once" $? "$(signin_args 5 | grep -o -- '--cookies[^ ]* [^ ]*')"
  jq -e '.youtubeSignIn == true and .youtubeBrowser == "firefox"' "$settings" >/dev/null 2>&1
  check "signin settings.json keeps the switch and the browser's name, and nothing else of the browser" $? "$(grep -o '"youtube[A-Za-z]*": [^,]*' "$settings" 2>/dev/null | paste -sd' ' -)"
  ! grep -rqa -- '--cookies\|cookies database\|/home/ada' "$OUT/signin-app.err" "$log"
  check "signin the app's own output holds none of yt-dlp's words" $?
}
