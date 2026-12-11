#!/bin/sh
# Check-only stand-in for a cross C compiler: writes an empty object for `-o <path>` or
# `-Fo<path>` and succeeds. Only valid for cargo check/clippy, which never link.
out=""
prev=""
for a in "$@"; do
  [ "$prev" = "-o" ] && out="$a"
  case "$a" in -Fo*) out="${a#-Fo}" ;; esac
  prev="$a"
done
[ -n "$out" ] && : > "$out"
exit 0
