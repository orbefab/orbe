#!/usr/bin/env bash
# Proves scripts/block-timing.sh --check holds each Block to its floor, scaled by the ruler. A
# Block's quickest time decides, so a stall in one time is left out. The first time plays twenty
# steps and the later ones one. A miss runs once more and the quicker run decides, failed tests
# fail, an `open` or `step` that errors fails its Block and the next Block still runs, a Block
# with no floor passes as new, a Block that lost its floor fails, and a floor that names no Block
# or a card speed that is not a positive number, a missing ruler line or one for another ruler,
# or a ruler that fails, cannot be downloaded or cannot be fetched stops it. A slower machine
# passes and a slower engine fails. Speeds have four significant digits. --floors scales each
# table to the slowest ruler, raises a floor to 0.9 of the highest table, and takes the card speed
# from the slowest runner's CPU, one of whose tables must time every Block with a floor. It times a stand-in
# orbe in a small folder of two Blocks, and the same stand-in as the ruler. The script reads its time
# from a file that only the stand-in's steps move on, so a busy machine changes no result. One case
# reads the real clock. The first case times until the timed parts add up to 1 s, as a real check
# does. The others need fewer times, so TIMED_NS lowers that total to keep the test short.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
mkdir -p "$repo/scripts" "$repo/blocks/a" "$repo/blocks/b"
cp scripts/block-timing.sh "$repo/scripts/real-clock.sh"
sed "s|^now() .*|now() { cat '$work/clock'; }|" scripts/block-timing.sh >"$repo/scripts/block-timing.sh"
chmod +x "$repo/scripts/block-timing.sh"
echo 0 >"$work/clock"
version=$(sed -n 's/^RULER_VERSION=//p' scripts/block-timing.sh)
mkdir -p "$work/ruler/blocks/nano-button-led" "$work/ruler/blocks/devkitc-button-led"

fail() {
  echo "scripts/block-timing.test.sh: $*" >&2
  exit 1
}

grep -q "^now() { cat " "$repo/scripts/block-timing.sh" || fail "block-timing.sh has no now() to replace"

# The stand-in orbe. Each 100 ms of a session takes 3 ms: a step moves `clock`, in nanoseconds, on by
# that, and sleeps only where the file `sleeps` exists. `delays` holds `<block> <seconds>...`, how much longer each 100 ms of
# that Block's session takes in its first, second and later runs, a run being one `orbe test`. A
# Block with no line takes no longer, and the ruler's Blocks, which have no tests, take their
# first. `stalls` holds
# `<block> <open> <seconds>`, a time added to each step after that Block's open of that count.
# `broken` names Blocks whose tests fail. `errors` holds `<block> <command>` for each Block whose
# `open` or `step` errors. `steps` logs each step as `<block> <length>`.
cat >"$work/orbe" <<'EOF'
#!/usr/bin/env bash
state=${0%/*}
case $1 in
  --version) echo "orbe 0.0.0" ;;
  test)
    echo "${2#blocks/}" >>"$state/tested"
    ! grep -qx "${2#blocks/}" "$state/broken"
    ;;
  open)
    id=${4%/scene.jsonc}
    id=${id##*/}
    if grep -qx "$id open" "$state/errors"; then
      echo "scene.jsonc:1:1: error[scene.syntax]: a scene has no key 'bad'"
      exit 1
    fi
    echo "$id" >"$state/open"
    echo "$id" >>"$state/opened"
    ;;
  step)
    id=$(cat "$state/open")
    if grep -qx "$id step" "$state/errors"; then
      echo "error: the session stopped" >&2
      exit 1
    fi
    echo "$id $2" >>"$state/steps"
    run=$(grep -cx "$id" "$state/tested")
    opens=$(grep -cx "$id" "$state/opened")
    took=$(awk -v id="$id" -v run="$run" -v opens="$opens" -v len="$2" '
      FILENAME ~ /delays$/ && $1 == id { delay = run + 1 <= NF ? $(run + 1) : $NF; if (!run) delay = $2 }
      FILENAME ~ /stalls$/ && $1 == id && $2 == opens { stall = $3 }
      END { printf "%.4f\n", (0.003 + delay) * (len == "2s" ? 20 : 1) + stall }' "$state/delays" "$state/stalls")
    awk -v took="$took" '{ printf "%.0f\n", $1 + took * 1e9 }' "$state/clock" >"$state/clock.new"
    mv "$state/clock.new" "$state/clock"
    [[ ! -e $state/sleeps ]] || sleep "$took"
    ;;
  close) rm -f "$state/open" ;;
