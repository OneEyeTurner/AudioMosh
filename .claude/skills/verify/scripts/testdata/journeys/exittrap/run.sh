run() {
  say "--- exittrap: a journey that sets its own EXIT trap"
  trap 'echo "exittrap trap ran" >>"$REPORT"' EXIT
}
