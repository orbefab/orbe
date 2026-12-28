#!/usr/bin/env bash
# Proves scripts/main-baseline.sh builds a commit once, keeps each Block's netlist and
# blobs, makes a second call for the same commit wait and reuse it, builds a folder an
# older script wrote again, leaves no folder for a failed build, keeps a folder a
# caller is still using, removes old ones, builds with its own orbe-run whatever RUNNER
# says, and takes a relative ORBE_BASELINE_DIR from the caller's directory. It runs the
# script in a small repo whose run-hashes.sh is a stub.
set -euo pipefail
cd "$(dirname "$0")/.."
unset CI ORBE_CHECK_LOCK_HELD

work=$(mktemp -d)
cleanup() {
  # The queue logs a job in the background, up to a second after the job ends.
  rm -rf "$work" 2>/dev/null || { sleep 1 && rm -rf "$work"; }
}
trap cleanup EXIT
repo=$work/repo
base=$work/baseline
export ORBE_BASELINE_DIR=$base
export XDG_CACHE_HOME=$work/cache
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
chmod +x "$CARGO_TARGET_DIR/release/orbe"
mkdir -p "$CARGO_TARGET_DIR/release/examples"
cat >"$CARGO_TARGET_DIR/release/examples/netlist" <<'NETLIST'
#!/usr/bin/env bash
mkdir -p "$2"
echo blob >"$2/0000"
echo "{\"scene\": \"$3\"}"
NETLIST
chmod +x "$CARGO_TARGET_DIR/release/examples/netlist"
# Like the real script, it builds orbe-run only when RUNNER is unset.
if [[ -z ${RUNNER:-} ]]; then
  printf '#!/usr/bin/env bash\necho "runner %s"\n' "$(git rev-parse HEAD)" >"$CARGO_TARGET_DIR/release/orbe-run"
  chmod +x "$CARGO_TARGET_DIR/release/orbe-run"
  RUNNER=$CARGO_TARGET_DIR/release/orbe-run
