#!/usr/bin/env bash
# Prints the version the next release takes, after the newest tag vX.Y.Z.
#
# usage: scripts/next-version.sh [--runs] [--since <tag>] [<rev>]
#
# The release is a patch, X.Y.(Z+1), only when every path that changed since that tag is on the
# list below, of paths that ship nothing a user runs or reads. Otherwise it is a minor,
# X.(Y+1).0. A path nobody listed makes a minor too. Stdout is the version alone. Stderr names
# what changed, grouped by part, Block, crate or app, so the releaser can read each change and
# take a patch by hand, as the release skill says.
#
#   1. docs/, .agents/ and .claude/.
#   2. .github/, but for .github/workflows/release.yml, which builds the release archives.
#   3. apps/site/. The site deploys from main on every push, not with a release.
#   4. Outside any src/ folder, Markdown, but for apps/orbe/skills/, which orbe compiles in, and
#      skills/, parts/ and blocks/, which ship.
#   5. Outside any src/ folder, tests: an e2e/ folder, scripts/*.test.sh, and anything in a
#      crate's own tests/ folder, which only a test build reads.
#   6. A by-hand release check's harness, as scripts/release-checks.sh names them, and this
#      script and that one.
#
# A format version that changed is named first. These are the lines `pub const PART_FORMATS`
# and `pub const SCENE_FORMATS` in packages/scene/src/model.rs, `pub const VERSIONS` in
# packages/engine/src/netlist.rs, `pub const FORMAT_VERSION` in
# packages/engine/src/run_folder/mod.rs and `pub const FORMAT` in packages/registry/src/lib.rs.
# The registry names this version on a part in a format no tag reads, so that release can never
# take a patch.
#
# --runs, with a minor and no format change, also compares every line of scripts/run-hashes.sh
# at the tag and at <rev>, through scripts/main-baseline.sh, which caches them per commit. A run
# that differs, or that only one commit has, is named, and then the release cannot take a patch.
# Equal runs show only that what the runs cover held. A new feature needs no run to change. A
# commit main-baseline.sh has not cached takes about ten minutes under the shared check lock.
#
# <rev> is the commit to compare, such as origin/main. Without it the script reads the working
# tree, untracked files included. --since <tag> compares against that tag instead of the newest.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/next-version.sh [--runs] [--since <tag>] [<rev>]" >&2
  exit 2
}

runs=0
since=""
rev=""
while [[ $# -gt 0 ]]; do
  case $1 in
    --runs)
      runs=1
      shift
      ;;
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
    echo "scripts/next-version.sh: no release tag vX.Y.Z here. Run git fetch --tags and re-run." >&2
    exit 1
  fi
elif ! [[ $since =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || ! git rev-parse -q --verify "refs/tags/$since" >/dev/null; then
  echo "scripts/next-version.sh: $since is not a release tag vX.Y.Z here. Run git fetch --tags and re-run." >&2
  exit 1
fi
if [[ -n $rev ]] && ! git rev-parse -q --verify "${rev}^{commit}" >/dev/null; then
  echo "scripts/next-version.sh: $rev is not a commit here. Run git fetch and re-run." >&2
  exit 1
fi
if ((runs)) && [[ -z $rev ]]; then
  echo "scripts/next-version.sh: --runs needs a commit, such as origin/main" >&2
  exit 2
fi
IFS=. read -r major minor patch <<<"${since#v}"
patch_version="$major.$minor.$((patch + 1))"
minor_version="$major.$((minor + 1)).0"

say() {
  echo "next-version: $*" >&2
}

# ships_nothing <path>: whether the path is on the list in the header.
ships_nothing() {
  case $1 in
    .github/workflows/release.yml | apps/orbe/skills/* | skills/* | parts/* | blocks/*) return 1 ;;
    docs/* | .agents/* | .claude/* | .github/* | apps/site/*) return 0 ;;
    scripts/check-speed.sh | scripts/run-hashes.sh | scripts/block-speed-floors) return 0 ;;
    scripts/diff-esp32s3.sh | scripts/diff_esp32s3.py | scripts/check-release.sh) return 0 ;;
    scripts/next-version.sh | scripts/release-checks.sh) return 0 ;;
    packages/wasm/tests/* | packages/net/tests/*) return 0 ;;
    */src/*) return 1 ;;
    *.md | e2e/* | */e2e/* | scripts/*.test.sh | apps/*/tests/* | packages/*/tests/*) return 0 ;;
  esac
  return 1
}

# what <path>: the part, Block, crate or app a path belongs to, or the path itself.
what() {
  case $1 in
    packages/cores/*/* | packages/socs/*/* | packages/engine/device-check/*)
      echo "$1" | cut -d/ -f1-3
      ;;
    parts/*/* | blocks/*/* | packages/*/* | apps/*/*) echo "$1" | cut -d/ -f1-2 ;;
    *) echo "$1" ;;
  esac
}

# show <commit or empty> <path>: the file at that commit, or in the working tree.
show() {
  if [[ -n $1 ]]; then
    git show "$1:$2" 2>/dev/null || true
  else
    cat "$2" 2>/dev/null || true
  fi
}

formats() {
  show "$1" packages/scene/src/model.rs | grep -E '^pub const (PART|SCENE)_FORMATS:' || true
  show "$1" packages/engine/src/netlist.rs | grep -E '^pub const VERSIONS:' || true
  show "$1" packages/engine/src/run_folder/mod.rs | grep -E '^pub const FORMAT_VERSION:' || true
  show "$1" packages/registry/src/lib.rs | grep -E '^pub const FORMAT:' || true
}

mapfile -t changed < <(
  git diff --name-only --no-renames "$since" ${rev:+"$rev"} --
  [[ -n $rev ]] || git ls-files --others --exclude-standard
)
groups=()
for path in "${changed[@]}"; do
  ships_nothing "$path" || groups+=("$(what "$path")")
done
if ((${#groups[@]} == 0)); then
  say "$patch_version is a patch: ${#changed[@]} paths changed since $since, and each ships nothing"
  echo "$patch_version"
  exit 0
fi

say "$minor_version is a minor, since these changed since $since:"
printf '%s\n' "${groups[@]}" | sort | uniq -c | sort -k1,1nr -k2 |
  awk '{ printf "next-version:   %s (%d %s)\n", $2, $1, $1 == 1 ? "file" : "files" }' |
  awk 'NR <= 30 { print } NR > 30 { more++ } END { if (more) printf "next-version:   and %d more\n", more }' >&2

if ! diff -u --label "$since" --label "${rev:-the working tree}" <(formats "$since") <(formats "$rev") >&2; then
  say "a format version changed (the lines above), so this release cannot take a patch"
elif ((runs)); then
  old=$(scripts/main-baseline.sh "$since")
  new=$(scripts/main-baseline.sh "$rev")
  if cmp -s "$old/run-hashes" "$new/run-hashes"; then
    say "every run gives the same result at $since and $rev. That shows only that what the runs cover held."
  else
    diff -u "$old/run-hashes" "$new/run-hashes" | head -n 40 >&2 || true
    say "a run result changed (the lines above), so this release cannot take a patch"
  fi
else
  say "a patch by hand needs --runs first, as the release skill says"
fi
echo "$minor_version"
