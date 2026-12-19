#!/usr/bin/env bash
# Times every Block's tests and 2 s of its session, on the machine it runs on.
#
# Usage: scripts/block-timing.sh [--runs <n>] [--out <file>] [<block> ...]
#        scripts/block-timing.sh --check [--out <file>] [<block> ...]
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
# --check holds each Block to its floor in scripts/block-speed-floors, which CI's `block speed`
# job does on GitHub's runner. It times each Block once. A Block whose session runs more than
# 25% below its floor runs twice more, and the median of its three runs decides. Its table has
# one row per Block: the runs, whether its tests passed, the median of each time, the floor, the
# result, and a note. The result is `ok`, `slow`, `failed`, or `no floor` for a Block with no
# floor yet, such as a new one. A new Block gets its floor from the block timing workflow's runs
# on main after it merges, and a release refuses a Block with none. It exits 1 when a Block's
# tests fail, its `open` or a `step` errors, its median stays more than 25% below its floor, or
# it lost its floor. It times every Block before it exits, and a failed row's note holds the
# error. It exits 2, before it times anything, when a floor is not a positive number such as
# 0.93, or, with no Blocks named, a floor names no Block. FLOORS names another floors file.
# BASE_FLOORS names the floors file of the commit a change starts from, such as main's. A Block
# with a floor there and none in FLOORS lost its floor.
#
# ORBE is the orbe binary to time. When it is unset, the script builds release orbe. Timing
# on a shared machine needs it alone, so run it locally through `scripts/queue.sh --quiet`.
# .github/workflows/block-timing.yml runs it on GitHub's runner on several days, which is how
# the floors were set.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

# A median this share of its floor or more passes.
KEEP=0.75

runs=3
check=0
out=/dev/stdout
blocks=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --runs)
      runs=${2:?--runs needs a count}
      shift 2
      ;;
    --check)
      check=1
      shift
      ;;
    --out)
      out=${2:?--out needs a file}
      shift 2
      ;;
    -h | --help)
      sed -n '2,34p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    -*)
      sed -n '4,5p' "$0" | sed 's/^# //' >&2
      exit 2
      ;;
    *)
      blocks+=("${1#blocks/}")
      shift
      ;;
  esac
