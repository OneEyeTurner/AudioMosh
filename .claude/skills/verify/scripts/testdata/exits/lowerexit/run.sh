run() {
  say "--- lowerexit: a journey that sets its own EXIT trap spelled exit, then a helper refuses"
  trap 'echo "lowerexit trap ran" >>"$REPORT"' exit
  safe_output speakers
}
