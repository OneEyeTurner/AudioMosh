run() {
  say "--- fine: a folder journey that does everything right"
  pipe fine-app
  { echo "E2E TICKET fixture-ticket"; echo "E2E HELLO fine"; } >"$OUT/fine-app.fifo"
  wait_for 5 has_line "$OUT/fine-app.log" HELLO
  rec_start fine
  shot fine-menu
  check "fine saw its hello" 0
}
