#!/usr/bin/env bash
# Runs the tests of the project in $PROJECT for action.yml, and exits as `orbe test` does. The
# log and the run's summary get what `orbe test` prints. Each failure and problem that has a
# line is marked on it. When the words orbe prints change, only the marks are lost.
set -uo pipefail
orbe=$RUNNER_TEMP/orbe/orbe
out=$RUNNER_TEMP/orbe-test.txt

"$orbe" test "$PROJECT" 2>&1 | tee "$out"
code=${PIPESTATUS[0]}
scenes=$(sed -nE 's/^Build (.+\.jsonc): .*/\1/p' "$out")

# mark <error|warning> <file> <line> <message>, on no line when the file is empty.
mark() {
  local text=${4//'%'/%25} at=
  [[ -z $2 ]] || at=" file=${2#./},line=$3"
  echo "::$1$at::$text"
}

file='' line='' text=''
flush() {
  [[ -z $file ]] || mark error "$file" "$line" "$text"
  file=''
}
marked=
problem='^ +problem +warning\[[^]]+\] (.*) \([^)]*\)$'
while IFS= read -r l; do
  if [[ $l =~ ^(FAIL|TIMEOUT|STOPPED).*\ ([^\ ]+\.test):([0-9]+)(\ \(.+\))?:\ (.*)$ ]]; then
    flush
    file=${BASH_REMATCH[2]} line=${BASH_REMATCH[3]} text="${BASH_REMATCH[1]}: ${BASH_REMATCH[5]}"
  elif [[ -n $file && $l =~ ^\ +actual:\ +(.*)$ ]]; then
    text+=". It was: ${BASH_REMATCH[1]}"
  elif [[ $l =~ ^\ +([^\ ]+\.jsonc):([0-9]+):[0-9]+:\ error\[(.*)$ ]]; then
    mark error "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]/]:/:}"
  fi
done <"$out"
flush

# `orbe check` knows the line of a problem in the scene. The rest have none.
while IFS= read -r scene; do
  [[ -n $scene ]] || continue
  while IFS= read -r l; do
    [[ $l =~ ^(.+\.jsonc):([0-9]+):[0-9]+:\ warning\[([^]]+)\]:\ (.*)$ ]] || continue
    grep -qF "problem      warning[${BASH_REMATCH[3]}] ${BASH_REMATCH[4]}" "$out" || continue
    mark error "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[4]}"
    marked+="${BASH_REMATCH[4]}"$'\n'
  done < <("$orbe" check "$scene" 2>&1)
done <<<"$scenes"
while IFS= read -r l; do
  [[ $l =~ $problem ]] || continue
  grep -qF "${BASH_REMATCH[1]}" <<<"$marked" || mark error '' '' "${BASH_REMATCH[1]}"
done <"$out"

{
  if ((code)); then echo "### ❌ orbe: $PROJECT"; else echo "### ✅ orbe: $PROJECT"; fi
  echo '```text'
  cat "$out"
  echo '```'
} >>"$GITHUB_STEP_SUMMARY"

# A scene with no layout has no picture, and that fails nothing.
name=$(basename "$(cd "$PROJECT" && pwd)")
first=${scenes%%$'\n'*}
if [[ -n $first ]] && "$orbe" draw "$first" --view angle --out "$RUNNER_TEMP/$name.png" >/dev/null 2>&1; then
  echo "picture=$RUNNER_TEMP/$name.png" >>"$GITHUB_OUTPUT"
fi
exit "$code"
