#!/usr/bin/env bash
# ci.sh: the proof job's run (.github/workflows/ci.yml, job `proof`). CI only, never on a desktop.
# Starts a private PipeWire whose only sink is the null sink mosh-null, and an Xvfb display the size
# of the app window. Runs verify.sh with VERIFY_CI=1 against the binaries the build-app job made, then
# turns its evidence into the gallery in target/verify/proof/: per journey the screenshots, a GIF, a
# spectrogram and a waveform of the recorded tone, plus proof.json without URLs (.github/scripts/proof.sh
# adds them). Run it inside dbus-run-session with XDG_RUNTIME_DIR set to a new private directory.
# Exits with verify.sh's code. `ci.sh gallery` only rebuilds the gallery from target/verify and starts nothing.
set -uo pipefail

MODE=${1:-run}
[ "$MODE" = gallery ] || [ "${CI:-}" = true ] || { echo "ci.sh runs only in CI: it starts its own PipeWire and X server" >&2; exit 2; }
[ "$MODE" = gallery ] || { [ -n "${XDG_RUNTIME_DIR:-}" ] && [ ! -e "$XDG_RUNTIME_DIR/pipewire-0" ] ||
  { echo "refusing: set XDG_RUNTIME_DIR to a new directory that holds no PipeWire socket" >&2; exit 2; }; }

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(git -C "$HERE" rev-parse --show-toplevel) || exit 1
OUT=$ROOT/target/verify
P=$OUT/proof
DISP=:99
GIF_MAX=5000000 # bytes per GIF
PIDS=()
trap 'for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done' EXIT

audio() {
  local id= _ wp
  pipewire >/dev/null 2>&1 & PIDS+=($!)
  # WirePlumber exits when PipeWire's socket is not there yet, and nothing starts it again: no
  # sink then becomes the default, and the doctor refuses to run. So the socket answers first.
  for _ in $(seq 50); do pw-cli info 0 >/dev/null 2>&1 && break; sleep 0.2; done
  wireplumber >"$XDG_RUNTIME_DIR/wireplumber.log" 2>&1 & wp=$!; PIDS+=($wp)
  pipewire-pulse >/dev/null 2>&1 & PIDS+=($!)
  pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=mosh-null media.class=Audio/Sink object.linger=true audio.position=[FL FR] }' >/dev/null
  for _ in $(seq 50); do
    id=$(pw-dump 2>/dev/null | jq -r '.[] | select(.info.props["node.name"]? == "mosh-null") | .id' | head -n1)
    [ -n "$id" ] && break; sleep 0.2
  done
  # WirePlumber can see the node in pw-dump before it has taken it up, and then refuses to make it
  # the default ("failed to set default node"), so keep asking until it reports mosh-null.
  for _ in $(seq 50); do
    [ -n "$id" ] || break
    wpctl set-default "$id" 2>/dev/null &&
      timeout 5 wpctl inspect @DEFAULT_AUDIO_SINK@ 2>/dev/null | grep 'node.name = "mosh-null"' >/dev/null && break
    sleep 0.2
  done
  wpctl status | sed -n '/^Audio/,/^Video/p'
  # What a failed doctor check needs to be read: whether WirePlumber lives, and its last words.
  if ! kill -0 "$wp" 2>/dev/null; then
    echo "wireplumber is not running:"; tail -n 20 "$XDG_RUNTIME_DIR/wireplumber.log"
  fi
}

display() {
  Xvfb "$DISP" -screen 0 1100x720x24 -nolisten tcp >/dev/null 2>&1 & PIDS+=($!)
  local _
  for _ in $(seq 50); do [ -S "/tmp/.X11-unix/X${DISP#:}" ] && break; sleep 0.2; done
}

# lit <mkv>: the input options "-ss A -to B" that leave out the frames of one solid colour a
# recording starts with before the window paints and ends with after it closes: black, or the
# webview's blank page before it draws (#F7F5F4, then #0B0C13). A frame is solid when its luma
# spans at most 2 levels (signalstats YMAX - YMIN). The cut keeps the first frame that is not solid
# through the last one, whole. Prints nothing when no frame at either end is solid, when every frame
# is, or when less than a second would be left, so a dark recording keeps every frame.
lit() {
  ffmpeg -nostdin -i "$1" -vf "signalstats,metadata=mode=print:file=-" -an -f null - 2>/dev/null |
    awk '
      /^frame:/ { n++; for (i = 1; i <= NF; i++) if ($i ~ /^pts_time:/) t[n] = substr($i, 10) }
      /signalstats\.YMIN=/ { lo[n] = substr($0, index($0, "=") + 1) }
      /signalstats\.YMAX=/ { hi[n] = substr($0, index($0, "=") + 1) }
      END {
        if (n < 2) exit
        step = (t[n] - t[1]) / (n - 1)
        for (i = 1; i <= n; i++) if (hi[i] - lo[i] > 2) { if (!first) first = i; last = i }
        if (!first || (first == 1 && last == n)) exit
        from = t[first]; to = t[last] + step
        if (to - from >= 1) printf "-ss %s -to %.3f\n", from, to
      }'
}

