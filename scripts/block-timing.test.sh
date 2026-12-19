#!/usr/bin/env bash
# Proves scripts/block-timing.sh --check holds each Block to its floor. A miss runs twice more and
# the median decides, failed tests fail, an `open` or `step` that errors fails its Block and the
# next Block still runs, a Block with no floor passes as new, a Block that lost its floor fails,
# and a floor that names no Block or is not a positive number stops it. It times a stand-in orbe whose steps sleep, in a small folder of two Blocks.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
mkdir -p "$repo/scripts" "$repo/blocks/a" "$repo/blocks/b"
cp scripts/block-timing.sh "$repo/scripts/"

fail() {
  echo "scripts/block-timing.test.sh: $*" >&2
  exit 1
}

# The stand-in orbe. `delays` holds `<block> <seconds>...`, how long each step of that Block's
# first, second and third session sleeps. `broken` names Blocks whose tests fail. `errors` holds
# `<block> <command>` for each Block whose `open` or `step` errors.
cat >"$work/orbe" <<'EOF'
#!/usr/bin/env bash
state=${0%/*}
case $1 in
  --version) echo "orbe 0.0.0" ;;
  test) ! grep -qx "${2#blocks/}" "$state/broken" ;;
  open)
    id=${4#blocks/}
    id=${id%/scene.jsonc}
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
    run=$(grep -cx "$id" "$state/opened")
    sleep "$(awk -v id="$id" -v run="$run" '$1 == id { print $(run + 1) }' "$state/delays")"
    ;;
  close) rm -f "$state/open" ;;
esac
EOF
chmod +x "$work/orbe"

# timing <floors> <delays> <broken> [<errors>] [<base floors>]: runs the check, prints its exit
# code, and keeps its table in $work/table. With <base floors> it sets BASE_FLOORS to them.
timing() {
  printf '%b' "$1" >"$work/floors"
  printf '%b' "$2" >"$work/delays"
  printf '%b' "$3" >"$work/broken"
  printf '%b' "${4:-}" >"$work/errors"
  printf '%b' "${5:-}" >"$work/base"
  : >"$work/opened"
  local code=0
  ORBE=$work/orbe FLOORS=$work/floors BASE_FLOORS=${5:+$work/base} \
    "$repo/scripts/block-timing.sh" --check --out "$work/table" 2>"$work/log" || code=$?
  echo "$code"
}

# row <block>: the Block's runs, tests and result. note <block>: its note.
row() { awk -F'\t' -v id="$1" '$1 == id { print $2, $3, $8 }' "$work/table"; }
note() { awk -F'\t' -v id="$1" '$1 == id { print $9 }' "$work/table"; }

# A step that does not sleep plays at about 4x, the stand-in's own start taking the time, and
# one of 100 ms at under 1x, against a floor of 2.
floors='# floors\na 2\nb 2\n'

[[ $(timing "$floors" 'a 0\nb 0\n' '') == 0 ]] || fail "two fast Blocks failed: $(cat "$work/log")"
[[ $(row a) == "1 passed ok" && $(row b) == "1 passed ok" ]] || fail "a fast Block ran again: $(cat "$work/table")"
grep -q '^# cpu ' "$work/table" || fail "the table does not name the CPU"
grep -q 'below real time' "$work/log" && fail "a Block faster than real time was called below it"

[[ $(timing "$floors" 'a 0\nb 0.1 0 0\n' '') == 0 ]] || fail "a miss its reruns made up failed: $(cat "$work/log")"
[[ $(row b) == "3 passed ok" ]] || fail "a miss did not run three times: $(row b)"

[[ $(timing "$floors" 'a 0\nb 0.1 0.1 0\n' '') == 1 ]] || fail "a Block slow in two of three runs passed"
[[ $(row b) == "3 passed slow" ]] || fail "a slow Block reads $(row b)"
grep -q 'b slow' "$work/log" || fail "the log does not name the slow Block: $(cat "$work/log")"

[[ $(timing "$floors" 'a 0\nb 0\n' 'a\n') == 1 ]] || fail "failed tests passed"
[[ $(row a) == "1 failed failed" ]] || fail "a Block whose tests failed reads $(row a)"

[[ $(timing '# floors\na 2\n' 'a 0\nb 0\n' '') == 0 ]] || fail "a new Block with no floor failed: $(cat "$work/log")"
[[ $(row b) == "1 passed no floor" && $(note b) == "no floor yet" ]] || fail "a new Block reads $(row b) $(note b)"
grep -q 'no floor yet for b\.' "$work/log" || fail "the log does not name the new Block: $(cat "$work/log")"
[[ $(timing '# floors\na 2\n' 'a 0\nb 0\n' 'b\n') == 1 ]] || fail "a new Block's failed tests passed"
[[ $(row b) == "1 failed failed" ]] || fail "a new Block whose tests failed reads $(row b)"

# A Block with a floor in the base's file and none in this one lost it, and fails. A Block new
# since the base still passes.
[[ $(timing '# floors\na 2\n' 'a 0\nb 0\n' '' '' '# floors\na 2\nb 2\n') == 1 ]] ||
  fail "a Block that lost its floor passed: $(cat "$work/log")"
[[ $(row b) == "1 passed failed" && $(note b) == "floor removed" ]] ||
  fail "a Block that lost its floor reads $(row b) $(note b)"
[[ $(row a) == "1 passed ok" ]] || fail "the other Block reads $(row a)"
grep -q "b has a floor in $work/base and none in $work/floors" "$work/log" ||
  fail "the log does not name the lost floor: $(cat "$work/log")"
[[ $(timing '# floors\na 2\n' 'a 0\nb 0\n' '' '' '# floors\na 2\n') == 0 ]] ||
  fail "a new Block failed against a base without it: $(cat "$work/log")"
[[ $(row b) == "1 passed no floor" ]] || fail "a new Block against a base reads $(row b)"

[[ $(timing "$floors" 'a 0\nb 0\n' '' 'a open\n') == 1 ]] || fail "an open that errors passed"
[[ $(row a) == "1 passed failed" ]] || fail "a Block whose open errors reads $(row a)"
[[ $(note a) == "open: scene.jsonc:1:1: error[scene.syntax]: a scene has no key 'bad'" ]] ||
  fail "a failed open's note reads $(note a)"
[[ $(row b) == "1 passed ok" ]] || fail "the Block after a failed open was not timed: $(cat "$work/table")"
grep -q 'a failed at open' "$work/log" || fail "the log does not name the failed open: $(cat "$work/log")"

[[ $(timing "$floors" 'a 0\nb 0\n' '' 'a step\n') == 1 ]] || fail "a step that errors passed"
[[ $(row a) == "1 passed failed" && $(note a) == "step: error: the session stopped" ]] ||
  fail "a Block whose step errors reads $(row a) $(note a)"
[[ $(row b) == "1 passed ok" ]] || fail "the Block after a failed step was not timed: $(cat "$work/table")"
grep -q 'a failed at step: error: the session stopped' "$work/log" ||
  fail "the log does not name the failed step: $(cat "$work/log")"

[[ $(timing "${floors}c 5\n" 'a 0\nb 0\n' '') == 2 ]] || fail "a floor that names no Block passed"

# A floor that is empty, not a number or not above 0 stops it before it times anything.
for bad in 'b' 'b 0,9' 'b fast' 'b 0' 'b -1' 'b 1.'; do
  [[ $(timing "# floors\na 2\n$bad\n" 'a 0\nb 0\n' '') == 2 ]] || fail "the floor line '$bad' passed"
  grep -q "gives b the floor" "$work/log" || fail "the floor line '$bad' was not named: $(cat "$work/log")"
  [[ ! -s $work/opened ]] || fail "the floor line '$bad' timed a Block"
done
[[ $(timing '# floors\na 2\nb .5\n' 'a 0\nb 0\n' '') == 0 ]] || fail "the floor .5 failed: $(cat "$work/log")"

[[ $(timing '# floors\na 0.1\nb 2\n' 'a 0.1\nb 0\n' '') == 0 ]] || fail "a Block above a low floor failed"
grep -q 'below real time, a 0\.' "$work/log" || fail "a Block below real time was not named: $(cat "$work/log")"

echo "scripts/block-timing.test.sh: ok"
