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
#
# The folder is $ORBE_BASELINE_DIR/<sha>, and ORBE_BASELINE_DIR defaults to
# $XDG_CACHE_HOME/orbe/baseline, else ~/.cache/orbe/baseline. A folder that
# exists is complete. A cached commit prints at once, without the lock.
# Otherwise the script takes the shared check lock (scripts/check-lock.sh),
# checks out the commit in the detached worktree ORBE_BASELINE_DIR/src, runs
# that commit's scripts/run-hashes.sh with its release build in
# ORBE_BASELINE_DIR/target, writes the results to a temporary folder and
# renames it into place. A second call for the same commit waits on the lock,
# then prints the folder the first one wrote.
#
# The worktree and the release target stay between commits, so the next commit
# rebuilds only the crates that changed. Together they take about 600 MB. Only
# the ORBE_BASELINE_KEEP (default 3) most recently used commit folders stay, at
# about 20 MB each. Most of a build's five minutes is the runs, not the build.
#
# Progress goes to stderr. A failed build or run exits non-zero and leaves no
# folder for that commit.
set -euo pipefail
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
base=${ORBE_BASELINE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/orbe/baseline}
mkdir -p "$base"
base=$(cd "$base" && pwd)
out=$base/$sha

if [[ -d $out ]]; then
  touch "$out"
  echo "$out"
  exit 0
fi

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/main-baseline.sh" "scripts/main-baseline.sh ${sha:0:12}"

if [[ -d $out ]]; then
  touch "$out"
  echo "$out"
  exit 0
fi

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
(cd "$src" && scripts/run-hashes.sh) >"$tmp/run-hashes"
cp "$CARGO_TARGET_DIR/release/orbe" "$CARGO_TARGET_DIR/release/orbe-run" "$tmp/"

for block in "$src"/blocks/*/scene.jsonc; do
  name=$(basename "$(dirname "$block")")
  (cd "$src" && "$tmp/orbe" test -v "blocks/$name") >"$tmp/orbe-test/$name"
done

mv -T "$tmp" "$out"
touch "$out"
echo "main-baseline: built ${sha:0:12} in $((SECONDS - start)) s" >&2

# Keep the most recently used commits. Each folder is named by its full sha.
mapfile -t old < <(
  find "$base" -mindepth 1 -maxdepth 1 -type d -regextype posix-extended \
    -regex '.*/[0-9a-f]{40}' -printf '%T@ %p\n' | sort -rn | tail -n "+$((keep + 1))" | cut -d' ' -f2-
)
if ((${#old[@]})); then
  rm -rf "${old[@]}"
fi

echo "$out"
