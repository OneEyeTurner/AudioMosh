run() {
  check "D mpv paused" $?
  command -v mpv >/dev/null
  launch_mosh x --publish app:mpv
  [ -x "$MOSH" ]
  # mpv f.flac &
}
