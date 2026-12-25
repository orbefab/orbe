#!/usr/bin/env bash
# Builds and runs one commit of this repo once, and keeps the result for every
# worktree on the machine to compare a branch against.
#
# Usage: scripts/main-baseline.sh [<ref>]
#
# <ref> defaults to origin/main. It does not fetch, so run `git fetch` first to
# compare against the newest main. The script resolves <ref> to a commit and
# prints the folder that holds that commit's results:
#
#   orbe             release orbe
#   orbe-run         release orbe-run, for RUNNER= in scripts/run-hashes.sh
#   run-hashes       the stdout of scripts/run-hashes.sh at that commit
#   orbe-test/<id>   the stdout of `orbe test -v blocks/<id>` for each Block
#   netlists/<id>.json  the netlist v1 each Block's scene resolves to at that commit
#   blobs/           the blobs those scenes read, each file named by its SHA-256
#
# scripts/compare-runs.sh runs the base side of a comparison from those netlists.
#
# The folder is $ORBE_BASELINE_DIR/<sha>, and ORBE_BASELINE_DIR defaults to
# $XDG_CACHE_HOME/orbe/baseline, else ~/.cache/orbe/baseline. A folder that
# holds netlists/ is complete. A cached commit prints at once, without the lock.
# A folder an older copy of this script wrote, without netlists/, is built again.
# Otherwise the script takes a build slot of the shared check lock
# (scripts/check-lock.sh), then ORBE_BASELINE_DIR/.build.lock, so one build at
# a time uses the worktree and the target. It checks out the commit in the
# detached worktree ORBE_BASELINE_DIR/src, builds it for release in
# ORBE_BASELINE_DIR/target, frees the slot, runs that commit's scripts/run-hashes.sh,
# which also keeps each Block's test output and netlist, writes the results to
# a temporary folder and renames it into place. A second call for the same commit
# waits on the build lock, then prints the folder the first one wrote.
#
# The worktree and the release target stay between commits, so the next commit
# rebuilds only the crates that changed. Together they take about 600 MB. A
# build keeps the ORBE_BASELINE_KEEP (default 3) most recently used commit
# folders, at about 20 MB each, and every folder printed in the last day, so a
# folder never goes away under a caller still using it. A caller that keeps a
# folder longer than a day calls the script again to keep it. Callers check and
# touch a folder under a shared lock on ORBE_BASELINE_DIR/.lock, and a build
# removes old folders under an exclusive one. Most of a build's four minutes is
# the runs, not the build.
#
# The build always uses the orbe-run it builds, whatever RUNNER the caller set.
# A relative ORBE_BASELINE_DIR is taken from the caller's directory.
#
# Progress goes to stderr. A failed build or run exits non-zero and leaves no
# folder for that commit.
set -euo pipefail
base=${ORBE_BASELINE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/orbe/baseline}
[[ $base == /* ]] || base=$PWD/$base
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/main-baseline.sh [<ref>]"
}

case $# in
  0) ref=origin/main ;;
  1)
    if [[ $1 == -h || $1 == --help ]]; then
      usage
      exit 0
    fi
    ref=$1
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac

if ! sha=$(git rev-parse --verify --quiet "${ref}^{commit}"); then
  echo "main-baseline: ${ref} is not a commit here. Run git fetch and re-run." >&2
  exit 1
fi
keep=${ORBE_BASELINE_KEEP:-3}
if ! [[ $keep =~ ^[1-9][0-9]*$ ]]; then
  echo "main-baseline: ORBE_BASELINE_KEEP must be a whole number of at least 1 (got ${keep})" >&2
  exit 2
fi
mkdir -p "$base"
base=$(cd "$base" && pwd)
out=$base/$sha

# Takes the cache lock on FD 8, shared (-s) to read a folder or exclusive (-x) to
# remove folders. Closing FD 8 lets it go.
cache_lock() {
  exec 8>>"$base/.lock"
  if command -v flock >/dev/null 2>&1; then
    flock "$1" 8
  fi
}

# Prints the commit folder and exits if it exists, marking it used.
print_if_cached() {
  cache_lock -s
  if [[ -d $out/netlists ]]; then
    touch "$out"
    echo "$out"
    exit 0
  fi
  exec 8>&-
}

print_if_cached

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/main-baseline.sh" "scripts/main-baseline.sh ${sha:0:12}"

# Two builds share the worktree and the target, so they take turns on FD 5. A call
# takes it after the check lock, never before, so it cannot hold it while waiting for one.
exec 5>>"$base/.build.lock"
if command -v flock >/dev/null 2>&1 && ! flock -n 5; then
  echo "main-baseline: waiting for another baseline build" >&2
  flock 5
fi

print_if_cached

start=$SECONDS
src=$base/src
tmp=$base/.tmp-$sha-$$
rm -rf "$base"/.tmp-*
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/orbe-test"

echo "main-baseline: building ${sha:0:12} in $src" >&2
if ! git -C "$src" checkout -q --force --detach "$sha" 2>/dev/null; then
  rm -rf "$src"
  git worktree prune
  git worktree add -q --detach "$src" "$sha"
fi
git -C "$src" clean -qfdx

export CARGO_TARGET_DIR=$base/target
# What run-hashes.sh builds, built first, so the minutes of runs after it hold no build slot. It
# then finds nothing to build, and is told a slot is held, so it does not wait for another.
(
  cd "$src"
  cargo build -q -p orbe-engine --features runner --release --locked --bin orbe-run
  cargo build -q -p orbe --release --locked
  cargo build -q -p orbe-scene --release --locked --example netlist
)
check_lock_release_slot
# A commit from before run-hashes.sh had --keep plays its Blocks again below.
kept=()
if grep -q -- '--keep <dir>' "$src/scripts/run-hashes.sh"; then
  kept=(--keep "$tmp")
fi
(
  cd "$src"
  unset RUNNER
  ORBE_CHECK_LOCK_HELD=build scripts/run-hashes.sh "${kept[@]}"
) >"$tmp/run-hashes"
cp "$CARGO_TARGET_DIR/release/orbe" "$CARGO_TARGET_DIR/release/orbe-run" "$tmp/"

# run-hashes.sh built the scene resolver beside orbe-run.
resolve=$CARGO_TARGET_DIR/release/examples/netlist
mkdir -p "$tmp/netlists" "$tmp/blobs"
# This reads the output, not the speed, so a step gets longer than the default 120 s on a busy
# machine.
for block in "$src"/blocks/*/scene.jsonc; do
  ((${#kept[@]} == 0)) || break
  name=$(basename "$(dirname "$block")")
  (cd "$src" && "$tmp/orbe" test -v --step-timeout 600s "blocks/$name") >"$tmp/orbe-test/$name"
  (cd "$src" && "$resolve" --blobs "$tmp/blobs" "blocks/$name/scene.jsonc") >"$tmp/netlists/$name.json"
done

rm -rf "$out"
mv -T "$tmp" "$out"
touch "$out"
echo "main-baseline: built ${sha:0:12} in $((SECONDS - start)) s" >&2

# Remove the commit folders past the KEEP most recently used that no call has
# printed in the last day. Each folder is named by its full sha.
cache_lock -x
cutoff=$(($(date +%s) - 86400))
mapfile -t old < <(
  find "$base" -mindepth 1 -maxdepth 1 -type d -regextype posix-extended \
    -regex '.*/[0-9a-f]{40}' -printf '%T@ %p\n' | sort -rn |
    awk -v keep="$keep" -v cutoff="$cutoff" 'NR > keep && $1 < cutoff { sub(/^[^ ]+ /, ""); print }'
)
if ((${#old[@]})); then
  rm -rf "${old[@]}"
fi
exec 8>&-

echo "$out"
