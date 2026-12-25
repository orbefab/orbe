#!/usr/bin/env bash
# Times every Block's tests and the first 2 s of its session on the machine it runs on, and
# scores the machine with a ruler, so a speed from one CPU compares with a floor from another.
#
# Usage: scripts/block-timing.sh [--runs <n>] [--out <file>] [<block> ...]
#        scripts/block-timing.sh --check [--shard <n>/<m>] [--out <file>] [<block> ...]
#        scripts/block-timing.sh --floors <table> ...
#
# A run of a Block times `orbe test blocks/<id>`, then its session. It opens the Block's scene,
# times its first 2 s, and closes it, again and again: at least 3 times and until the timed parts
# add up to 1 s, stopping at 30 times or once they add up to 20 s. The opens and closes are not
# timed. The first time plays the 2 s as twenty `orbe step 100ms`, which stay inside the 30 s a
# step may take even on the slowest Block. Once a time took under 10 s, the next ones play the
# 2 s as one `orbe step 2s`. The run's session time is its quickest time, and its speed is 2 s
# over that. A fast Block plays its 2 s in a few tens of milliseconds. The start of twenty
# commands, or one moment the machine spends elsewhere, would move that by half, so one command
# keeps the starts out, and the quickest of many times leaves the busy moments out.
#
# The ruler is orbe 0.13.0, the released binary, playing that release's nano-button-led and
# devkitc-button-led, timed the same way before the Blocks. Its score is the geometric mean of
# the two speeds. GitHub's runners have CPUs whose speeds differ by a third or more. The ruler
# moves with the CPU as the engine does, while a change to the engine leaves it as it was. The
# binary is downloaded once into .scratch/ruler/ and checked against its SHA-256 below, and the
# two Blocks with the parts they read come from the release's commit. RULER_ORBE and RULER_TREE
# name another binary and a folder that holds those Blocks, registry.jsonc and parts/.
#
# Without --check, it runs each Block <n> times, 3 by default. The output is a tab-separated
# table, one row per Block and run: the Block, the run, whether its tests passed, the tests' wall
# seconds, the session's quickest wall seconds for 2 s, and its speed in simulated seconds per
# wall second, to four significant digits. It goes to <file>, or stdout. Before the table it
# prints the machine as lines that start with `#`: the CPU model, the thread count, the kernel,
# the orbe version, and the ruler's version and score.
#
# --check holds each Block to its floor in scripts/block-speed-floors, which CI's `block speed`
# job does on GitHub's runner. It runs each Block once and scales its speed to the floors' ruler:
# the speed times the floors' ruler score over this machine's. A Block whose scaled speed is more
# than 25% below its floor runs once more, and the quickest time of both runs decides. Its table
# has one row per Block: the runs, whether its tests passed, the median test time, the quickest
# session time, the speed, the scaled speed, the floor, the result, and a note. The result is
# `ok`, `slow`, `failed`, or `no floor` for a Block with no floor yet, such as a new one. A new
# Block gets its floor from the block timing workflow's runs on main after it merges, and a
# release refuses a Block with none. It exits 1 when a Block's tests fail, its `open` or a `step`
# errors, its scaled speed stays more than 25% below its floor, or it lost its floor. It times
# every Block before it exits, and a failed row's note holds the error. It exits 2, before it
# times a Block, when a floor or a card speed is not a positive number such as 0.93, the floors'
# ruler line is missing or names another ruler, the ruler cannot be downloaded, fetched or
# played, or, with no Blocks named, a floor names no Block. FLOORS names another floors file.
# BASE_FLOORS names the floors file of the commit a change starts from, such as main's. A Block
# with a floor there and none in FLOORS lost it. --shard times every <m>th Block from the <n>th,
# so <m> machines share the Blocks, and each measures its own ruler.
#
# --floors prints a floors file from tables of runs on two days or more, such as the block timing
# workflow's. It takes the median of each Block's runs in each table and scales it to the lowest
# ruler score among the tables, which its ruler line holds. A Block's floor is the lowest of those
# scaled medians, or SPREAD of the highest when that is more. So a speed 40% lower fails on every
# CPU a table measured, as 0.6 of the highest is under 75% of 0.9 of it, and a table added from
# another CPU never lowers a floor below that. A Block's card speed is the median of the table
# with the lowest ruler score that timed it among the tables from the CPU of the lowest ruler
# score, its `# cpu` line, unscaled, the speed that runner measured. Both are written to four
# significant digits. It keeps the comment lines at the top of FLOORS but the `# From a table of`
# lines, and writes one such line for each table, with its CPU and ruler score. It exits 1,
# printing nothing, when a Block with a floor there has no speed in any table, or none in any
# table from that CPU, as its card speed would then be a faster runner's. A table with no
# `# cpu` line is a CPU of its own.
#
# TIMED_NS is the total the timed parts must reach, 1000000000 (1 s) unless set. Its own test,
# scripts/block-timing.test.sh, lowers it where a case does not depend on it.
#
# ORBE is the orbe binary to time. When it is unset, the script builds release orbe. Timing on a
# shared machine needs it alone, so run it locally through `scripts/queue.sh --quiet`.
# .github/workflows/block-timing.yml runs it on GitHub's runner, which is how the floors are set.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
# A timing run is not an install, so neither binary counts one.
export ORBE_NO_COUNT=1