esac
EOF
chmod +x "$work/orbe"

# timing <floors> <delays> <broken> [<errors>] [<base floors>] [<stalls>]: runs the check, prints
# its exit code, and keeps its table in $work/table. With <base floors> it sets BASE_FLOORS.
timing() {
  printf '%b' "$1" >"$work/floors"
  printf '%b' "$2" >"$work/delays"
  printf '%b' "$3" >"$work/broken"
  printf '%b' "${4:-}" >"$work/errors"
  printf '%b' "${5:-}" >"$work/base"
  printf '%b' "${6:-}" >"$work/stalls"
  : >"$work/opened"
  : >"$work/tested"
  : >"$work/steps"
  local code=0
  ORBE=$work/orbe RULER_ORBE=$work/orbe RULER_TREE=$work/ruler FLOORS=$work/floors \
    BASE_FLOORS=${5:+$work/base} "$repo/scripts/block-timing.sh" --check --out "$work/table" \
    2>"$work/log" || code=$?
  echo "$code"
}

# row <block>: the Block's runs, tests and result. note <block>: its note. cell <block> <n>: its
# nth column.
row() { awk -F'\t' -v id="$1" '$1 == id { print $2, $3, $9 }' "$work/table"; }
note() { awk -F'\t' -v id="$1" '$1 == id { print $10 }' "$work/table"; }
cell() { awk -F'\t' -v id="$1" -v n="$2" '$1 == id { print $n }' "$work/table"; }

# With no delay a Block plays at about the ruler's speed, so its scaled speed is near the floors'
# ruler of 100, far above a floor of 50. A Block whose 100 ms take 30 ms longer takes 11 times as
# long as the ruler, so its scaled speed is below the bar.
floors="# floors\nruler $version 100\na 50 50\nb 50 50\n"

unset TIMED_NS
[[ $(timing "$floors" '' '') == 0 ]] || fail "two fast Blocks failed: $(cat "$work/log")"
# Two shards share the Blocks, each once.
for shard in 1/2 2/2; do
  : >"$work/tested"
  ORBE=$work/orbe RULER_ORBE=$work/orbe RULER_TREE=$work/ruler FLOORS=$work/floors TIMED_NS=1 \
    "$repo/scripts/block-timing.sh" --check --shard "$shard" --out "$work/shard" 2>"$work/log" ||
    fail "shard $shard failed: $(cat "$work/log")"
  [[ $shard == 1/2 && $(cat "$work/tested") == a ]] || [[ $shard == 2/2 && $(cat "$work/tested") == b ]] ||
    fail "shard $shard timed $(paste -sd' ' "$work/tested")"
done
[[ $(row a) == "1 passed ok" && $(row b) == "1 passed ok" ]] || fail "a fast Block ran again: $(cat "$work/table")"
grep -q '^# cpu ' "$work/table" || fail "the table does not name the CPU"
grep -q "^# ruler $version [0-9.]*$" "$work/table" || fail "the table does not give the ruler's score"
grep -q 'below real time' "$work/log" && fail "a Block faster than real time was called below it"
[[ $(awk '$1 == "a"' "$work/steps" | head -21 | uniq -c | awk '{ print $1, $3 }' | paste -sd' ' -) == "20 100ms 1 2s" ]] ||
  fail "the first time did not play twenty steps and the next one: $(awk '$1 == "a"' "$work/steps" | uniq -c)"
# 2 s take 60 ms, so the timed parts reach 1 s in the 17th time, and the shard timed it 3 times more.
(($(grep -cx a "$work/opened") == 20)) || fail "a fast Block was timed $(grep -cx a "$work/opened") times, not 20"
{ grep -q 'nano-button-led' "$work/opened" && grep -q 'devkitc-button-led' "$work/opened"; } ||
  fail "the ruler did not play its two Blocks: $(sort -u "$work/opened")"
export TIMED_NS=200000000
# The real clock counts at least the sleeps, 60 ms for 2 s.
touch "$work/sleeps"
ORBE=$work/orbe RULER_ORBE=$work/orbe RULER_TREE=$work/ruler "$repo/scripts/real-clock.sh" --runs 1 a \
  >"$work/table" 2>"$work/log" || fail "a run on the real clock failed: $(cat "$work/log")"
awk -v s="$(cell a 5)" 'BEGIN { exit !(s >= 0.06 && s < 600) }' || fail "the real clock read $(cell a 5) s"
rm "$work/sleeps"

