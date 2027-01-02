run() {
  say "--- builtintrap: a journey that sets its own EXIT trap through builtin"
  builtin trap 'echo "builtintrap trap ran" >>"$REPORT"' EXIT
}
