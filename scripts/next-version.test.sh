#!/usr/bin/env bash
# Proves scripts/next-version.sh lists what changed since a tag and names no version: the parts
# and Blocks added, changed and removed, the other things that ship by crate or app, a count of
# the paths that ship nothing, and each format line that changed. It runs the script in a small
# repo.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo

fail() {
  echo "scripts/next-version.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts"
cp scripts/next-version.sh "$repo/scripts/"

put() {
  mkdir -p "$(dirname "$repo/$1")"
  printf '%s\n' "$2" >"$repo/$1"
}

put packages/scene/src/model.rs 'pub const PART_FORMATS: &[u32] = &[1, 2];
pub const SCENE_FORMATS: &[u32] = &[1];'
put packages/engine/src/netlist.rs 'pub const VERSIONS: &[u64] = &[1];'
put packages/engine/src/run_folder/mod.rs 'pub const FORMAT_VERSION: u64 = 0;'
put packages/registry/src/lib.rs 'pub const FORMAT: u32 = 1;'
put parts/old/part.jsonc '{}'
put parts/kept/part.jsonc '{}'
put blocks/demo/block.jsonc '{}'
put blocks/demo/scene.jsonc '{}'

git -C "$repo" init -q
commit() {
  git -C "$repo" add -A
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
# run <args>...: next-version's output, which must exit 0.
run() {
  (cd "$repo" && scripts/next-version.sh "$@" 2>"$work/stderr") >"$work/out" ||
    fail "next-version $* exited non-zero: $(cat "$work/stderr")"
}
said() {
  grep -qxF -- "$1" "$work/out" || fail "it did not print the line '$1': $(cat "$work/out")"
}
not_said() {
  if grep -qF -- "$1" "$work/out"; then
    fail "it printed $1: $(cat "$work/out")"
  fi
}

c0=$(commit base)
set +e
(cd "$repo" && scripts/next-version.sh >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "no release tag exited $code, not 1"
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.2.3 -m v1.2.3
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.1.0 -m v1.1.0 "$c0"

# Nothing changed.
run "$c0"
said "Since v1.2.3, in $c0:"
said "Nothing changed."

# Parts and Blocks added, changed and removed, other things by crate or app, and the paths
# that ship nothing counted.
git -C "$repo" rm -q parts/old/part.jsonc
put parts/kept/part.jsonc '{ "title": "Kept" }'
put parts/new-a/part.jsonc '{}'
put parts/new-b/part.jsonc '{}'
put blocks/demo/scene.jsonc '{ "parts": {} }'
put blocks/fresh/block.jsonc '{}'
put packages/socs/espressif/src/s3/usb.rs changed
put packages/socs/espressif/src/s3/mod.rs changed
put packages/engine/src/solve.rs changed
put apps/orbe/src/main.rs changed
put docs/a.md changed
put packages/engine/tests/solve.rs changed
put .github/workflows/ci.yml changed
rev=$(commit change)
run "$rev"
said "Since v1.2.3, in $rev:"
said "Parts added (2): new-a new-b"
said "Parts changed (1): kept"
said "Parts removed (1): old"
said "Blocks added (1): fresh"
said "Blocks changed (1): demo"
said "Other changes that ship:"
said "  packages/socs/espressif (2 files)"
said "  packages/engine (1 file)"
said "  apps/orbe (1 file)"
said "Paths that ship nothing: 3"
not_said "Formats changed"
not_said "patch"
not_said "minor"
not_said "1.3.0"
not_said "1.2.4"

# --since compares against that tag.
run --since v1.1.0 "$rev"
said "Since v1.1.0, in $rev:"

# A format line that changed is named, with what it was and what it is.
git -C "$repo" reset -q --hard "$c0"
put packages/scene/src/model.rs 'pub const PART_FORMATS: &[u32] = &[1, 2, 3];
pub const SCENE_FORMATS: &[u32] = &[1];'
rev=$(commit format)
run "$rev"
said "Formats changed:"
said "  was pub const PART_FORMATS: &[u32] = &[1, 2];"
said "  now pub const PART_FORMATS: &[u32] = &[1, 2, 3];"

# Without a commit it reads the working tree, untracked files included.
git -C "$repo" reset -q --hard "$c0"
put parts/untracked/part.jsonc '{}'
run
said "Since v1.2.3, in the working tree:"
said "Parts added (1): untracked"
git -C "$repo" clean -q -fd

set +e
(cd "$repo" && scripts/next-version.sh --since v9.9.9 >/dev/null 2>&1)
code=$?
(cd "$repo" && scripts/next-version.sh --runs >/dev/null 2>&1)
runs=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown --since tag exited $code, not 1"
[[ $runs -eq 2 ]] || fail "an unknown flag exited $runs, not 2"

echo "scripts/next-version.test.sh: ok"
