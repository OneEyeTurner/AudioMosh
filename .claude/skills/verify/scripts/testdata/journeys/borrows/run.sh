run() {
  say "--- borrows: a journey that uses another's names"
  shot fine-menu
  pipe fine-app
  rec_start fine
  rec_card fine-card "$OUT/fine-app.log" 1
  rec_window fine-window
  clip fine-clip 1
  crop_card fine-crop "$OUT/fine-app.log"
  crop_box fine-box "$OUT/fine-app.log" MARKED
}
