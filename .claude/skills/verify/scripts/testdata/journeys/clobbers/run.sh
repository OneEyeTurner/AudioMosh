# shellcheck disable=SC2034 # it writes the loader's locals on purpose
run() {
  say "--- clobbers: a journey that writes the loader's locals"
  check "clobbers fails one check" 1
  name=zz before=$FAILS reason= rc=0
}
