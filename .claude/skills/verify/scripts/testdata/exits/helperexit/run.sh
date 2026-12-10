run() {
  say "--- helperexit: a journey that sets its own EXIT trap, then a helper refuses"
  trap 'echo "helperexit trap ran" >>"$REPORT"' EXIT
  safe_output speakers
}
