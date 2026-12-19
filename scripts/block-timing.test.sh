#!/usr/bin/env bash
# Proves scripts/block-timing.sh --check holds each Block to its floor. A miss runs twice more and
# the median decides, failed tests fail, and a missing or unknown floor stops it. It times a
# stand-in orbe whose steps sleep, in a small folder of two Blocks.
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
# first, second and third session sleeps. `broken` names Blocks whose tests fail.
cat >"$work/orbe" <<'EOF'
#!/usr/bin/env bash
state=${0%/*}
case $1 in
  --version) echo "orbe 0.0.0" ;;
  test) ! grep -qx "${2#blocks/}" "$state/broken" ;;
  open)
    id=${4#blocks/}
    id=${id%/scene.jsonc}
    echo "$id" >"$state/open"
    echo "$id" >>"$state/opened"
    ;;
  step)
    id=$(cat "$state/open")
    run=$(grep -cx "$id" "$state/opened")
    sleep "$(awk -v id="$id" -v run="$run" '$1 == id { print $(run + 1) }' "$state/delays")"
    ;;
  close) rm -f "$state/open" ;;
esac
EOF
chmod +x "$work/orbe"

# timing <floors> <delays> <broken>: runs the check, prints its exit code, and keeps its table in
# $work/table.
timing() {
  printf '%b' "$1" >"$work/floors"
  printf '%b' "$2" >"$work/delays"
  printf '%b' "$3" >"$work/broken"
  : >"$work/opened"
  local code=0
  ORBE=$work/orbe FLOORS=$work/floors "$repo/scripts/block-timing.sh" --check \
    --out "$work/table" 2>"$work/log" || code=$?
  echo "$code"
}

# row <block>: the Block's runs, tests and result.
row() { awk -F'\t' -v id="$1" '$1 == id { print $2, $3, $8 }' "$work/table"; }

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

[[ $(timing '# floors\na 5\n' 'a 0\nb 0\n' '') == 2 ]] || fail "a Block with no floor was timed"
[[ $(timing "${floors}c 5\n" 'a 0\nb 0\n' '') == 2 ]] || fail "a floor that names no Block passed"

[[ $(timing '# floors\na 0.1\nb 2\n' 'a 0.1\nb 0\n' '') == 0 ]] || fail "a Block above a low floor failed"
grep -q 'below real time, a 0\.' "$work/log" || fail "a Block below real time was not named: $(cat "$work/log")"

echo "scripts/block-timing.test.sh: ok"
