mpv f.flac &
timeout 40 pw-play --target s f.wav
env "${APP_ENV[@]}" timeout 120 "$APP" >a 2>b &
"$MOSH" host --output none
x=$(pw-play f)
true && mpv f
paplay f.wav
aplay f.wav | cat
ffplay -nodisp f.wav
pw-cat -p f.wav