# A scaled speed this share of its floor or more passes.
KEEP=0.75
# --floors raises a floor to this share of the highest scaled median among the tables.
SPREAD=0.9
# An awk function that writes a positive number to four significant digits, with no exponent.
SIG='function sig(x, d) { d = 3 - (int(log(x) / log(10) + 100) - 100); if (d < 0) d = 0; return sprintf("%." d "f", x) }'

RULER_VERSION=0.13.0
# The commit the tag v0.13.0 names, whose Blocks and parts the ruler plays.
RULER_COMMIT=190a1d6be7592c3cc2efa16f17a8b385b86af2f9
RULER_BLOCKS=(nano-button-led devkitc-button-led)
TIMED_NS=${TIMED_NS:-1000000000}
if [[ ! $TIMED_NS =~ ^[1-9][0-9]*$ ]]; then
  echo "block-timing: TIMED_NS is $TIMED_NS, not a count of nanoseconds" >&2
  exit 2
fi

usage() { sed -n '5,7p' "$0" | sed 's/^# //' >&2; }

mode='time'
runs=3
shard_n=1 shard_m=1
out=/dev/stdout
blocks=()
tables=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --runs)
      runs=${2:?--runs needs a count}
      shift 2
      ;;
    --check)
      mode=check
      shift
      ;;
    --shard)
      if [[ ! ${2:-} =~ ^([1-9][0-9]*)/([1-9][0-9]*)$ ]] || ((BASH_REMATCH[1] > BASH_REMATCH[2])); then
        echo "block-timing: --shard needs <n>/<m>, such as 1/2" >&2
        exit 2
      fi
      shard_n=${BASH_REMATCH[1]} shard_m=${BASH_REMATCH[2]}
      shift 2
      ;;
    --floors)
      mode=floors
      shift
      tables=("$@")
      break
      ;;
    --out)
      out=${2:?--out needs a file}
      shift 2
      ;;
    -h | --help)
      awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
      exit 0
      ;;
    -*)
      usage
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
picked=()
for ((i = shard_n - 1; i < ${#blocks[@]}; i += shard_m)); do
  picked+=("${blocks[i]}")
done
blocks=("${picked[@]}")

positive() { [[ $1 =~ ^[0-9]*\.?[0-9]+$ ]] && awk -v f="$1" 'BEGIN { exit !(f > 0) }'; }

floors=${FLOORS:-scripts/block-speed-floors}
declare -A floor=() had=()
floor_ruler=
if [[ $mode != time ]]; then
  # A Block's line is `<block> <floor> <card speed>`.
  while read -r id value score _; do
    [[ -z $id || $id == \#* ]] && continue
    if [[ $id == ruler ]]; then
      # --floors writes a new ruler line.
      [[ $mode != floors ]] || continue
      if [[ $value != "$RULER_VERSION" ]] || ! positive "$score"; then
        echo "block-timing: $floors has the ruler line 'ruler $value $score', and this script's ruler is orbe $RULER_VERSION. Set the floors again with --floors from timing runs, as that file's header says." >&2
        exit 2
      fi
      floor_ruler=$score
      continue
    fi
    if ! positive "$value"; then
      echo "block-timing: $floors gives $id the floor '$value', which is not a positive number such as 0.93" >&2
      exit 2
    fi
    # --floors writes each card speed again, so it reads a file from before they were kept.
    if [[ $mode == check ]] && ! positive "$score"; then
      echo "block-timing: $floors gives $id the card speed '$score', which is not a positive number such as 0.93" >&2
      exit 2
    fi
    floor[$id]=$value
  done <"$floors"
fi

if [[ $mode == floors ]]; then
  if ((${#tables[@]} == 0)); then
    usage
    exit 2
  fi
  for table in "${tables[@]}"; do
    if ! grep -q "^# ruler $RULER_VERSION " "$table"; then
      echo "block-timing: $table has no '# ruler $RULER_VERSION' line, so it cannot be scaled" >&2
      exit 2
    fi
  done
  # Each Block's line, as `<block> <floor> <card speed>`, then `ruler <score>`.
  set_floors=$(awk -F'\t' -v spread="$SPREAD" "$SIG"'
    FNR == 1 { t++; col = 0; cpu[t] = "\001" t }
    /^# cpu / { c = $0; sub(/^# cpu /, "", c); if (c != "") cpu[t] = c; next }
    /^# ruler / { split($0, w, " "); ruler[t] = w[4]; next }
    /^#/ { next }
    !col { for (i = 1; i <= NF; i++) if ($i == "session_speed") col = i; next }
    $col != "-" { k = t SUBSEP $1; n[k]++; v[k, n[k]] = $col; seen[$1] = 1 }
    END {
      ref = ruler[1] + 0
      for (i = 2; i <= t; i++) if (ruler[i] + 0 < ref) ref = ruler[i] + 0
      for (first = 1; ruler[first] + 0 != ref; first++) {}
      for (b in seen) {
        low = high = card = slowest = mine = mine_ruler = ""
        for (i = 1; i <= t; i++) {
          k = i SUBSEP b
          if (!n[k]) continue
          for (j = 1; j <= n[k]; j++) s[j] = v[k, j] + 0
          for (j = 2; j <= n[k]; j++) for (m = j; m > 1 && s[m - 1] > s[m]; m--) { x = s[m]; s[m] = s[m - 1]; s[m - 1] = x }
          mid = s[int((n[k] + 1) / 2)]
          scaled = mid * ref / ruler[i]
          if (low == "" || scaled < low) low = scaled
          if (high == "" || scaled > high) high = scaled
          if (slowest == "" || ruler[i] + 0 < slowest) { slowest = ruler[i] + 0; card = mid }
          if (cpu[i] == cpu[first] && (mine_ruler == "" || ruler[i] + 0 < mine_ruler)) { mine_ruler = ruler[i] + 0; mine = mid }
        }
        if (mine != "") card = mine
        printf "%s %s %s\n", b, sig(low < high * spread ? high * spread : low), sig(card)
        if (mine == "") printf "untimed %s\n", b
      }
      printf "ruler %.3f\n", ref
      printf "first %d\n", first
    }' "${tables[@]}")
  lost=()
  for id in "${!floor[@]}"; do
    grep -q "^$id " <<<"$set_floors" || lost+=("$id")
  done
  if ((${#lost[@]})); then
    echo "block-timing: no table has a speed for $(printf '%s\n' "${lost[@]}" | sort | paste -sd' ' -), which has a floor in $floors" >&2
    exit 1
  fi
  # A card speed is the slowest runner's own, so a Block with a floor that no table from its CPU
  # timed stops it, rather than take a faster runner's.
  slowest=${tables[$(awk '$1 == "first" { print $2 - 1 }' <<<"$set_floors")]}
  untimed=()
  while read -r _ id; do
    [[ -z ${floor[$id]+x} ]] || untimed+=("$id")
  done < <(grep '^untimed ' <<<"$set_floors" || true)
  if ((${#untimed[@]})); then
    echo "block-timing: $slowest, the table with the lowest ruler score, and every other table from its CPU have no speed for $(printf '%s\n' "${untimed[@]}" | sort | paste -sd' ' -), which has a floor in $floors. Time it again on that CPU, so its card speed is that runner's." >&2
    exit 1
  fi
  awk '/^# From a table of / { next } /^#/ { print; next } { exit }' "$floors"
  for table in "${tables[@]}"; do
    awk '/^# cpu / { sub(/^# cpu /, ""); cpu = $0 } /^# ruler / { score = $4 }
      END { printf "# From a table of %s, ruler %s.\n", cpu == "" ? "an unnamed CPU" : cpu, score }' "$table"
  done
  echo "ruler $RULER_VERSION $(awk '$1 == "ruler" { print $2 }' <<<"$set_floors")"
  grep -Ev '^(ruler|untimed|first) ' <<<"$set_floors" | sort
  exit 0
fi

if [[ $mode == check ]]; then
  if [[ -z $floor_ruler ]]; then
    echo "block-timing: $floors has no ruler line, 'ruler $RULER_VERSION <score>', to scale a speed to its floors. Set the floors with --floors from timing runs, as that file's header says." >&2
    exit 2
  fi
  if [[ -n ${BASE_FLOORS:-} ]]; then
    while read -r id _; do
      [[ -z $id || $id == \#* || $id == ruler ]] || had[$id]=1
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

# The release binary of the ruler for this machine and its SHA-256, from the release's .sha256
# files.
ruler_release() {
  case $(uname -sm) in
    "Linux x86_64") echo x86_64-unknown-linux-gnu 53712c2c0f6be0527c9c777670c35492c22aafcce275faa3b03ae8f75a8eabb7 ;;
    "Linux aarch64" | "Linux arm64") echo aarch64-unknown-linux-gnu 56f7f90879e24a36629a1aef38c5f065318d54c8120193ae272b370d666fcc80 ;;
    "Darwin arm64") echo aarch64-apple-darwin 9c8ec8663f33ba3458b97c937d57595c40a392471c9cdbf803c6746ef24c25d0 ;;
    *) return 1 ;;
  esac
}

# Sets RULER_ORBE and RULER_TREE, fetching the ruler into .scratch/ruler/ the first time.
fetch_ruler() {
  if [[ -n ${RULER_ORBE:-} || -n ${RULER_TREE:-} ]]; then
    if [[ -z ${RULER_ORBE:-} || -z ${RULER_TREE:-} ]]; then
      echo "block-timing: RULER_ORBE and RULER_TREE are set together or not at all" >&2
      exit 2
    fi
    return
  fi
  local dir=.scratch/ruler/$RULER_VERSION target sum archive url got depth=()
  if ! read -r target sum < <(ruler_release); then
    echo "block-timing: orbe $RULER_VERSION, the ruler, has no release for $(uname -sm). Set RULER_ORBE and RULER_TREE." >&2
    exit 2
  fi
  mkdir -p "$dir"
  if [[ ! -x $dir/orbe ]]; then
    archive=$dir/orbe.tar.gz
    url=https://github.com/orbefab/orbe/releases/download/v$RULER_VERSION/orbe-$RULER_VERSION-$target.tar.gz
    if ! curl -fsSL --retry 3 -o "$archive" "$url"; then
      rm -f "$archive"
      echo "block-timing: cannot download orbe $RULER_VERSION, the ruler, from $url" >&2
      exit 2
    fi
    got=$({ sha256sum "$archive" 2>/dev/null || shasum -a 256 "$archive"; } | awk '{ print $1 }')
    if [[ $got != "$sum" ]]; then
      rm -f "$archive"
      echo "block-timing: the ruler's download has the SHA-256 $got, not $sum" >&2
      exit 2
    fi
    rm -rf "$dir/new"
    mkdir "$dir/new"
    tar xzf "$archive" -C "$dir/new" orbe
    mv "$dir/new/orbe" "$dir/orbe"
    rm -rf "$archive" "$dir/new"
  fi
  if [[ ! -f $dir/tree/registry.jsonc ]]; then
    if ! git cat-file -e "$RULER_COMMIT^{commit}" 2>/dev/null; then
      [[ $(git rev-parse --is-shallow-repository) == true ]] && depth=(--depth=1)
      if ! git fetch -q --no-tags "${depth[@]}" https://github.com/orbefab/orbe.git "$RULER_COMMIT"; then
        echo "block-timing: cannot fetch $RULER_COMMIT, the commit of orbe $RULER_VERSION whose Blocks the ruler plays, from https://github.com/orbefab/orbe.git" >&2
        exit 2
      fi
    fi
    rm -rf "$dir/tree" "$dir/new"
    mkdir "$dir/new"
    git archive "$RULER_COMMIT" registry.jsonc parts "${RULER_BLOCKS[@]/#/blocks/}" | tar x -C "$dir/new"
    mv "$dir/new" "$dir/tree"
  fi
  RULER_ORBE=$dir/orbe RULER_TREE=$dir/tree
}

if [[ -z ${ORBE:-} ]]; then
  cargo build -q -p orbe --release --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  ORBE=$target/release/orbe
fi
fetch_ruler

# Bash 5's clock, in microseconds, read without a process, so it costs a run no time. GNU and
# BSD date differ on nanoseconds.
if [[ -z ${EPOCHREALTIME:-} ]]; then
  echo "block-timing: needs bash 5 or newer" >&2
  exit 2
fi
now() { echo "${EPOCHREALTIME//[!0-9]/}000"; }
secs() { awk -v n="$1" 'BEGIN { printf "%.3f", n / 1e9 }'; }
# The speed of 2 s played in this many nanoseconds.
speed_of() { awk -v n="$1" "$SIG"' BEGIN { printf "%s", sig(2e9 / n) }'; }
# The middle of an odd count of numbers, or the lower middle of an even one.
median() { printf '%s\n' "$@" | sort -g | sed -n "$((($# + 1) / 2))p"; }

session=timing-$$
said=$(mktemp)
trap '"$ORBE" close --session "$session" >/dev/null 2>&1 || true
  "${RULER_ORBE:-true}" close --session "$session-ruler" >/dev/null 2>&1 || true
  rm -f "$said"' EXIT

# The first line a failed command printed, as one table cell.
first_line() { awk 'NF { gsub(/[\t|]/, " "); print substr($0, 1, 200); exit }' "$said"; }

# play <orbe> <scene> <session>: times the scene's first 2 s, as the header says, into times and
# quick_ns, the quickest. When its `open` or a `step` fails, it sets error to the command and its
# first line, leaves all it said in $said, and leaves quick_ns empty.
play() {
  local orbe=$1 scene=$2 name=$3 start took total=0 one=0 command='' i
  times=0 quick_ns='' error=''
  while ((times < 30 && total < 20000000000)) && ((times < 3 || total < TIMED_NS)); do
    if ! "$orbe" open --session "$name" "$scene" >"$said" 2>&1; then
      command=open
      break
    fi
    # Each command writes to a file and not a pipe, so the timing costs no extra process.
    start=$(now)
    if ((one)); then
      "$orbe" step 2s --session "$name" >"$said" 2>&1 || command=step
    else
      for ((i = 0; i < 20; i++)); do
        if ! "$orbe" step 100ms --session "$name" >"$said" 2>&1; then
          command=step
          break
        fi
      done
    fi
    took=$(($(now) - start))
    "$orbe" close --session "$name" >/dev/null 2>&1 || true
    [[ -z $command ]] || break
    times=$((times + 1)) total=$((total + took))
    [[ -n $quick_ns ]] && ((quick_ns <= took)) || quick_ns=$took
    ((took >= 10000000000)) || one=1
  done
  if [[ -n $command ]]; then
    quick_ns=
    error="$command: $(first_line)"
    [[ $error != "$command: " ]] || error="$command failed and printed nothing"
  fi
}

# Times the ruler into ruler_score, or ends the script when it fails.
ruler_score=
measure_ruler() {
  local id speed logs=0
  for id in "${RULER_BLOCKS[@]}"; do
    play "$RULER_ORBE" "$RULER_TREE/blocks/$id/scene.jsonc" "$session-ruler"
    if [[ -n $error ]]; then
      echo "block-timing: the ruler, orbe $RULER_VERSION playing $id, failed at $error" >&2
      sed 's/^/  /' "$said" >&2
      exit 2
    fi
    speed=$(speed_of "$quick_ns")
    logs=$(awk -v l="$logs" -v s="$speed" 'BEGIN { printf "%.9f", l + log(s) }')
    echo "block-timing: ruler $id, quickest 2 s of $times in $(secs "$quick_ns") s, ${speed}x" >&2
  done
  ruler_score=$(awk -v l="$logs" -v n="${#RULER_BLOCKS[@]}" 'BEGIN { printf "%.3f", exp(l / n) }')
  echo "block-timing: ruler score $ruler_score" >&2
}
measure_ruler

{
  cpu=$(awk -F': *' '/^model name/ { print $2; exit }' /proc/cpuinfo 2>/dev/null || true)
  [[ -n $cpu ]] || cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
  echo "# cpu $cpu"
  echo "# threads $(getconf _NPROCESSORS_ONLN)"
  echo "# kernel $(uname -sr)"
  echo "# orbe $("$ORBE" --version)"
  echo "# ruler $RULER_VERSION $ruler_score"
  if [[ $mode == check ]]; then
    printf 'block\truns\ttests\ttest_s\tsession_s\tsession_speed\tscaled_speed\tfloor\tresult\tnote\n'
  else
    printf 'block\trun\ttests\ttest_s\tsession_s\tsession_speed\n'
  fi
} >"$out"

# Times one run of a Block into tests, test_s, times and quick_ns, or error.
time_block() {
  local id=$1 start
  start=$(now)
  if "$ORBE" test "blocks/$id" >/dev/null 2>&1; then
    tests=passed
  else
    tests=failed
  fi
  test_s=$(secs $(($(now) - start)))
  play "$ORBE" "blocks/$id/scene.jsonc" "$session"
  if [[ -n $error ]]; then
    echo "block-timing: $id failed at ${error%%:*}:" >&2
    sed 's/^/  /' "$said" >&2
    return
  fi
  echo "block-timing: $id tests $tests in $test_s s, quickest 2 s of $times in $(secs "$quick_ns") s, $(speed_of "$quick_ns")x" >&2
}

# A speed scaled to the floors' ruler.
scale() { awk -v s="$1" -v f="$floor_ruler" -v r="$ruler_score" "$SIG"' BEGIN { printf "%s", sig(s * f / r) }'; }
# Whether a scaled speed is at least KEEP of the Block's floor.
keeps() { awk -v s="$1" -v f="$2" -v k="$KEEP" 'BEGIN { exit !(s + 1e-9 >= f * k) }'; }

failed=()
under=()
unfloored=()
for id in "${blocks[@]}"; do
  if [[ $mode == time ]]; then
    for ((run = 1; run <= runs; run++)); do
      time_block "$id"
      [[ -z $error ]] || failed+=("$id run $run failed at $error")
      session_s=- speed=-
      if [[ -n $quick_ns ]]; then
        session_s=$(secs "$quick_ns") speed=$(speed_of "$quick_ns")
      fi
      printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$run" "$tests" "$test_s" "$session_s" \
        "$speed" >>"$out"
    done
    continue
  fi
  bar=${floor[$id]:--}
  time_block "$id"
  ran=1 all_tests=$tests note=$error best_ns=$quick_ns
  test_list=("$test_s")
  if [[ -z $error && $bar != - ]] && ! keeps "$(scale "$(speed_of "$best_ns")")" "$bar"; then
    time_block "$id"
    ran=2
    [[ $tests == passed ]] || all_tests=failed
    test_list+=("$test_s")
    if [[ -n $error ]]; then
      note=$error
    elif ((quick_ns < best_ns)); then
      best_ns=$quick_ns
    fi
  fi
  mid=- scaled=- mid_session=-
  if [[ -n $best_ns ]]; then
    mid=$(speed_of "$best_ns") scaled=$(scale "$mid") mid_session=$(secs "$best_ns")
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
  elif keeps "$scaled" "$bar"; then
    result=ok
  else
    result=slow
  fi
  if [[ $note == "floor removed" ]]; then
    failed+=("$id has a floor in $BASE_FLOORS and none in $floors. Put its line back.")
  elif [[ -n $note && $result == failed ]]; then
    failed+=("$id failed at $note")
  elif [[ $result == failed || $result == slow ]]; then
    failed+=("$id $result, ${scaled}x scaled and ${mid}x here against a floor of $bar")
  fi
  if [[ $mid != - ]] && awk -v s="$mid" 'BEGIN { exit !(s < 0.995) }'; then
    under+=("$id ${mid}x")
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$ran" "$all_tests" \
    "$(median "${test_list[@]}")" "$mid_session" "$mid" "$scaled" "$bar" "$result" \
    "${note:--}" >>"$out"
done

if [[ $mode == check ]]; then
  if ((${#under[@]})); then
    echo "block-timing: below real time here, $(printf '%s, ' "${under[@]}" | sed 's/, $//')" >&2
  fi
  if ((${#unfloored[@]})); then
    echo "block-timing: no floor yet for $(printf '%s, ' "${unfloored[@]}" | sed 's/, $//'). A new Block passes until its floor is set from the block timing workflow's runs on main after it merges, as scripts/block-speed-floors says, and a release refuses a Block with none." >&2
  fi
  if ((${#failed[@]})); then
    for line in "${failed[@]}"; do
      echo "block-timing: $line" >&2
    done
    echo "block-timing: ${#failed[@]} of ${#blocks[@]} Blocks failed. A Block is slow when its speed, scaled to the floors' ruler, is more than 25% below its floor." >&2
    exit 1
  fi
  echo "block-timing: all ${#blocks[@]} Blocks passed their tests, and each with a floor kept 75% of it, scaled to the floors' ruler" >&2
elif ((${#failed[@]})); then
  for line in "${failed[@]}"; do
    echo "block-timing: $line" >&2
  done
  exit 1
fi