fi
echo "0000  circuits/x/manifest.json"
echo "$("$RUNNER")"
EOF
chmod +x "$repo/scripts/run-hashes.sh"
# The builds are the stub's own, so cargo has nothing to do.
mkdir "$work/bin"
cat >"$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "$PWD $*" >>"${0%/bin/cargo}/cargo"
EOF
chmod +x "$work/bin/cargo"
export PATH=$work/bin:$PATH
git -C "$repo" init -q
git -C "$repo" add .
commit() {
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
c1=$(commit one)
c2=$(commit two)
c3=$(commit three)
c4=$(commit four)
c5=$(commit five)
runs() { wc -l <"$FAKE_RUNS"; }
# The run-hashes.sh of this commit has --keep, as the real one does, and writes what it is told.
sed -i -e '/^echo run /a # Usage: scripts/run-hashes.sh [--time | --keep <dir>]' -e '$a [[ $1 == --keep ]]\nmkdir -p "$2/orbe-test" "$2/netlists" "$2/blobs"\necho kept >"$2/orbe-test/a"\necho kept >"$2/netlists/a.json"\necho "held $ORBE_CHECK_LOCK_HELD" >"$2/blobs/0000"' "$repo/scripts/run-hashes.sh"
git -C "$repo" add .
c6=$(commit six)

dir=$("$repo/scripts/main-baseline.sh" "$c1" 2>/dev/null)
[[ $dir == "$base/$c1" ]] || fail "printed $dir, not $base/$c1"
[[ -x $dir/orbe && -x $dir/orbe-run ]] || fail "no orbe or orbe-run in $dir"
grep -q 'circuits/x/manifest.json' "$dir/run-hashes" || fail "no manifest in $dir/run-hashes"
grep -qx "runner $c1" "$dir/run-hashes" || fail "the manifest was not made by the orbe-run of $c1"
[[ $(cat "$dir/orbe-test/a") == "orbe test -v --step-timeout 600s blocks/a" ]] || fail "no orbe test output for blocks/a"
[[ -f $dir/orbe-test/b ]] || fail "no orbe test output for blocks/b"
[[ $(cat "$dir/netlists/a.json") == '{"scene": "blocks/a/scene.jsonc"}' ]] || fail "no netlist for blocks/a"
[[ -f $dir/netlists/b.json && -f $dir/blobs/0000 ]] || fail "no netlist for blocks/b or no blobs"
[[ $(runs) -eq 1 ]] || fail "the first call ran run-hashes $(runs) times"
[[ $(grep -c "^$base/src build .*--release" "$work/cargo") -eq 3 ]] || fail "it did not build in its worktree: $(cat "$work/cargo")"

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

# A folder an older script wrote, without netlists/, is built again.
rm -rf "$base/$c1/netlists"
before=$(runs)
"$repo/scripts/main-baseline.sh" "$c1" >/dev/null 2>&1
[[ -d $base/$c1/netlists && $(runs) -eq $((before + 1)) ]] || fail "a folder without netlists/ was not built again"

# A caller in a folder printed an hour ago runs its orbe after a build of another
# commit, with KEEP=1. The folder stays, because it was printed in the last day.
touch -d '1 hour ago' "$base/$c1"
(
  cd "$base/$c1"
  touch "$work/ready"
  until [[ -e $work/go ]]; do sleep 0.05; done
  ./orbe test >/dev/null
) &
reader=$!
until [[ -e $work/ready ]]; do sleep 0.05; done
ORBE_BASELINE_KEEP=1 "$repo/scripts/main-baseline.sh" "$c3" >/dev/null 2>&1
touch "$work/go"
wait "$reader" || fail "a build removed $base/$c1 while a caller was using it"

# A folder last printed over a day ago goes once KEEP newer ones exist.
touch -d '2 days ago' "$base/$c1"
touch -d '3 days ago' "$base/$c2"
ORBE_BASELINE_KEEP=3 "$repo/scripts/main-baseline.sh" "$c4" >/dev/null 2>&1
[[ -d $base/$c1 && -d $base/$c3 && -d $base/$c4 && ! -e $base/$c2 ]] ||
  fail "KEEP=3 did not remove only the oldest folder"

# A RUNNER the caller exported, here the orbe-run of another commit, is not used.
c5dir=$(RUNNER=$base/$c1/orbe-run "$repo/scripts/main-baseline.sh" "$c5" 2>/dev/null)
grep -qx "runner $c5" "$c5dir/run-hashes" || fail "an exported RUNNER made the manifest of $c5"
[[ $("$c5dir/orbe-run") == "runner $c5" ]] || fail "an exported RUNNER left a stale orbe-run in $c5dir"

# A commit whose run-hashes.sh has --keep keeps what that run wrote and plays no Block again.
c6dir=$("$repo/scripts/main-baseline.sh" "$c6" 2>/dev/null)
[[ $(cat "$c6dir/orbe-test/a" "$c6dir/netlists/a.json" | uniq) == kept ]] || fail "the kept outputs of $c6 were not used"
[[ $(cat "$c6dir/blobs/0000") == "held build" ]] || fail "run-hashes.sh was not told a slot is held"
[[ ! -e $c6dir/orbe-test/b ]] || fail "$c6 played a Block again"

# A relative ORBE_BASELINE_DIR is taken from the caller's directory.
mkdir "$work/caller"
rel=$(cd "$work/caller" && ORBE_BASELINE_DIR=rel "$repo/scripts/main-baseline.sh" "$c1" 2>/dev/null)
[[ $rel == "$work/caller/rel/$c1" && -d $rel ]] || fail "a relative ORBE_BASELINE_DIR printed $rel"

set +e
"$repo/scripts/main-baseline.sh" no-such-ref >/dev/null 2>&1
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown ref exited $code, not 1"
