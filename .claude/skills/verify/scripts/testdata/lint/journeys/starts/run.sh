run() {
  check "D mpv paused" $?
  command -v mpv >/dev/null
  launch_mosh x --publish app:mpv
  [ -x "$MOSH" ]
  # mpv f.flac &
  media_sink "$JOURNEY" || return
  launch_player "$MEDIA_SINK" "$MPV_DIR/starts-ipc" "$OUT/starts-mpv.log" "$OUT/starts.flac"
  loud_player "$LAUNCHED" "$MPV_DIR/starts-ipc" "$OUT/starts.why"
  quiet_player "$LAUNCHED" "$MPV_DIR/starts-ipc"
  mpv_ipc "$MPV_DIR/starts-ipc" '["get_property", "volume"]'
  # mpv_ipc "$ipc" '["set_property", "volume", 100]'
  trap 'echo x' INT
  # builtin trap 'echo x' EXIT
}