[[ $(timing "$floors" '' '' '' '' 'b 2 0.5\n') == 0 ]] || fail "a stall in one time failed: $(cat "$work/log")"
[[ $(row b) == "1 passed ok" ]] || fail "a stall in one time ran again: $(row b)"
awk -v s="$(cell b 5)" 'BEGIN { exit !(s < 0.4) }' || fail "the stalled time decided: $(cell b 5) s"

[[ $(timing "$floors" 'b 0.03 0\n' '') == 0 ]] || fail "a miss its rerun made up failed: $(cat "$work/log")"
[[ $(row b) == "2 passed ok" ]] || fail "a miss did not run twice: $(row b)"

[[ $(timing "$floors" 'b 0.03 0.03\n' '') == 1 ]] || fail "a Block slow in both runs passed"
[[ $(row b) == "2 passed slow" ]] || fail "a slow Block reads $(row b)"
grep -q 'b slow' "$work/log" || fail "the log does not name the slow Block: $(cat "$work/log")"

[[ $(timing "$floors" '' 'a\n') == 1 ]] || fail "failed tests passed"
[[ $(row a) == "1 failed failed" ]] || fail "a Block whose tests failed reads $(row a)"

nob="# floors\nruler $version 100\na 50 50\n"
[[ $(timing "$nob" '' '') == 0 ]] || fail "a new Block with no floor failed: $(cat "$work/log")"
[[ $(row b) == "1 passed no floor" && $(note b) == "no floor yet" ]] || fail "a new Block reads $(row b) $(note b)"
grep -q 'no floor yet for b\.' "$work/log" || fail "the log does not name the new Block: $(cat "$work/log")"
[[ $(timing "$nob" '' 'b\n') == 1 ]] || fail "a new Block's failed tests passed"
[[ $(row b) == "1 failed failed" ]] || fail "a new Block whose tests failed reads $(row b)"

# A Block with a floor in the base's file and none in this one lost it, and fails. A Block new
# since the base still passes.
[[ $(timing "$nob" '' '' '' "$floors") == 1 ]] || fail "a Block that lost its floor passed: $(cat "$work/log")"
[[ $(row b) == "1 passed failed" && $(note b) == "floor removed" ]] ||
  fail "a Block that lost its floor reads $(row b) $(note b)"
[[ $(row a) == "1 passed ok" ]] || fail "the other Block reads $(row a)"
grep -q "b has a floor in $work/base and none in $work/floors" "$work/log" ||
  fail "the log does not name the lost floor: $(cat "$work/log")"
[[ $(timing "$nob" '' '' '' "$nob") == 0 ]] || fail "a new Block failed against a base without it: $(cat "$work/log")"
[[ $(row b) == "1 passed no floor" ]] || fail "a new Block against a base reads $(row b)"

[[ $(timing "$floors" '' '' 'a open\n') == 1 ]] || fail "an open that errors passed"
[[ $(row a) == "1 passed failed" ]] || fail "a Block whose open errors reads $(row a)"
[[ $(note a) == "open: scene.jsonc:1:1: error[scene.syntax]: a scene has no key 'bad'" ]] ||
  fail "a failed open's note reads $(note a)"
[[ $(row b) == "1 passed ok" ]] || fail "the Block after a failed open was not timed: $(cat "$work/table")"
grep -q 'a failed at open' "$work/log" || fail "the log does not name the failed open: $(cat "$work/log")"

[[ $(timing "$floors" '' '' 'a step\n') == 1 ]] || fail "a step that errors passed"
[[ $(row a) == "1 passed failed" && $(note a) == "step: error: the session stopped" ]] ||
  fail "a Block whose step errors reads $(row a) $(note a)"
[[ $(row b) == "1 passed ok" ]] || fail "the Block after a failed step was not timed: $(cat "$work/table")"
grep -q 'a failed at step: error: the session stopped' "$work/log" ||
  fail "the log does not name the failed step: $(cat "$work/log")"

[[ $(timing "${floors}c 5 5\n" '' '') == 2 ]] || fail "a floor that names no Block passed"

# A floor or a card speed that is empty, not a number or not above 0, or a ruler line for another
# ruler or with no score, stops it before it times anything, the ruler included.
for bad in 'b' 'b 0,9 1' 'b fast 1' 'b 0 1' 'b -1 1' 'b 1. 1' 'b 1' 'b 1 fast' 'b 1 0' 'b 1 1.' \
  "ruler 0.0.1 100" "ruler $version" "ruler $version 0"; do
  [[ $(timing "# floors\nruler $version 100\na 50 50\n$bad\n" '' '') == 2 ]] || fail "the floor line '$bad' passed"
  grep -qE "gives b the (floor|card speed)|has the ruler line" "$work/log" ||
    fail "the floor line '$bad' was not named: $(cat "$work/log")"
  [[ ! -s $work/opened ]] || fail "the floor line '$bad' timed something"
