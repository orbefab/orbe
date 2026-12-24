#!/usr/bin/env bash
# Prints the ids `unlaunched` in a registry.jsonc names, one to a line: the parts and Blocks a
# default build refuses. A script that runs every Block with such a build leaves them out.
#
#   scripts/unlaunched.sh [FILE]    FILE is registry.jsonc by default, and - reads stdin
set -euo pipefail

file=${1:-registry.jsonc}
[[ $file == - || -f $file ]] || exit 0
awk '
  { sub(/^[ \t]*\/\/.*/, "") }
  /"unlaunched"[ \t]*:/ { inside = 1; sub(/.*"unlaunched"[ \t]*:/, "") }
  inside {
    end = index($0, "]")
    text = end ? substr($0, 1, end - 1) : $0
    while (match(text, /"[^"]+"/)) {
      print substr(text, RSTART + 1, RLENGTH - 2)
      text = substr(text, RSTART + RLENGTH)
    }
    if (end) exit
  }
' "$file"
