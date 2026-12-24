#!/usr/bin/env bash
# Prints which by-hand release checks a release needs, from what changed since the newest tag
# vX.Y.Z. CI on main runs every other check.
#
# usage: scripts/release-checks.sh [--since <tag>] [<rev>]
#
# <rev> is the commit to release, such as origin/main. Without it the script reads the working
# tree, untracked files included. --since <tag> compares against that tag instead of the newest.
# It prints one line per check, `<check> yes` with the first changed paths that call for it, or
# `<check> no`.
#
# It then refuses the release, and exits 1, while any Block lacks a floor in
# scripts/block-speed-floors. CI's `block speed` job passes a new Block with no floor, so this is
# where one that never got its floor stops. It names each such Block.
#
# A check is skipped only when every changed path is on the list below, of paths that feed none
# of it. Any other path calls for it, a path nobody listed included, since a list of what a check
# reads is never complete. A check's own harness always calls for it.
#
#   1. docs/, .agents/ and .claude/.
#   2. .github/, but for .github/workflows/release.yml, which builds the release archives.
#   3. apps/site/ and apps/home/, the two sites. No check builds them.
#   4. Outside any src/ folder, Markdown, but for apps/orbe/skills/, which orbe compiles in, and
#      skills/, parts/ and blocks/, which ship.
#   5. Outside any src/ folder, tests no check runs: an e2e/ folder, scripts/*.test.sh, and Rust
#      in a crate's own tests/ folder, which only a test build compiles.
#   6. The speed tools, which CI runs or a contributor runs as a report: scripts/block-timing.sh,
#      scripts/block-speed-floors, scripts/check-speed.sh, scripts/run-hashes.sh and
#      packages/wasm/tests/.
#   7. Another check's harness:
#
#   esp32s3-diff  scripts/diff-esp32s3.sh. Its harness is that and scripts/diff_esp32s3.py.
#   replay        the WPA2-PSK replay test, `cargo nextest run -p orbe-net --test induction`. Its
#                 harness is packages/net/tests/.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/release-checks.sh [--since <tag>] [<rev>]" >&2
  exit 2
}

since=""
rev=""
while [[ $# -gt 0 ]]; do
  case $1 in
    --since)
      [[ $# -ge 2 ]] || usage
      since=$2
      shift 2
      ;;
    -*) usage ;;
    *)
      [[ -z $rev ]] || usage
      rev=$1
      shift
      ;;
  esac
done

if [[ -z $since ]]; then
  since=$(git tag -l 'v*' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true)
  if [[ -z $since ]]; then
    echo "scripts/release-checks.sh: no release tag vX.Y.Z here. Run git fetch --tags and re-run." >&2
    exit 1
  fi
elif ! [[ $since =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || ! git rev-parse -q --verify "refs/tags/$since" >/dev/null; then
  echo "scripts/release-checks.sh: $since is not a release tag vX.Y.Z here. Run git fetch --tags and re-run." >&2
  exit 1
fi
if [[ -n $rev ]] && ! git rev-parse -q --verify "${rev}^{commit}" >/dev/null; then
  echo "scripts/release-checks.sh: $rev is not a commit here. Run git fetch and re-run." >&2
  exit 1
fi

checks=(esp32s3-diff replay)
declare -A harness=(
  [esp32s3-diff]='^scripts/(diff-esp32s3\.sh|diff_esp32s3\.py)$'
  [replay]='^packages/net/tests/'
)

# feeds_none <path>: whether the path is on rules 1 to 5 of the header.
feeds_none() {
  case $1 in
    .github/workflows/release.yml | apps/orbe/skills/* | skills/* | parts/* | blocks/*) return 1 ;;
    docs/* | .agents/* | .claude/* | .github/* | apps/site/* | apps/home/*) return 0 ;;
    */src/*) return 1 ;;
    *.md | e2e/* | */e2e/* | scripts/*.test.sh) return 0 ;;
    scripts/block-timing.sh | scripts/block-speed-floors | scripts/check-speed.sh) return 0 ;;
    scripts/run-hashes.sh | packages/wasm/tests/*) return 0 ;;
    apps/*/tests/*.rs | packages/*/tests/*.rs) return 0 ;;
  esac
  return 1
}

# calls_for <check> <path>
calls_for() {
  local check=$1 path=$2 other
  [[ $path =~ ${harness[$check]} ]] && return 0
  feeds_none "$path" && return 1
  for other in "${checks[@]}"; do
    [[ $other != "$check" && $path =~ ${harness[$other]} ]] && return 1
  done
  return 0
}

mapfile -t changed < <(
  git diff --name-only --no-renames "$since" ${rev:+"$rev"} --
  [[ -n $rev ]] || git ls-files --others --exclude-standard
)

echo "since $since"
for check in "${checks[@]}"; do
  hit=()
  for path in "${changed[@]}"; do
    if calls_for "$check" "$path"; then
      hit+=("$path")
    fi
  done
  if ((${#hit[@]} == 0)); then
    printf '%-13s no\n' "$check"
    continue
  fi
  more=""
  if ((${#hit[@]} > 3)); then
    more=" and $((${#hit[@]} - 3)) more"
  fi
  printf '%-13s yes  %s%s\n' "$check" "${hit[*]:0:3}" "$more"
done

# A Block with no floor stops the release. Its card would show no speed, and no regression gate
# would hold it.
if [[ -n $rev ]]; then
  mapfile -t ids < <(git ls-tree -d --name-only "$rev" blocks/ | sed 's|^blocks/||')
  floors=$(git show "$rev:scripts/block-speed-floors" 2>/dev/null || true)
  waiting=$(git show "$rev:registry.jsonc" 2>/dev/null | scripts/unlaunched.sh - || true)
else
  ids=()
  for dir in blocks/*/; do
    [[ -d $dir ]] && ids+=("$(basename "$dir")")
  done
  floors=$(cat scripts/block-speed-floors 2>/dev/null || true)
  waiting=$(scripts/unlaunched.sh)
fi
missing=()
for id in "${ids[@]}"; do
  if grep -qxF "$id" <<<"$waiting"; then continue; fi
  awk -v id="$id" '$1 == id && NF >= 2 { found = 1 } END { exit !found }' <<<"$floors" ||
    missing+=("$id")
done
if ((${#missing[@]})); then
  echo "scripts/release-checks.sh: no speed floor for $(printf '%s, ' "${missing[@]}" | sed 's/, $//') in scripts/block-speed-floors. Run the block timing workflow on main on two days with gh workflow run block-timing.yml -R orbefab/orbe --ref main, add each floor as that file's header says, and merge it before the tag." >&2
  exit 1
fi
