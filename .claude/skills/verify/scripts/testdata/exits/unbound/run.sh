run() {
  say "--- unbound: a journey that sets its own EXIT trap, then reads an unbound variable"
  trap 'echo "unbound trap ran" >>"$REPORT"' EXIT
  echo "$unbound_variable_of_no_one"
}