done
[[ $(timing "# floors\nruler $version 100\na 50 50\nb .5 .6\n" '' '') == 0 ]] || fail "the floor .5 failed: $(cat "$work/log")"
[[ $(timing '# floors\na 50 50\nb 50 50\n' '' '') == 2 ]] || fail "floors with no ruler line passed"
grep -q 'has no ruler line' "$work/log" || fail "the missing ruler line was not named: $(cat "$work/log")"
[[ ! -s $work/opened ]] || fail "floors with no ruler line timed something"

[[ $(timing "$floors" '' '' 'nano-button-led open\n') == 2 ]] || fail "a ruler that fails passed"
grep -q 'the ruler, orbe .* playing nano-button-led, failed at open' "$work/log" ||
  fail "the log does not name the ruler's failure: $(cat "$work/log")"
[[ ! -s $work/tested ]] || fail "a Block was timed after the ruler failed"

# A ruler download that fails, and then a ruler commit that cannot be fetched, stop it with a
# line that names what failed. Stand-in curl and git fail as they do offline.
mkdir -p "$work/offline"
printf '#!/usr/bin/env bash\necho "curl: (22) The requested URL returned error: 404" >&2\nexit 22\n' >"$work/offline/curl"
printf '#!/usr/bin/env bash\necho "fatal: unable to access" >&2\nexit 128\n' >"$work/offline/git"
chmod +x "$work/offline/curl" "$work/offline/git"
fetching() {
  printf '%b' "$floors" >"$work/floors"
  : >"$work/opened"
  : >"$work/tested"
  local code=0
  env -u RULER_ORBE -u RULER_TREE PATH="$work/offline:$PATH" ORBE="$work/orbe" FLOORS="$work/floors" \
    "$repo/scripts/block-timing.sh" --check --out "$work/table" 2>"$work/log" || code=$?
  echo "$code"
}
[[ $(fetching) == 2 ]] || fail "a ruler download that failed did not exit 2: $(cat "$work/log")"
grep -q "cannot download orbe $version, the ruler, from https://github.com/orbefab/orbe/releases/download/v$version/orbe-$version-" \
  "$work/log" || fail "the log does not name the failed download: $(cat "$work/log")"
[[ ! -e $repo/.scratch/ruler/$version/orbe.tar.gz ]] || fail "a failed download left its archive"
[[ ! -s $work/opened && ! -s $work/tested ]] || fail "a Block was timed after the ruler's download failed"
cp "$work/orbe" "$repo/.scratch/ruler/$version/orbe"
[[ $(fetching) == 2 ]] || fail "a ruler commit that could not be fetched did not exit 2: $(cat "$work/log")"
grep -q "cannot fetch [0-9a-f]*, the commit of orbe $version whose Blocks the ruler plays" "$work/log" ||
  fail "the log does not name the failed fetch: $(cat "$work/log")"
[[ ! -s $work/opened && ! -s $work/tested ]] || fail "a Block was timed after the ruler's commit failed"
rm -rf "$repo/.scratch"

# A slower machine, each 100 ms taking 0.01 s more in place of 0.005 s, plays the ruler and the
# Block slower alike, and passes. A slower engine plays the Block alone that much slower, about
# 0.45 of the ruler's pace with the 3 ms every 100 ms takes, and fails the 0.75 bar.
scaled="# floors\nruler $version 20\na 20 20\nb 20 20\n"
ruler='nano-button-led 0.005\ndevkitc-button-led 0.005\n'
[[ $(timing "$scaled" "${ruler//0.005/0.01}a 0.01\nb 0.01\n" '') == 0 ]] ||
  fail "a slower machine failed: $(cat "$work/log") $(cat "$work/table")"
[[ $(timing "$scaled" "${ruler}a 0.005\nb 0.015 0.015\n" '') == 1 ]] || fail "a slower engine passed"
[[ $(row a) == "1 passed ok" && $(row b) == "2 passed slow" ]] ||
  fail "a Block at the ruler's pace and a slower one read $(row a), $(row b)"

[[ $(timing '# floors\na 0.1 0.1\nb 50 50\n'"ruler $version 100\n" 'a 0.11\n' '') == 0 ]] ||
  fail "a Block above a low floor failed: $(cat "$work/log")"
grep -q 'below real time here, a 0\.' "$work/log" || fail "a Block below real time was not named: $(cat "$work/log")"
[[ $(cell a 6) =~ ^0\.[1-9][0-9]{3}$ ]] || fail "a speed under 1 does not have four significant digits: $(cell a 6)"

