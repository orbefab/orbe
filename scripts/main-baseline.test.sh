#!/usr/bin/env bash
# Proves scripts/main-baseline.sh builds a commit once, makes a second call for the
# same commit wait and reuse it, leaves no folder for a failed build and keeps only the
# newest commits. It runs the script in a small repo whose run-hashes.sh is a stub.
set -euo pipefail
cd "$(dirname "$0")/.."
unset CI ORBE_CHECK_LOCK_HELD

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
base=$work/baseline
export ORBE_BASELINE_DIR=$base
export FAKE_RUNS=$work/runs
: >"$FAKE_RUNS"

fail() {
  echo "scripts/main-baseline.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts" "$repo/blocks/a" "$repo/blocks/b"
cp scripts/main-baseline.sh "$repo/scripts/"
# The test takes its own lock, so it never waits behind a real check.
sed "s|/tmp/orbe-check-|$work/check-|g" scripts/check-lock.sh >"$repo/scripts/check-lock.sh"
touch "$repo/blocks/a/scene.jsonc" "$repo/blocks/b/scene.jsonc"
cat >"$repo/scripts/run-hashes.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo run >>"$FAKE_RUNS"
sleep "${FAKE_SLEEP:-0}"
[[ -z ${FAKE_FAIL:-} ]] || exit 3
mkdir -p "$CARGO_TARGET_DIR/release"
printf '#!/usr/bin/env bash\necho "orbe $*"\n' >"$CARGO_TARGET_DIR/release/orbe"
printf '#!/usr/bin/env bash\n' >"$CARGO_TARGET_DIR/release/orbe-run"
chmod +x "$CARGO_TARGET_DIR/release/orbe" "$CARGO_TARGET_DIR/release/orbe-run"
echo "0000  circuits/x/manifest.json"
EOF
chmod +x "$repo/scripts/run-hashes.sh"
git -C "$repo" init -q
git -C "$repo" add .
commit() {
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
c1=$(commit one)
c2=$(commit two)
c3=$(commit three)
runs() { wc -l <"$FAKE_RUNS"; }

dir=$("$repo/scripts/main-baseline.sh" "$c1" 2>/dev/null)
[[ $dir == "$base/$c1" ]] || fail "printed $dir, not $base/$c1"
[[ -x $dir/orbe && -x $dir/orbe-run ]] || fail "no orbe or orbe-run in $dir"
grep -q 'circuits/x/manifest.json' "$dir/run-hashes" || fail "no manifest in $dir/run-hashes"
[[ $(cat "$dir/orbe-test/a") == "orbe test -v blocks/a" ]] || fail "no orbe test output for blocks/a"
[[ -f $dir/orbe-test/b ]] || fail "no orbe test output for blocks/b"
[[ $(runs) -eq 1 ]] || fail "the first call ran run-hashes $(runs) times"

again=$("$repo/scripts/main-baseline.sh" "$c1" 2>/dev/null)
[[ $again == "$dir" && $(runs) -eq 1 ]] || fail "a cached commit was built again"

FAKE_SLEEP=1 "$repo/scripts/main-baseline.sh" "$c2" >"$work/one" 2>/dev/null &
first=$!
FAKE_SLEEP=1 "$repo/scripts/main-baseline.sh" "$c2" >"$work/two" 2>/dev/null &
second=$!
wait "$first"
wait "$second"
[[ $(cat "$work/one") == "$base/$c2" && $(cat "$work/two") == "$base/$c2" ]] ||
  fail "two calls at once printed $(cat "$work/one") and $(cat "$work/two")"
[[ $(runs) -eq 2 ]] || fail "two calls at once ran run-hashes $(($(runs) - 1)) times"

set +e
FAKE_FAIL=1 "$repo/scripts/main-baseline.sh" "$c3" >/dev/null 2>&1
code=$?
set -e
[[ $code -ne 0 ]] || fail "a failed run-hashes exited 0"
[[ ! -e $base/$c3 ]] || fail "a failed build left $base/$c3"
compgen -G "$base/.tmp-*" >/dev/null && fail "a failed build left a temporary folder"

touch -d '1 hour ago' "$base/$c1"
ORBE_BASELINE_KEEP=2 "$repo/scripts/main-baseline.sh" "$c3" >/dev/null 2>&1
[[ -d $base/$c2 && -d $base/$c3 && ! -e $base/$c1 ]] || fail "KEEP=2 did not keep only the two newest commits"

set +e
"$repo/scripts/main-baseline.sh" no-such-ref >/dev/null 2>&1
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown ref exited $code, not 1"
