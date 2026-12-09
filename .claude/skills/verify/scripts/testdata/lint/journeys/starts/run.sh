run() {
  check "D mpv paused" $?
  command -v mpv >/dev/null
  launch_mosh x --publish app:mpv
  [ -x "$MOSH" ]
  # mpv f.flac &
  loud_player "$ipc" "$OUT/starts.why"
  quiet_player "$ipc"
  mpv_ipc "$ipc" '["get_property", "volume"]'
  # mpv_ipc "$ipc" '["set_property", "volume", 100]'
}