# gif <mkv> <out> [fps...]: two-pass palette GIF in real time at the recording's full size, at each
# frame rate in turn (default 8 6 4 3 2) until it fits GIF_MAX, without the solid frames at either
# end (lit). It never shrinks the picture, so proof-scan.sh reads text at the size its canary
# proves. On failure it leaves no GIF behind. Several run at once, each with a palette of its own.
# It tries the lowest rate first and stops there when that is over GIF_MAX by half: most whole-journey
# recordings are, and the five encodes each of them got took most of the gallery's 13 to 18 minutes.
# The margin is for a pulsing picture, whose GIF can be up to an eighth bigger at a lower rate.
gif() {
  local src=$1 dst=$2 fps pal cut probe=1
  pal=$OUT/palette-$(basename "$dst" .gif).png
  shift 2; [ $# -gt 0 ] || set -- 8 6 4 3 2
  cut=$(lit "$src")
  for fps in "${!#}" "$@"; do
    # $cut is unquoted on purpose: it is zero or four words.
    if ! { ffmpeg -nostdin -loglevel error $cut -i "$src" -vf "fps=$fps,palettegen=stats_mode=diff" -y "$pal" &&
      ffmpeg -nostdin -loglevel error $cut -i "$src" -i "$pal" \
        -lavfi "fps=$fps[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle" -y "$dst"; }; then
      break
    fi
    # The first encode, at the last rate, only asks whether the others are worth it.
    if [ "$probe" = 1 ]; then
      probe=0
      [ "$(stat -c %s "$dst")" -le $((GIF_MAX * 3 / 2)) ] || break
      continue
    fi
    [ "$(stat -c %s "$dst")" -le "$GIF_MAX" ] && { rm -f "$pal"; return 0; }
  done
  rm -f "$dst" "$pal"; return 1
}

# A journey's files: id, tone Hz, the WAV that recorded it, its room screenshot, what it shows. D is
# about the song, not the sound: mpv plays at volume 0, so it has no tone (0) and no WAV (-). E and F
# run two `mosh` peers and no app, so their proof is their checks and charts: no screenshot (-) and no
# recording. G plays a beat, not a tone: its chart and its room screenshot are in SHOTS, its close-up
# GIF in CLIPS. H, K, L, M, N, P, R, S and U run the app and are recorded, but their moments are their
# SHOTS, so they have no room screenshot (-) either. M's WAV is the app's recording cut at the
# hand-over.
JOURNEYS=(
  "A 523 a-join.wav a-room app hosts and shares a 523 Hz tone, mosh join records it"
  "B 440 b-app.wav b-room mosh hosts a 440 Hz tone, the app joins and records it"
  "C 660 c-join.wav c-queue app queues a 660 Hz file in Queue mode, mosh join records the stage"
  "D 0 - d-song1 app shares mpv with Show what's playing on, its songs reach the stage and mosh join, which loves them, the app favorites one, both aliens dance for it, and a beat lights the backdrop's glow"
  "E 0 - - mosh shares a tone app while its own volume goes 1.0, 0.5, 0.1, muted and back, mosh join records it"
  "F 0 - - mosh shares mpv and lets the room press, mosh join presses Next and mpv moves to its second track"
  "G 0 - - mosh hosts a beat from its queue, the app joins and its stage bars follow it"
  "H 0 - - in Open mode the app moves its own queued songs by keyboard and by drag, then puts mosh join's queue of two tones on stage and takes the free stage from the spotlight toast"
  "I 0 - i-room app hosts two mosh guests, and every alien wants to talk: the floor shows a quip, one answer, words and reactions"
  "J 0 - j-keys app shares mpv and offers its keys on the stage bar, presses Next on it, and mosh join presses Previous once the app lets the room"
  "K 0 - - the app shows what macOS shows: it closes the Discord reminder by click and by keyboard, turns it on again in Settings, and a closed reminder stays closed in the next room and after a restart"
  "L 0 - - a guest shares mpv with Show what's playing on, the app and mosh join show how far its song has played, as far as mpv says"
  "M 330 m-heard.wav - the app hands the room to a mosh peer from its host menu and stays in it as a guest, and the 330 Hz it hears after the hand-over is the peer's tone"
  "N 0 - - the app picks Party hat as its on-stage mark and sees it at three sizes, draws a mosh guest's moon while its share is on stage and on the turn line, holds it still under reduced motion, and draws the ring on a 0.4.0 guest"
  "O 0 - o-feeling the app's temperament from Settings and the status bar, a guest's words in a feeling, the bubble tint, reduced motion, and a 0.4.0 guest that sees plain words"
  "P 0 - - in Elected mode mosh join's queue of two tones wins the vote, plays, then the stage falls to the app's share, the next most voted"
  "Q 0 - q-room the app hosts in a look with parts 0.4.0 lacks, and a mosh join built from v0.4.0 joins and sees the app's nearest 0.4.0 alien"
  "R 0 - - the app hosts a Multi room, bo and cy take a seat each, the host sets bo's seat to 25% for everyone, Your level at 50% changes only what the app hears, cy's seat leaves, dee's queue and the app's queue join with a heart and bars on each seat, and Everyone here badges the stage"
  "S 0 - - the app builds a custom sequence, the round plays it with a skip and a pass, a member joins and leaves, and the round bar and the rows follow the songs"
  "T 0 - t-swarm the app picks its saucer, then 16 different saucers swarm over the room to a beat, with a guest's headbang, the mosh pit, a showpiece, reduced motion, the room as 0.4.1-dev.124 draws it and a 0.4.0 guest"
  "U 0 - u-room the app makes a saucer on the maker's Saucer tab, keeps a part on Randomize, saves the look and wears it back, and a guest sees it fly"
)

# Screenshots beyond a journey's lobby and room: id, file, what it shows.
SHOTS=(
  "A a-updates-off Settings, About: Updates: Get dev builds (from main) off, the stable channel"
  "A a-updates-on Settings, About: Updates: Get dev builds (from main) on, with how to go back to stable"
  "A a-maker the alien maker in Settings, Profile, opened from the lobby's alien: a head tile picked"
  "A a-picker the skin's hue and tone sliders, with Orchid picked from the classics"
  "A a-saved a saved look renamed with HTML tags in its name, which show as plain text"
  "A a-worn the saved look worn again after eight Randomize presses"
  "A a-friend the app's alien beside the guest's, each as the member list draws its look"
  "A a-looks-tab the temperament sheet's Looks tab in the room, wearing saved look 2"
  "A a-aliens eight aliens from Randomize, side by side"
  "Q q-maker the maker beside the alien a friend on 0.4.0 sees: the nearest one 0.4.0 can draw"
  "A a-open the room in Open mode, the app's tone on stage"
  "A a-open-2col the same at 860 px"
  "A a-open-2col-audio 860 px, with Your audio open from the top bar"
  "A a-open-1col the same at 640 px, top of the page"
  "A a-open-1col-audio 640 px, with Your audio open from the top bar"
  "A a-open-1col-room 640 px, scrolled to Ready to play"
  "A a-settings-narrow Settings at 640 px: the categories as a row of tabs across the top"
  "A a-elected-other Elected, the guest on stage, and its queue with a vote button"
  "A a-elected-me Elected, the app's own share on stage"
  "A a-queue-other Queue, the guest's queued track on stage"
  "B b-rule a guest's mode chip, opened: the room's rule in one sentence, and that only the host can change the mode, in a room whose host locked it"
  "B b-visual the stage card of a new install while mosh host plays 440 Hz: Halo + Ribbons, the default look"
  "B b-bars the stage card while mosh host plays 440 Hz: the bars stand at the tone's band, not a canned animation"
  "C c-move the queue dropdown after the host moved the guest's song above its own next one, with the grip on every song but the one that plays, and the refusal of a move of that song"
  "C c-progress the stage card at rest: the line above the stage bar shows how far the queued track has played, and the time left"
  "C c-laser the Loop press: the app's alien fires its laser at the loop button, and the soot it leaves fades"
  "C c-seat Multi: bo takes its seat again, and bo's laser hits that seat, not the whole stage"
  "C c-favorites Favorites open: the app's alien works on top of it, and bo, a friend, sees ada at work in Favorites"
  "C c-host Make host now: the app's laser hits bo in Everyone here, before the room moves to bo"
  "C c-repeat stage bar looping the track on stage"
  "C c-again queue entry set to play 3 times, after the looping track on stage"
  "C c-scrub the line opened by the keyboard on its slider, the pointer at 61%: the bubble names 0:24, and the time left counts from there"
  "C c-effects stage card with Nightcore on and the effects panel open"
  "C c-fx-tip the effects chip's tip, opened by a click: the preset, Nightcore, and a row per effect"
  "C c-effects-pitch stage card with the pitch apart from the speed: 125%, +2 semitones"
  "C c-effects-queue queued entry with Slowed + reverb and its effects panel"
  "C c-fallback Queue mode with the queue empty: a live share holds the stage, and the card says until when"
  "C c-queue-back a queued song takes the stage back from the share, whose row reads Next"
  "C c-waiting Queue mode: two songs queued, so the app's live share no longer plays next and waits in the dashed card at the end of Ready to play"
  "C c-menu the open mode chip, the modes in two groups: One at a time, and Everyone at once"
  "C c-youtube the queue bar offering Enable YouTube links while its link box is in use, before any download"
  "C c-youtube-on YouTube links on, installed from a local stand-in for the GitHub releases"
  "C c-search words typed in the link box: three YouTube results with title, channel and length, two with a thumbnail, the first marked by the arrow key, the third live"
  "C c-paste words pasted in the link box: three pauses later no search ran, and the button reads Search"
  "C c-youtube-settings Settings, Library: YouTube links, showing the installed yt-dlp and Deno"
  "C c-stage-keep the stage card after Keep in its stage bar: the bookmark is filled, the song on stage is in the library"
  "C c-keep the queue after Keep in the stage bar: the song's row says Kept too"
  "C c-library-setting Settings, Library: Downloads: Save every download, off by default, turned on, and the limit"
  "C c-library the Library panel with a saved download and a local file, their sizes and the total"
  "C c-library-again the queue after Queue in the Library panel and a second paste of the saved link, with no download"
  "D d-share the share sheet with mpv picked, and the hint to keep the player at full"
  "D d-saved The heart's toast: Night Drive saved to your favorites, with the cover it kept"
  "D d-loved the toast the app, the song's owner, shows when mosh join loves Night Drive"
  "D d-fans-still with reduced motion, both aliens keep still and a heart badge says they love Night Drive"
  "D d-song2 the room after mpv moved to its second track: the second cover's accent and the ground of its colors behind the room"
  "D d-paused the second track paused in mpv: the stage card and the share row keep it, dimmed and marked Paused"
  "D d-favorites The favorites manager, opened from the stage card, with the favorited song and its 64 px cover"
  "D d-search The manager's search for drive: Drive is marked in both songs, after the emoji in Moon 🌙 Drive too"
  "D d-appearance Settings, Appearance: Album art is the accent a new install picks, and the window takes the cover's color"
  "D d-library The Library panel after its heart saved Second Wind: the heart is full, and a toast says so"
  "D d-removed The same heart pressed again: Second Wind left your favorites, and a toast says so"
  "D d-hint Your audio the first time the hand-off pauses mpv, for the app's own queued track: the note that explains it"
  "E e-levels level a friend hears (purple) and the app's own output (grey), in dBFS, at each app volume"
  "E e-heard spectrogram, 0 to 2 kHz, of what the friend heard: one step per tone, the gap is the mute, a thin line marks each change"
  "F f-timeline mpv's track and play state as mosh join presses Next, Previous and Play/Pause twice, each with its delay from press to player"
  "G g-room the room while mosh host plays the beat from its queue"
  "G g-late the app as a late guest: the line mid-song, where the host's queue has reached, with no slider"
  "G g-quiet the beat hushed: an alien says Quiet in a bubble over its saucer"
  "G g-loud the beat back at full volume: a second alien says Loud"
  "G g-chart each bar's height against its band of the input the app recorded, with Pearson r"
  "H h-move the app's own fold of three songs, the third picked up by its grip and moved to the top with the arrow keys: the list shows the new order, outlined, before the song is put down"
  "H h-pick Open mode: the guest's queue row has a stage button, Put guest's queue on stage, which the app presses next"
  "H h-turn the app put the guest's queue on stage and the guest's app started it: its track on the guest's card, and the app's queue panel lists only its own tracks"
  "H h-pucks Ready to play folded to a strip of pucks: a cover, an alien, a name, the mark and the one button each"
  "H h-focus the row a puck sent the focus to, once its 1.4 s mark has ended: the focus ring still shows a keyboard user where they are"
  "H h-spotlight the guest's queue ran out: the stage stays free although the app's share is live, and the spotlight toast offers to take it"
  "H h-crew Everyone here once the guest's queue ran out: each member's line, the guest Not sharing, and a note that it has nothing to play, so no row"
  "H h-claimed Take the stage put the app's share on stage, and the toast is gone"
  "H h-stages who held the stage and what the guest heard over time, with the measured gap between the guest's tracks and how long the stage stayed free"
  "H h-heard spectrogram, 0 to 2 kHz, of what the guest heard: its own 440 and 660 Hz tracks, the free stage, then the app's 523 Hz"
  "I i-settings the temperament sheet over Settings, Profile: Chatty at Lively, how often your alien talks on its own"
  "I i-reply another alien answers the quip once it has gone, in a dashed bubble"
  "I i-words words typed in the say box, over the app's alien"
  "I i-picker the reaction picker, reached by keyboard: End, then Left, is the tractor beam"
  "I i-beam the tractor beam shining from the app's saucer"
  "I i-timeline every song change and every bubble and reaction the room showed, over time, with the measured count"
  "J j-pressed the stage bar right after the app pressed Next on mpv, its key showing the tick"
  "J j-song2 the stage bar on mpv's second track, now offering Previous, Play/Pause and Next"
  "J j-settings Settings, Rooms, with Let the room control my player turned on, after the host refused the guest's Next"
  "J j-back the stage back on mpv's first track after the guest's Previous"
  "K k-reminder a room on macOS: the Discord reminder is a hazard icon in the top bar, directly left of the audio bar"
  "K k-toast the pointer on the icon: the toast under it holds the reminder's words and its close button"
  "K k-closed the same room after a click on close: the icon is gone"
  "K k-settings Settings, Discord: Show the Discord screen share reminder in rooms, unticked by the close"
  "L l-friend the stage card while a guest's mpv share plays: the line shows how far the song has played and the time left, with no slider"
  "M m-latency Everyone here while the app hosts: each guest's latency to the host, the guest green with 3 bars, bo (held 250 ms) yellow with 2, cy (held 600 ms) red with 1, bo and cy with their ms counters"
  "M m-bars the same list at twice the size: the three levels side by side"
  "M m-row the next host's row, the narrowest, at three times the size: the whole name, the green bars and the On stage and Next host chips; the counter gives way and stays in the title"
  "M m-menu the guest's host menu in Everyone here: Make host now alone, since the guest is the next host already"
  "M m-confirm Make host now's confirm: what the guest gets, what stops, and that the app stays in the room"
  "M m-after the app as a guest after the hand-over: Everyone here names the guest as host and the app Next host, no Copy invite link, the mode chip still picks the mode, and the toast says so"
  "N n-picker Settings, Profile: When you're on stage, 15 marks in four groups on your own alien, Party hat picked"
  "N n-seen Settings, Profile: above the cards, Party hat at the three sizes friends see it, Ready to play, the turn line and the owner line, and on your saucer in the sky"
  "N n-room the guest's tone on stage, every popover closed: its alien wears its Little moon in Ready to play and on the stage card's owner line"
  "N n-crew the same with Everyone here open: the guest's card wears the moon too, the app's own alien nothing (sky and bubbles hidden for the shot)"
  "N n-turn round robin, the guest's turn on stage: the turn line's Now pill wears its Little moon too (sky and bubbles hidden for the shot)"
  "N n-turn-line the turn line close up: the Now pill's alien wears the guest's Little moon, the Next pill's alien none (sky and bubbles hidden for the shot)"
  "N n-still the same with Motion set to Reduced: the moon holds its still pose on the row, the turn line and the owner line (sky and bubbles hidden for the shot)"
  "N n-old a 0.4.0 guest on stage: it stays in the room and wears the Spotlight ring (sky and bubbles hidden for the shot)"
  "O o-settings Settings, Profile: your alien's temperament, with Tweak temperament"
  "O o-sheet the temperament sheet over Settings after the Hype preset"
  "O o-tint the sheet's bubble tint: Glow in pink, with a specimen bubble for each feeling"
  "O o-everyone the sheet's Everyone tab: each member's title and five traits"
  "O o-mine the app's words, excited as the say box guessed, inside its pink glow"
  "O o-still with reduced motion, a confused bubble holds its still look"
  "P p-tie Elected: Ready to play's rows line up, the app's share and the guest's share and queue; one vote each for the guest's queue and the app's share, which keeps the stage, so the queue is Next and one more vote takes it; each row shows its voters' aliens and its share of the votes"
  "P p-won the app voted for the guest's queue: two votes, so it took the stage and the guest's app plays it"
  "P p-fell the queue ran out: the stage fell to the app's share, the next most voted, and the empty queue's row is gone"
  "P p-stages who held the stage and what the guest heard over time: ada's share, the guest's queue, then ada's share at once"
  "R r-mode the mode chip with Multi picked, and the empty Multi stage card"
  "R r-seats two seats on stage, bo's 440 Hz and cy's 660 Hz, each seat level at 100%"
  "R r-level bo's seat at 25% and Set by ada, the host's slider: everyone but bo hears 440 Hz 12 dB lower"
  "R r-yours Your level at 50% in the app, and the seat levels as they were: only the app hears 6 dB less"
  "R r-guest-level cy's seat at 40% and Set by bo: bo, a guest, set the level of cy's seat"
  "R r-chart each recording's two tone levels over time in dBFS, with the host's two steps marked"
  "R r-three three seats, bo's 440 Hz, dee's Low tide and the app's High wire: each seat's own bars, and a heart on each seat with a song, dee's pressed"
  "R r-badges Everyone here: the eq badge on ada, bo and dee, on stage, and none on cy, whose seat left"
  "S s-sequence the sequencer before Save: ada's block moved with the keyboard and bo's raised, the letters A A BBB C and 6 of 64 slots, Custom"
  "S s-ready after Save: the chip reads the saved sequence, the status line says it plays from the next round, and round 1 plays on in order"
  "S s-marks round 2: a song that ended, Skip on one and Pass on another, in the round bar, with each member's Turn on its row"
  "S s-join dee joined mid-round: a block at the end of the round, and a Turn mark on its row"
  "S s-leave dee left before its block: its slot is grey with the eject mark, its row is gone, cy's turn plays on, and cy's share waits After their queue"
  "S s-reset cy left mid-song, emptying the saved sequence of cy alone as the round rolled: the chip reads ABAB, and the host's toast says why"
  "S s-share bo's queue is empty, so its share plays its turn: the stage card says a share with no song counts one every 4 min"
  "S s-away bo's connection dropped: its row says Away, and the stage card says the first member in the sequence to share or queue starts a turn"
  "T t-maker Settings, Profile, the Saucer tab: a ringed hull, the cherry paint and the rainbow lights picked"
  "T t-room-16 sixteen different saucers over the room in the wave, each with its name tag: every hull, dome, rim, light style, trail, pattern and decal worn at least once"
  "T t-marked dj, on stage, wears its party hat on its rider in a jelly saucer with the cage dome, spikes, a pattern, a decal and a bolts trail, enlarged"
  "T t-old-view the same room as 0.4.1-dev.124 draws it, from bytes 1 to 5: no trails, and only the four hulls of the first saucers"
  "T t-react rex, the 16th member, pops a headbang: its alien bangs its head in its saucer, horns up"
  "T t-mosh the swarm forced to the mosh pit: saucers rush each other with speed lines and bounce off"
  "T t-move dj, on stage in its party hat, plays Cow Lift: its saucer beams up a cow, and the hat, a head mark, stays on"
  "T t-still Motion set to Reduced: all 16 saucers parked apart, still, each alien in its dome and each trail with its saucer"
  "T t-still-focus Motion set to Reduced: a test button focused under a parked saucer's name tag, clear of its middle, and the saucer dims to 0.12"
  "T t-seat-flight dj's alien pinned in flight, its hull tilted: a magenta dot at the alien's centre, a green square around its seat"
  "T t-seat-out dj's rider put out as at work in a menu: the dome is empty, and neither its alien nor the party hat shows"
  "T t-seat-move dj's alien pinned during Cow Lift: a magenta dot at the alien's centre, a green square around its seat"
  "T t-seat-rest dj's alien pinned with its saucer parked: a magenta dot at the alien's centre, a green square around its seat"
  "U u-saucer-tab Settings, Profile, the maker's Saucer tab: the saucer in the preview and in the sky, the saved looks and the hull's tiles"
  "U u-parts the wall of parts: the tiles and colors of the hull, dome, rim, lights, trail, pattern and decal, each part's panel side by side"
  "U u-marked dj, on stage, wears its moon on its rider in the same kind of saucer, enlarged"
  "U u-saved-look saved look 1 worn, named with 13 emoji: its saucer, a teacup with a comet trail, in the maker's preview"
)

# Close-up recordings past a journey's whole recording: id, file, frame rates to try, what it shows.
CLIPS=(
  "P p-win 10,8,6,4 bo's vote pops +1 on the app's share and drops its alien in; then the app's vote ties it no more: +1 on the guest's queue, its row flashes, its cover flies to the stage card and the card pulses"
  "C c-laser 10,8,6 the Loop press: the laser traces from the app's alien to the loop button, then the soot cools and fades"
  "C c-seat 10,8,6 Multi: bo takes its seat again, and its laser traces to that seat"
  "C c-host 10,8,6 Make host now: the app's laser traces to bo in Everyone here, then bo hosts"
  "C c-scrub 20,15,10 the stage card as the pointer aims across the line, the bubble naming the time under it, then a click seeks back to 30%"
  "D d-dance 8,6,4,3,2 the app hearts Night Drive: its alien cheers, then dances, beside the guest's, which loves it too"
  "D d-theme 10,8,6,4,3 the window as mpv moves to its second track: the accent and the drifting ground fade from one cover's colors to the other's"
  "D d-glow-on 20,15,12,10 the window on a beat with Background reacts to the music at A little: a glow of the cover's color rises behind the stage with the bass"
  "D d-glow-off 20,15,12,10 the same beat with the setting at No: the ground only drifts"
  "G g-bars 20,15,10 the stage card while the beat plays: each bar rises with its band and falls in the rests"
  "G g-mirror 20,15,10 the Mirror style: each bar grows from the middle with its band"
  "G g-peaks 20,15,10 the Peaks style: a cap rides above each bar and falls slowly"
  "G g-wave 20,15,10 the Wave style: a smooth curve through the seven bands"
  "G g-halo-ribbons 20,15,10 Halo + Ribbons, the default look: ribbons flow across the card and a ring around the cover swells with the spectrum"
  "G g-ribbons 20,15,10 Ribbons: four ribbons flow out from behind the cover, the thick low one with the bass and the thin fast one with the treble"
  "G g-halo 20,15,10 Halo: a ring hugs the cover and bulges with the spectrum, and the cover bumps on each beat"
  "G g-moons 20,15,10 Moons: a moon for each band circles the cover, the louder the band the bigger and faster, passing behind and in front of it"
  "G g-sparks 20,15,10 Sparks: each beat throws sparks off the cover, and embers rise with the volume"
  "G g-aurora 20,15,10 Aurora: three soft fields of the cover's colors light the card from behind"
  "G g-river 20,15,10 River: the last six seconds of the song flow right from the cover, with a line on each beat"
  "R r-leave 15,10,6 the host takes cy off the stage: its tile shrinks and fades out, and bo's takes the card"
  "R r-bars 15,10,6 three seats play: each seat's bars move with its own song"
  "T t-dance 8,6,4,3,2 15 saucers over the room while the beat plays: the guests' aliens dance in their saucers"
  "T t-react 8,6,4,3,2 rex joins as the 16th member and pops a headbang"
  "T t-mosh 8,6,4,3,2 the mosh pit: saucers rush each other and crash"
)

# add <file> <caption>: list a gallery file in the journey's `files`, if it was made.
add() { [ -s "$P/$1" ] && files=$(jq -c --arg f "$1" --arg c "$2" '. + [[$f, $c]]' <<<"$files"); }
# num <key>: a number from tone.py's line, such as freq=523.00.
num() { sed -nE "s/.*(^| )$1=([0-9.]+).*/\2/p" <<<"$tone"; }

. "$HERE/journeys.sh"
# folders: adds each folder journey (journeys/README.md) to JOURNEYS, SHOTS and CLIPS, in the formats above.
folders() {
  local name what hz wav kind a b c
  while IFS= read -r name; do
    what= hz=0 wav=-
    while IFS=$'\t' read -r kind a b c; do
      case $kind in
        what) what=$a ;;
        tone) hz=$a wav=$b ;;
        shot) SHOTS+=("$name $a $b") ;;
        clip) CLIPS+=("$name $a $b $c") ;;
      esac
    done < <(gallery_lines "$name" 2>/dev/null)
    [ -z "$what" ] || JOURNEYS+=("$name $hz $wav - $what")
  done < <(journey_names 2>/dev/null)
}
folders

