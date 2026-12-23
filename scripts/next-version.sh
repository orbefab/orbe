#!/usr/bin/env bash
# Lists what changed since the newest tag vX.Y.Z, so the maintainer can pick the next version.
# It names no version. docs/decisions.md#releases-dec-16-2026 says which number a release takes.
#
# usage: scripts/next-version.sh [--since <tag>] [<rev>]
#
# It prints, each when something is in it:
#
#   - the parts and the Blocks added, changed and removed,
#   - the other things that ship, each crate, app or path with its count of changed files,
#   - a count of the paths that ship nothing a user runs or reads (the list below),
#   - each format line that changed: `pub const PART_FORMATS` and `pub const SCENE_FORMATS` in
#     packages/scene/src/model.rs, `pub const VERSIONS` in packages/engine/src/netlist.rs,
#     `pub const FORMAT_VERSION` in packages/engine/src/run_folder/mod.rs and `pub const FORMAT`
#     in packages/registry/src/lib.rs.
#
# A path ships nothing when it is one of these.
#
#   1. docs/, .agents/ and .claude/.
#   2. .github/, but for .github/workflows/release.yml, which builds the release archives.
#   3. apps/site/ and apps/home/. No release holds the two sites.
#   4. Outside any src/ folder, Markdown, but for apps/orbe/skills/, which orbe compiles in, and
#      skills/, parts/ and blocks/, which ship.
#   5. Outside any src/ folder, tests: an e2e/ folder, scripts/*.test.sh, and anything in a
#      crate's own tests/ folder, which only a test build reads.
#   6. A by-hand release check's harness, as scripts/release-checks.sh names them, the speed
#      tools it lists, and this script and that one.
#
# <rev> is the commit to compare, such as origin/main. Without it the script reads the working
# tree, untracked files included. --since <tag> compares against that tag instead of the newest.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/next-version.sh [--since <tag>] [<rev>]" >&2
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

# ships_nothing <path>: whether the path is on the list in the header.
ships_nothing() {
  case $1 in
    .github/workflows/release.yml | apps/orbe/skills/* | skills/* | parts/* | blocks/*) return 1 ;;
    docs/* | .agents/* | .claude/* | .github/* | apps/site/* | apps/home/*) return 0 ;;
    scripts/check-speed.sh | scripts/run-hashes.sh | scripts/block-speed-floors) return 0 ;;
    scripts/block-timing.sh) return 0 ;;
    scripts/diff-esp32s3.sh | scripts/diff_esp32s3.py | scripts/check-release.sh) return 0 ;;
    scripts/next-version.sh | scripts/release-checks.sh) return 0 ;;
    packages/wasm/tests/* | packages/net/tests/*) return 0 ;;
    */src/*) return 1 ;;
    *.md | e2e/* | */e2e/* | scripts/*.test.sh | apps/*/tests/* | packages/*/tests/*) return 0 ;;
  esac
  return 1
}

# what <path>: the crate or app a path belongs to, or the path itself.
what() {
  case $1 in
    packages/cores/*/* | packages/socs/*/* | packages/engine/device-check/*)
      echo "$1" | cut -d/ -f1-3
      ;;
    packages/*/* | apps/*/*) echo "$1" | cut -d/ -f1-2 ;;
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

# has <commit or empty> <path>: whether the file is at that commit, or in the working tree.
has() {
  if [[ -n $1 ]]; then
    git cat-file -e "$1:$2" 2>/dev/null
  else
    [[ -f $2 ]]
  fi
}

formats() {
  show "$1" packages/scene/src/model.rs | grep -E '^pub const (PART|SCENE)_FORMATS:' || true
  show "$1" packages/engine/src/netlist.rs | grep -E '^pub const VERSIONS:' || true
  show "$1" packages/engine/src/run_folder/mod.rs | grep -E '^pub const FORMAT_VERSION:' || true
  show "$1" packages/registry/src/lib.rs | grep -E '^pub const FORMAT:' || true
}

# list <title> <name>...: one line naming each, when there is any.
list() {
  local title=$1
  shift
  (($# > 0)) || return 0
  printf '%s (%d): %s\n' "$title" "$#" "$(printf '%s\n' "$@" | sort | paste -sd' ')"
}

mapfile -t changed < <(
  git diff --name-only --no-renames "$since" ${rev:+"$rev"} --
  [[ -n $rev ]] || git ls-files --others --exclude-standard
)

declare -A items=()
groups=()
quiet=0
for path in "${changed[@]}"; do
  case $path in
    parts/*/* | blocks/*/*)
      items[$(echo "$path" | cut -d/ -f1-2)]=1
      ;;
    *)
      if ships_nothing "$path"; then
        quiet=$((quiet + 1))
      else
        groups+=("$(what "$path")")
      fi
      ;;
  esac
done

echo "Since $since, in ${rev:-the working tree}:"
if ((${#changed[@]} == 0)); then
  echo "Nothing changed."
  exit 0
fi
for kind in parts blocks; do
  file=part.jsonc
  label=Parts
  if [[ $kind == blocks ]]; then
    file=block.jsonc
    label=Blocks
  fi
  added=() edited=() removed=()
  for item in "${!items[@]}"; do
    [[ $item == "$kind"/* ]] || continue
    name=${item#*/}
    if ! has "$since" "$item/$file"; then
      if has "$rev" "$item/$file"; then
        added+=("$name")
      fi
    elif ! has "$rev" "$item/$file"; then
      removed+=("$name")
    else
      edited+=("$name")
    fi
  done
  list "$label added" "${added[@]}"
  list "$label changed" "${edited[@]}"
  list "$label removed" "${removed[@]}"
done
if ((${#groups[@]} > 0)); then
  echo "Other changes that ship:"
  printf '%s\n' "${groups[@]}" | sort | uniq -c | sort -k1,1nr -k2 |
    awk '{ printf "  %s (%d %s)\n", $2, $1, $1 == 1 ? "file" : "files" }' |
    awk 'NR <= 30 { print } NR > 30 { more++ } END { if (more) printf "  and %d more\n", more }'
fi
if ((quiet > 0)); then
  echo "Paths that ship nothing: $quiet"
fi
was=$(formats "$since")
now=$(formats "$rev")
if [[ $was != "$now" ]]; then
  echo "Formats changed:"
  diff <(printf '%s\n' "$was") <(printf '%s\n' "$now") | sed -n 's/^< /  was /p; s/^> /  now /p' || true
fi
