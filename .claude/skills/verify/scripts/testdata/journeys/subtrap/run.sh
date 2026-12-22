run() {
  say "--- subtrap: a journey that sets an EXIT trap inside a subshell"
  ( trap 'echo "subtrap trap ran" >>"$REPORT"' EXIT; true )
}