gallery() {
  rm -r -f -- "$P"; mkdir -p "$P"
  local line id hz wav room what j f pass files tone sid shot cap fps
  touch "$OUT/report.txt"
  : >"$P/journeys.ndjson"
  # Every GIF first, one encode per CPU. One after another, they took 13 to 18 of the job's 60 minutes.
  # In a subshell, so that it waits for its own encodes and not for PipeWire or the X server.
  (
    cpus=$(nproc 2>/dev/null); [[ $cpus =~ ^[1-9][0-9]*$ ]] || cpus=1
    for line in "${JOURNEYS[@]}"; do
      read -r id _ <<<"$line"
      j=${id,,}
      # Each clip of the journey, then the recording of the whole journey at the default frame rates.
      for f in "${CLIPS[@]}" "$id $j"; do
        read -r sid shot fps _ <<<"$f"
        [ "$sid" = "$id" ] && [ -s "$OUT/$shot.mkv" ] || continue
        while [ "$(jobs -rp | wc -l)" -ge "$cpus" ]; do wait -n; done
        # shellcheck disable=SC2086 # the frame rates split on commas
        gif "$OUT/$shot.mkv" "$P/$shot.gif" ${fps//,/ } &
      done
    done
    wait
  )
  for line in "${JOURNEYS[@]}"; do
    read -r id hz wav room what <<<"$line"
    j=${id,,}; files='[]'
    # -strip drops PNG text chunks, which could carry a path.
    for f in "$j-lobby" "$room"; do [ -s "$OUT/$f.png" ] && convert "$OUT/$f.png" -strip "$P/$f.png"; done
    add "$j-lobby.png" "lobby as the app opens"
    case $j in
      i) add "$room.png" "room as the first song change brings a quip" ;;
      j) add "$room.png" "the stage bar offering the keys mpv has on its first track, the room's control still off" ;;
      o) add "$room.png" "a guest's words in the feeling it picked: bo's confused bubble" ;;
      q) add "$room.png" "room with the app's alien and the default alien of a guest on 0.4.0" ;;
      *) if [ "$hz" = 0 ]; then add "$room.png" "room showing the first song, its heart full"; else add "$room.png" "room while the tone plays"; fi ;;
    esac
    for f in "${SHOTS[@]}"; do
      read -r sid shot cap <<<"$f"
      [ "$sid" = "$id" ] || continue
      [ -s "$OUT/$shot.png" ] && convert "$OUT/$shot.png" -strip "$P/$shot.png"
      add "$shot.png" "$cap"
    done
    # The effects charts, captioned with what effects_proof.py measured.
    if [ "$id" = C ] && [ -s "$OUT/fx/charts.tsv" ]; then
      while IFS=$'\t' read -r shot cap; do
        [ -s "$OUT/$shot" ] && convert "$OUT/$shot" -strip "$P/$shot" && add "$shot" "$cap"
      done <"$OUT/fx/charts.tsv"
    fi
    for f in "${CLIPS[@]}"; do
      read -r sid shot fps cap <<<"$f"
      [ "$sid" = "$id" ] || continue
      add "$shot.gif" "$cap"
    done
    add "$j.gif" "recording of the whole journey"
    tone=
    if [ -s "$OUT/$wav" ]; then
      tone=$(python3 "$HERE/tone.py" "$OUT/$wav" "$hz" 2>&1 | tail -n1)
      sox "$OUT/$wav" -n remix 1 rate 4k spectrogram -x 900 -y 257 -t "$id: $what" -c "$tone" -o "$P/$j-spec.png" &&
        convert "$P/$j-spec.png" -strip "$P/$j-spec.png"
      ffmpeg -nostdin -loglevel error -i "$OUT/$wav" -filter_complex "showwavespic=s=900x200:colors=0x8b5cf6" \
        -frames:v 1 -y "$P/$j-wave.png"
    fi
    add "$j-spec.png" "spectrogram, 0 to 2 kHz, of the recorded tone"
    add "$j-wave.png" "waveform of the recorded tone"
    # A journey passes when it ran and none of its checks failed.
    pass=false
    grep -q "^--- $id:" "$OUT/report.txt" && ! grep -qE "^FAIL ($id |screenshot $j-)" "$OUT/report.txt" && pass=true
    if in_folder "$id"; then
      pass=false
      grep -qx "$id"$'\t'0 "$OUT/journeys.tsv" 2>/dev/null && pass=true
    fi
    jq -nc --arg id "$id" --arg what "$what" --argjson pass "$pass" --argjson hz "$hz" \
      --arg freq "$(num freq)" --arg rms "$(num min_rms_1s)" --arg purity "$(num purity)" --argjson files "$files" \
      '{id: $id, what: $what, pass: $pass, hz: $hz,
        freq: ($freq | tonumber? // null), rms: ($rms | tonumber? // null), purity: ($purity | tonumber? // null),
        files: $files}' >>"$P/journeys.ndjson"
  done
  # The checks without the header line, which names the checkout's path.
  tail -n +2 "$OUT/report.txt" | sed "s#$ROOT/##g" >"$P/checks.txt"
  jq -s --arg result "$(tail -n1 "$P/checks.txt")" '{v: 1, result: $result, journeys: .}' "$P/journeys.ndjson" >"$P/proof.json"
  rm -f "$P/journeys.ndjson"
}

[ "$MODE" = gallery ] && { gallery; exit 0; }
audio
display
VERIFY_CI=1 VERIFY_DISPLAY=$DISP "$HERE/verify.sh"; rc=$?
gallery
exit "$rc"