# --floors takes each table's median run and scales it to the lowest ruler. A floor is the lowest,
# or 0.9 of the highest when that is more, as for b, whose slow table is 0.8 of its fast one. A
# card speed is the slowest runner's own median, or, for c, a new Block with no floor that only
# the fast table timed, that table's. It keeps the floors file's header and names each table's
# CPU in place of the old tables'.
table() {
  printf '# cpu %s\n# ruler %s %s\nblock\trun\ttests\ttest_s\tsession_s\tsession_speed\n' "$1" "$version" "$2"
  printf '%b' "$3"
}
table fast 20 'a\t1\tpassed\t0.1\t0.1\t40\na\t2\tpassed\t0.1\t0.1\t44\na\t3\tpassed\t0.1\t0.1\t30\nb\t1\tpassed\t0.1\t4\t0.5\nc\t1\tpassed\t0.1\t1\t3\n' >"$work/t1"
table slow 10 'a\t1\tpassed\t0.1\t0.1\t22\nb\t1\tpassed\t0.1\t4\t0.2\nb\t2\tfailed\t0.1\t-\t-\n' >"$work/t2"
printf '# The header.\n# From a table of old, ruler 5.\n# Its second line.\nruler 0.0.1 5\na 1\nb 1\n\n# Not the header.\n' >"$work/floors"
FLOORS=$work/floors "$repo/scripts/block-timing.sh" --floors "$work/t1" "$work/t2" >"$work/set" 2>"$work/log" ||
  fail "--floors failed: $(cat "$work/log")"
want=$(printf '# The header.\n# Its second line.\n# From a table of fast, ruler 20.\n# From a table of slow, ruler 10.\nruler %s 10.000\na 20.00 22.00\nb 0.2250 0.2000\nc 1.500 3.000\n' "$version")
[[ $(cat "$work/set") == "$want" ]] || fail "--floors printed $(cat "$work/set")"
printf '# floors\nruler %s 5\na 1 1\nd 1 1\n' "$version" >"$work/floors"
code=0
FLOORS=$work/floors "$repo/scripts/block-timing.sh" --floors "$work/t1" >"$work/set" 2>"$work/log" || code=$?
[[ $code == 1 && ! -s $work/set ]] || fail "--floors left out a Block with a floor: $code $(cat "$work/set")"
grep -q 'no table has a speed for d' "$work/log" || fail "--floors did not name the lost Block: $(cat "$work/log")"
# A Block with a floor that the slowest runner's table lacks stops it, as its card speed would be
# the faster runner's.
printf '# floors\nruler %s 5\na 1 1\nb 1 1\nc 1 1\n' "$version" >"$work/floors"
code=0
FLOORS=$work/floors "$repo/scripts/block-timing.sh" --floors "$work/t1" "$work/t2" >"$work/set" 2>"$work/log" || code=$?
[[ $code == 1 && ! -s $work/set ]] || fail "--floors took a card speed from a faster runner: $code $(cat "$work/set")"
grep -q "$work/t2, the table with the lowest ruler score, and every other table from its CPU have no speed for c, which has a floor" "$work/log" ||
  fail "--floors did not name the Block and the table: $(cat "$work/log")"
# Another table from the slowest runner's CPU that timed c gives its card speed, the one with the
# lowest ruler score among those that did.
table slow 10.01 'a\t1\tpassed\t0.1\t0.1\t21\nb\t1\tpassed\t0.1\t4\t0.19\nc\t1\tpassed\t0.1\t1\t1.4\n' >"$work/t4"
FLOORS=$work/floors "$repo/scripts/block-timing.sh" --floors "$work/t1" "$work/t2" "$work/t4" >"$work/set" 2>"$work/log" ||
  fail "--floors stopped though another table from the slowest CPU timed c: $(cat "$work/log")"
grep -qx 'c [0-9.]* 1.400' "$work/set" || fail "--floors took c's card speed from another CPU: $(cat "$work/set")"
grep -qx 'a [0-9.]* 22.00' "$work/set" || fail "--floors took a's card speed from a table with a higher ruler: $(cat "$work/set")"
grep -v '^# ruler' "$work/t1" >"$work/t3"
code=0
FLOORS=$work/floors "$repo/scripts/block-timing.sh" --floors "$work/t3" >"$work/set" 2>"$work/log" || code=$?
[[ $code == 2 ]] || fail "--floors took a table with no ruler: $code"

echo "scripts/block-timing.test.sh: ok"
