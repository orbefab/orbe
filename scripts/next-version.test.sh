#!/usr/bin/env bash
# Proves scripts/next-version.sh names a patch or a minor by its three rules: a format version,
# the CLI output the repo pins, and the run results of the lines whose inputs did not change. It
# runs the script in a small repo whose scripts/main-baseline.sh is a stub that hands back a
# run-hashes file the test wrote for each commit, and counts its calls.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
export FAKE_BASELINES=$work/baselines
export FAKE_CALLS=$work/calls
mkdir -p "$FAKE_BASELINES"
: >"$FAKE_CALLS"

fail() {
  echo "scripts/next-version.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts"
cp scripts/next-version.sh "$repo/scripts/"
cat >"$repo/scripts/main-baseline.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sha=$(git rev-parse "$1^{commit}")
echo "$sha" >>"$FAKE_CALLS"
[[ -f $FAKE_BASELINES/$sha/run-hashes ]] || { echo "no fake baseline for $1" >&2; exit 1; }
echo "$FAKE_BASELINES/$sha"
EOF
chmod +x "$repo/scripts/main-baseline.sh"

put() {
  mkdir -p "$(dirname "$repo/$1")"
  printf '%s\n' "$2" >"$repo/$1"
}

put packages/scene/src/model.rs 'pub const PART_FORMATS: &[u32] = &[1, 2];
pub const SCENE_FORMATS: &[u32] = &[1];'
put packages/engine/src/netlist.rs 'pub const VERSIONS: &[u64] = &[1];'
put packages/engine/src/run_folder/mod.rs 'pub const FORMAT_VERSION: u64 = 0;'
put packages/registry/src/lib.rs 'pub const FORMAT: u32 = 1;'
put packages/session/src/lib.rs 'pub const EXIT_FAILED: u8 = 1;
pub const EXIT_USAGE: u8 = 2;'
put packages/engine/src/solve.rs 'fn solve() {}'
put packages/engine/tests/circuits/c1/netlist.json '{"c": 1}'
put packages/scene/tests/bad/case1/expect 'scene.syntax scene.jsonc:2:3 | bad key | remove it'
put apps/orbe/skills/core.md 'Text.

```console
$ orbe add lamp
wrote parts/lamp 0.1.0
$ orbe check scene.jsonc
scene.jsonc: ok, 1 scene part
```'
put blocks/b1/block.jsonc '{ "format": 1, "block": "b1", "version": "0.1.0" }'
put blocks/b1/scene.jsonc '{ "parts": { "x": { "type": "board" } } }'
put blocks/b1/tests/one.test 'open'
put blocks/b1/firmware/main.ino 'void loop() {}'
put parts/board/part.jsonc '{ "parts": { "u": { "type": "chip" } } }'
put parts/chip/part.jsonc '{ "part": "chip" }'
put parts/chip/model.py 'model = 1'
put parts/other/part.jsonc '{ "part": "other" }'
put docs/notes.md 'Docs.'

git -C "$repo" init -q
commit() {
  git -C "$repo" add -A
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
# hashes <commit> <line>...: the run-hashes the stub hands back for that commit.
hashes() {
  local sha=$1
  shift
  mkdir -p "$FAKE_BASELINES/$sha"
  printf '%s\n' "$@" >"$FAKE_BASELINES/$sha/run-hashes"
}
base_lines=(
  "aa  circuits/c1/manifest.json"
  "c1  circuits/c1/traces/analog.f64"
  "n1  blocks/b1/netlist.json"
  "bb  blocks/b1/run/manifest.json"
  "r1  blocks/b1/run/traces/logic.vcd"
  "t1  blocks/b1/orbe-test"
)
calls() { wc -l <"$FAKE_CALLS"; }
# expect <version> <args>...: next-version prints that version.
expect() {
  local want=$1 got
  shift
  got=$(cd "$repo" && scripts/next-version.sh "$@" 2>"$work/stderr") ||
    fail "next-version $* exited non-zero: $(cat "$work/stderr")"
  [[ $got == "$want" ]] || fail "next-version $* printed $got, not $want: $(cat "$work/stderr")"
}
# reset_to <commit>: the next change starts from that commit.
reset_to() {
  git -C "$repo" reset -q --hard "$1"
}

c0=$(commit base)
set +e
(cd "$repo" && scripts/next-version.sh >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "no release tag exited $code, not 1"

git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.2.3 -m v1.2.3
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.1.0 -m v1.1.0 "$c0"
hashes "$c0" "${base_lines[@]}"

# Docs only: a patch, and nothing runs.
put docs/notes.md 'More docs.'
docs=$(commit docs)
expect 1.2.4 "$docs"
expect 1.2.4
[[ $(calls) -eq 0 ]] || fail "a docs-only change ran the baselines"

# Each format pin.
for pin in \
  "packages/scene/src/model.rs|pub const PART_FORMATS: &[u32] = &[1, 2, 3];
pub const SCENE_FORMATS: &[u32] = &[1];" \
  "packages/scene/src/model.rs|pub const PART_FORMATS: &[u32] = &[1, 2];
pub const SCENE_FORMATS: &[u32] = &[1, 2];" \
  "packages/engine/src/netlist.rs|pub const VERSIONS: &[u64] = &[1, 2];" \
  "packages/engine/src/run_folder/mod.rs|pub const FORMAT_VERSION: u64 = 1;" \
  "packages/registry/src/lib.rs|pub const FORMAT: u32 = 2;" \
  "packages/registry/src/lib.rs|// moved"; do
  reset_to "$c0"
  put "${pin%%|*}" "${pin#*|}"
  rev=$(commit format)
  expect 1.3.0 "$rev"
  grep -q 'format version changed' "$work/stderr" || fail "a format change gave another reason: $(cat "$work/stderr")"
done
[[ $(calls) -eq 0 ]] || fail "a format change ran the baselines"

# A console block's output changes: a minor. Only a part version changes: still a patch.
reset_to "$c0"
sed -i 's/ok, 1 scene part/ok, 2 scene parts/' "$repo/apps/orbe/skills/core.md"
rev=$(commit console)
expect 1.3.0 "$rev"
grep -q "console block" "$work/stderr" || fail "a console change gave another reason"
reset_to "$c0"
sed -i 's/lamp 0.1.0/lamp 0.1.1/; s/^Text\./Other text./' "$repo/apps/orbe/skills/core.md"
rev=$(commit console-version)
expect 1.2.4 "$rev"

# A bad case: a new one or a new message is a patch, a new code or place a minor.
reset_to "$c0"
put packages/scene/tests/bad/case2/expect 'scene.type scene.jsonc:1:1 | x | y'
put packages/scene/tests/bad/case1/expect 'scene.syntax scene.jsonc:2:3 | a clearer message | remove it'
rev=$(commit bad-new)
expect 1.2.4 "$rev"
reset_to "$c0"
put packages/scene/tests/bad/case1/expect 'scene.param scene.jsonc:2:3 | bad key | remove it'
rev=$(commit bad-code)
expect 1.3.0 "$rev"
grep -q "tests/bad case" "$work/stderr" || fail "a finding change gave another reason"

# An exit code.
reset_to "$c0"
put packages/session/src/lib.rs 'pub const EXIT_FAILED: u8 = 1;
pub const EXIT_USAGE: u8 = 64;'
rev=$(commit exit)
expect 1.3.0 "$rev"
grep -q "exit code" "$work/stderr" || fail "an exit code change gave another reason"
[[ $(calls) -eq 0 ]] || fail "a pinned change ran the baselines"

# Code changes and every run is the same, but for a manifest.json: a patch, after both runs.
reset_to "$c0"
put packages/engine/src/solve.rs 'fn solve() { faster() }'
code_rev=$(commit code)
lines=("${base_lines[@]}")
lines[0]="zz  circuits/c1/manifest.json"
lines[3]="zz  blocks/b1/run/manifest.json"
hashes "$code_rev" "${lines[@]}"
expect 1.2.4 "$code_rev"
[[ $(calls) -eq 2 ]] || fail "a code change ran the baselines $(calls) times, not 2"
grep -q "compared 4 lines" "$work/stderr" || fail "did not compare 4 lines: $(cat "$work/stderr")"
# --no-run, and the working tree, do not run and name the minor.
expect 1.3.0 --no-run "$code_rev"
expect 1.3.0
[[ $(calls) -eq 2 ]] || fail "--no-run or the working tree ran the baselines"
# --since compares against an older tag.
expect 1.1.1 --since v1.1.0 "$docs"
expect 1.2.0 --since v1.1.0 --no-run "$code_rev"
set +e
(cd "$repo" && scripts/next-version.sh --since v9.9.9 "$docs" >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown --since tag exited $code, not 1"

# A circuit's result differs: a minor, naming the line.
lines=("${base_lines[@]}")
lines[1]="c2  circuits/c1/traces/analog.f64"
hashes "$code_rev" "${lines[@]}"
expect 1.3.0 "$code_rev"
grep -q "circuits/c1/traces/analog.f64 differs" "$work/stderr" || fail "did not name the circuit line"

# The same, when that circuit's netlist changed too: left out, so a patch.
reset_to "$code_rev"
put packages/engine/tests/circuits/c1/netlist.json '{"c": 2}'
rev=$(commit circuit-input)
hashes "$rev" "${lines[@]}"
expect 1.2.4 "$rev"

# A Block's netlist differs while only its card, README, firmware source and a part's model
# changed: the resolve reads none of those, so a minor.
reset_to "$code_rev"
put blocks/b1/block.jsonc '{ "format": 1, "block": "b1", "version": "0.1.1" }'
put blocks/b1/firmware/main.ino 'void loop() { }'
put parts/chip/model.py 'model = 2'
put parts/chip/asset.json '{ "glb": 2 }'
rev=$(commit block-card)
lines=("${base_lines[@]}")
lines[2]="n2  blocks/b1/netlist.json"
hashes "$rev" "${lines[@]}"
expect 1.3.0 "$rev"
grep -q "blocks/b1/netlist.json differs" "$work/stderr" || fail "did not name the Block netlist"

# A part the scene reaches through another part changed: the netlist is left out, and so is
# the run it feeds, so a patch.
reset_to "$code_rev"
put parts/chip/part.jsonc '{ "part": "chip", "value": 2 }'
rev=$(commit reached-part)
lines=("${base_lines[@]}")
lines[2]="n2  blocks/b1/netlist.json"
lines[4]="r2  blocks/b1/run/traces/logic.vcd"
lines[5]="t2  blocks/b1/orbe-test"
hashes "$rev" "${lines[@]}"
expect 1.2.4 "$rev"
# A reached part's anchors changed: placement reads them, so the netlist is left out too.
reset_to "$code_rev"
put parts/chip/chip.anchors.json '{ "anchors": { "a": [1, 0, 0] } }'
rev=$(commit reached-anchors)
hashes "$rev" "${lines[@]}"
expect 1.2.4 "$rev"
# A part it does not reach changed: the netlist is compared, so a minor.
reset_to "$code_rev"
put parts/other/part.jsonc '{ "part": "other", "value": 2 }'
rev=$(commit other-part)
hashes "$rev" "${lines[@]}"
expect 1.3.0 "$rev"

# Same netlist, and the run differs: a minor. Same netlist, and the tests changed: the
# orbe-test line is left out.
reset_to "$code_rev"
put parts/chip/part.jsonc '{ "part": "chip", "summary": "text the netlist does not hold" }'
rev=$(commit run-differs)
lines=("${base_lines[@]}")
lines[4]="r2  blocks/b1/run/traces/logic.vcd"
hashes "$rev" "${lines[@]}"
expect 1.3.0 "$rev"
grep -q "blocks/b1/run/traces/logic.vcd differs" "$work/stderr" || fail "did not name the run line"
reset_to "$code_rev"
put blocks/b1/tests/one.test 'open
step 1ms'
rev=$(commit tests-changed)
lines=("${base_lines[@]}")
lines[5]="t2  blocks/b1/orbe-test"
hashes "$rev" "${lines[@]}"
expect 1.2.4 "$rev"

# Nothing both commits run reads the same inputs: no evidence, so a minor.
reset_to "$code_rev"
put packages/engine/tests/circuits/c1/netlist.json '{"c": 3}'
put blocks/b1/scene.jsonc '{ "parts": { "x": { "type": "board" } }, "sim": 1 }'
rev=$(commit no-evidence)
hashes "$rev" "aa  circuits/c1/manifest.json" "c9  circuits/c1/traces/analog.f64" "n9  blocks/b1/netlist.json"
expect 1.3.0 "$rev"
grep -q "no line read the same inputs" "$work/stderr" || fail "an empty comparison gave another reason"

echo "scripts/next-version.test.sh: ok"
