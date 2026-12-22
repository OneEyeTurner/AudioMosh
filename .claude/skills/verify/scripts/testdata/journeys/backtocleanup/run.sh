run() {
  say "--- backtocleanup: a journey that sets its own EXIT trap, then sets cleanup again"
  trap 'echo "backtocleanup trap ran" >>"$REPORT"' EXIT
  trap cleanup EXIT
}