done
named=${#blocks[@]}
if ((named == 0)); then
  for dir in blocks/*/; do
    blocks+=("$(basename "$dir")")
  done
fi

declare -A floor=() had=()
if ((check)); then
  floors=${FLOORS:-scripts/block-speed-floors}
  while read -r id value _; do
    [[ -z $id || $id == \#* ]] && continue
    if ! [[ $value =~ ^[0-9]*\.?[0-9]+$ ]] || ! awk -v f="$value" 'BEGIN { exit !(f > 0) }'; then
      echo "block-timing: $floors gives $id the floor '$value', which is not a positive number such as 0.93" >&2
      exit 2
    fi
    floor[$id]=$value
  done <"$floors"
  if [[ -n ${BASE_FLOORS:-} ]]; then
    while read -r id _; do
      [[ -z $id || $id == \#* ]] || had[$id]=1
    done <"$BASE_FLOORS"
  fi
  if ((named == 0)); then
    for id in "${!floor[@]}"; do
      if [[ ! -d blocks/$id ]]; then
        echo "block-timing: $floors names $id, which is not a Block" >&2
        exit 2
      fi
    done
  fi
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
# The middle of three or one number.
median() { printf '%s\n' "$@" | sort -g | sed -n "$((($# + 1) / 2))p"; }

{
  cpu=$(awk -F': *' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || true)
  [[ -n $cpu ]] || cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
  echo "# cpu $cpu"
  echo "# threads $(getconf _NPROCESSORS_ONLN)"
  echo "# kernel $(uname -sr)"
  echo "# orbe $("$ORBE" --version)"
  if ((check)); then
    printf 'block\truns\ttests\ttest_s\tsession_s\tsession_speed\tfloor\tresult\tnote\n'
  else
    printf 'block\trun\ttests\ttest_s\tsession_s\tsession_speed\n'
  fi
} >"$out"

session=timing-$$
said=$(mktemp)
trap '"$ORBE" close --session "$session" >/dev/null 2>&1 || true; rm -f "$said"' EXIT

# The first line a failed command printed, as one table cell.
first_line() { awk 'NF { gsub(/[\t|]/, " "); print substr($0, 1, 200); exit }' "$said"; }

# Times one run of a Block into tests, test_s, session_s and speed. When its `open` or a `step`
# fails, it sets error to the command and its first line, prints all it said, and leaves
# session_s and speed `-`.
time_block() {
  local id=$1 start test_ns session_ns command
  error=
  start=$(now)
  if "$ORBE" test "blocks/$id" >/dev/null 2>&1; then
    tests=passed
  else
    tests=failed
  fi
  test_ns=$(($(now) - start))
  test_s=$(secs "$test_ns")
  session_s=- speed=-
  # Each command writes to a file and not a pipe, so the timing costs no extra process.
  if "$ORBE" open --session "$session" "blocks/$id/scene.jsonc" >"$said" 2>&1; then
    start=$(now)
    for _ in $(seq 20); do
      if ! "$ORBE" step 100ms --session "$session" >"$said" 2>&1; then
        command=step
        break
      fi
    done
    session_ns=$(($(now) - start))
  else
    command=open
  fi
  "$ORBE" close --session "$session" >/dev/null 2>&1 || true
  if [[ -n ${command:-} ]]; then
    error="$command: $(first_line)"
    [[ $error != "$command: " ]] || error="$command failed and printed nothing"
    echo "block-timing: $id failed at $command:" >&2
    sed 's/^/  /' "$said" >&2
    return
  fi
  session_s=$(secs "$session_ns")
  speed=$(awk -v n="$session_ns" 'BEGIN { printf "%.3f", 2e9 / n }')
  echo "block-timing: $id tests $tests in $test_s s, 2 s session in $session_s s, ${speed}x" >&2
}

# Whether a speed is at least KEEP of the Block's floor.
keeps() { awk -v s="$1" -v f="$2" -v k="$KEEP" 'BEGIN { exit !(s + 1e-9 >= f * k) }'; }

failed=()
under=()
unfloored=()
for id in "${blocks[@]}"; do
  if ((check == 0)); then
    for ((run = 1; run <= runs; run++)); do
      time_block "$id"
      [[ -z $error ]] || failed+=("$id run $run failed at $error")
      printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$run" "$tests" "$test_s" "$session_s" \
        "$speed" >>"$out"
    done
    continue
  fi
  bar=${floor[$id]:--}
  time_block "$id"
  all_tests=$tests note=$error
  test_list=("$test_s") session_list=() speed_list=()
  if [[ -z $error ]]; then
    session_list+=("$session_s") speed_list+=("$speed")
    if [[ $bar != - ]] && ! keeps "$speed" "$bar"; then
      for _ in 2 3; do
        time_block "$id"
        [[ $tests == passed ]] || all_tests=failed
        test_list+=("$test_s")
        if [[ -n $error ]]; then
          note=$error
          break
        fi
        session_list+=("$session_s") speed_list+=("$speed")
      done
    fi
  fi
  if ((${#speed_list[@]})); then
    mid=$(median "${speed_list[@]}") mid_session=$(median "${session_list[@]}")
  else
    mid=- mid_session=-
  fi
  if [[ $all_tests != passed || -n $note ]]; then
    result=failed
  elif [[ $bar == - && -n ${had[$id]:-} ]]; then
    result=failed
    note="floor removed"
  elif [[ $bar == - ]]; then
    result="no floor"
    note="no floor yet"
    unfloored+=("$id")
  elif keeps "$mid" "$bar"; then
    result=ok
  else
    result=slow
  fi
  if [[ $note == "floor removed" ]]; then
    failed+=("$id has a floor in $BASE_FLOORS and none in $floors. Put its line back.")
  elif [[ -n $note && $result == failed ]]; then
    failed+=("$id failed at $note")
  elif [[ $result == failed || $result == slow ]]; then
    failed+=("$id $result, ${mid}x against a floor of $bar")
  fi
  if [[ $mid != - ]] && awk -v s="$mid" 'BEGIN { exit !(s < 0.995) }'; then
    under+=("$id ${mid}x")
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "${#test_list[@]}" "$all_tests" \
    "$(median "${test_list[@]}")" "$mid_session" "$mid" "$bar" "$result" "${note:--}" >>"$out"
done

if ((check)); then
  if ((${#under[@]})); then
    echo "block-timing: below real time, $(printf '%s, ' "${under[@]}" | sed 's/, $//')" >&2
  fi
  if ((${#unfloored[@]})); then
    echo "block-timing: no floor yet for $(printf '%s, ' "${unfloored[@]}" | sed 's/, $//'). A new Block passes until its floor is set from the block timing workflow's runs on main after it merges, as scripts/block-speed-floors says, and a release refuses a Block with none." >&2
  fi
  if ((${#failed[@]})); then
    for line in "${failed[@]}"; do
      echo "block-timing: $line" >&2
    done
    echo "block-timing: ${#failed[@]} of ${#blocks[@]} Blocks failed. A Block is slow when its median is more than 25% below its floor." >&2
    exit 1
  fi
  echo "block-timing: all ${#blocks[@]} Blocks passed their tests, and each with a floor kept 75% of it" >&2
elif ((${#failed[@]})); then
  for line in "${failed[@]}"; do
    echo "block-timing: $line" >&2
  done
  exit 1
fi
