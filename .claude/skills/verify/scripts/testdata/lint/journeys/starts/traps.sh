builtin trap 'echo x' EXIT
command trap 'echo x' EXIT
true && builtin trap - EXIT
if true; then command -p trap 'echo x' 0; fi
x=$(builtin trap -p EXIT)
