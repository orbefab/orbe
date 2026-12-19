#!/usr/bin/env bash
# Times every Block's tests and 2 s of its session, on the machine it runs on.
#
# Usage: scripts/block-timing.sh [--runs <n>] [--out <file>] [<block> ...]
#
# For each Block, <n> times (3 by default), it times `orbe test blocks/<id>`, then opens the
# Block's scene in a session and times twenty `orbe step 100ms`, which is 2 s of the session,
# and closes it. A step of 100 ms stays inside the 30 s a live step may take even on the slowest
# Block, so every Block finishes. The open is not timed.
#
# The output is a tab-separated table, one row per Block and run: the Block, the run, whether
# its tests passed, the tests' wall seconds, the 2 s session's wall seconds and its speed in
# simulated seconds per wall second. It goes to <file>, or stdout. Before the table it prints
# the machine: the CPU model, the thread count and the kernel, as lines that start with `#`.
#
# ORBE is the orbe binary to time. When it is unset, the script builds release orbe. Timing
# on a shared machine needs it alone, so run it locally through `scripts/queue.sh --quiet`.
# .github/workflows/block-timing.yml runs it on GitHub's runner.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

runs=3
out=/dev/stdout
blocks=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --runs)
      runs=${2:?--runs needs a count}
      shift 2
      ;;
    --out)
      out=${2:?--out needs a file}
      shift 2
      ;;
    -h | --help)
      sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    -*)
      sed -n '4p' "$0" | sed 's/^# //' >&2
      exit 2
      ;;
    *)
      blocks+=("${1#blocks/}")
      shift
      ;;
  esac
done
if ((${#blocks[@]} == 0)); then
  for dir in blocks/*/; do
    blocks+=("$(basename "$dir")")
  done
fi

if [[ -z ${ORBE:-} ]]; then
  cargo build -q -p orbe --release --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  ORBE=$target/release/orbe
fi

# Bash 5's clock, in microseconds, read without a process, so it costs a run no time. GNU and
# BSD date differ on nanoseconds.
if [[ -z ${EPOCHREALTIME:-} ]]; then
  echo "block-timing: needs bash 5 or newer" >&2
  exit 2
fi
now() { echo "${EPOCHREALTIME//[!0-9]/}000"; }
secs() { awk -v n="$1" 'BEGIN { printf "%.3f", n / 1e9 }'; }

{
  cpu=$(awk -F': *' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || true)
  [[ -n $cpu ]] || cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
  echo "# cpu $cpu"
  echo "# threads $(getconf _NPROCESSORS_ONLN)"
  echo "# kernel $(uname -sr)"
  echo "# orbe $("$ORBE" --version)"
  printf 'block\trun\ttests\ttest_s\tsession_s\tsession_speed\n'
} >"$out"

session=timing-$$
trap '"$ORBE" close --session "$session" >/dev/null 2>&1 || true' EXIT
for id in "${blocks[@]}"; do
  for ((run = 1; run <= runs; run++)); do
    start=$(now)
    if "$ORBE" test "blocks/$id" >/dev/null 2>&1; then
      tests=passed
    else
      tests=failed
    fi
    test_ns=$(($(now) - start))
    "$ORBE" open --session "$session" "blocks/$id/scene.jsonc" >/dev/null
    start=$(now)
    for _ in $(seq 20); do
      "$ORBE" step 100ms --session "$session" >/dev/null
    done
    session_ns=$(($(now) - start))
    "$ORBE" close --session "$session" >/dev/null
    speed=$(awk -v n="$session_ns" 'BEGIN { printf "%.3f", 2e9 / n }')
    printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$run" "$tests" "$(secs "$test_ns")" \
      "$(secs "$session_ns")" "$speed" >>"$out"
    echo "block-timing: $id run $run tests $tests in $(secs "$test_ns") s, 2 s session in $(secs "$session_ns") s" >&2
  done
done
