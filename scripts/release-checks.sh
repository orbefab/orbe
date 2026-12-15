#!/usr/bin/env bash
# Prints which by-hand release checks a release needs, from what changed since the newest tag
# vX.Y.Z. CI on main covers every other check.
#
# usage: scripts/release-checks.sh [--since <tag>] [<rev>]
#
# <rev> is the commit to release, such as origin/main. Without it the script reads the working
# tree. --since <tag> compares against that tag instead of the newest, to check a past release.
# It prints one line per check, `<check> yes` with the first changed paths that call for it, or
# `<check> no`. A path under a tests/ or e2e/ folder, or a Markdown file, builds nothing these
# checks run, so it calls for none of them, except the speed check's own packages/wasm/tests/
# and the replay test itself, packages/net/tests/induction.rs and packages/net/tests/common/.
#
#   speed         scripts/check-speed.sh and scripts/run-hashes.sh --time. They time orbe-run
#                 and orbe-wasm and play Blocks through packages/viewer. So any of these calls
#                 for it: packages/engine and the crates it builds from, packages/cores,
#                 packages/socs, packages/mcu, packages/model, packages/net, packages/crypto and
#                 packages/scratch; packages/scene, which resolves the netlists both time;
#                 packages/session and packages/wasm, which orbe-wasm adds; packages/viewer and
#                 apps/viewer; Cargo.toml, Cargo.lock and rust-toolchain.toml, which change what
#                 all of it compiles to; scripts/wasm.sh, which builds the package; and the
#                 checks themselves, scripts/check-speed.sh, scripts/run-hashes.sh and
#                 scripts/block-speed-floors. packages/registry, cad, brand and asset-step run in
#                 neither timing.
#   esp32s3-diff  scripts/diff-esp32s3.sh. It boots stock ESP32-S3 apps in orbe-run and compares
#                 their serial output. So the chip crate packages/socs/espressif, its CPU core
#                 packages/cores/xtensa, the engine's hookup of that chip
#                 packages/engine/src/mcu/esp32s3.rs, and the check's own two scripts call for it.
#   replay        the WPA2-PSK replay test, `cargo nextest run -p orbe-net --test induction`. It
#                 builds from packages/net, packages/crypto and packages/model, the radio frames
#                 included, and packages/engine/scripts/blobs.sh fetches its capture. A change to
#                 one of those calls for it. A chip's own radio code is not in that build.
#   macbook       the release check on an Apple silicon Mac. The Release workflow already builds
#                 the macOS archive on a hosted macOS runner and runs scripts/check-release.sh
#                 on it there, with `show --no-browser`. So only what that run does not reach
#                 calls for a Mac. That is the installer, scripts/install.sh; the `open_browser`
#                 function, found by `git grep 'fn open_browser'` under apps/ and packages/; and
#                 macOS-only code, each Rust item `git grep -E 'target_os *= *"macos"|target_vendor
#                 *= *"apple"'` finds in Rust under apps/ and packages/ outside tests/, from the
#                 matching line to the close of the item or block it opens. Code that moved
#                 within its file but did not change does not call for a Mac.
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
    echo "scripts/release-checks.sh: no release tag vX.Y.Z" >&2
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

speed=(
  packages/engine packages/cores packages/socs packages/mcu packages/model packages/net
  packages/crypto packages/scratch packages/scene packages/session packages/wasm
  packages/viewer apps/viewer Cargo.toml Cargo.lock rust-toolchain.toml scripts/wasm.sh
  scripts/check-speed.sh scripts/run-hashes.sh scripts/block-speed-floors
)
esp32s3=(
  packages/socs/espressif packages/cores/xtensa packages/engine/src/mcu/esp32s3.rs
  scripts/diff-esp32s3.sh scripts/diff_esp32s3.py
)
replay=(packages/net packages/crypto packages/model packages/engine/scripts/blobs.sh)
installer=(scripts/install.sh)

# report <check> <harness> <path>...: prints `<check> yes` and the first changed paths under
# those given, or `<check> no`. A test or a Markdown file builds nothing a check runs, so a
# path under a tests/ or e2e/ folder, or one ending in .md, does not count, unless it matches
# the regex <harness>, the check's own test.
report() {
  local check=$1 harness=$2 path more
  shift 2
  local -a hit=()
  while IFS= read -r path; do
    if [[ $path =~ (^|/)(tests|e2e)/ || $path == *.md ]] && ! [[ -n $harness && $path =~ $harness ]]; then
      continue
    fi
    hit+=("$path")
  done < <(git diff --name-only --no-renames "$since" ${rev:+"$rev"} -- "$@")
  if ((${#hit[@]} == 0)); then
    printf '%-13s no\n' "$check"
    return
  fi
  more=""
  if ((${#hit[@]} > 3)); then
    more=" and $((${#hit[@]} - 3)) more"
  fi
  printf '%-13s yes  %s%s\n' "$check" "${hit[*]:0:3}" "$more"
}

# guarded <commit or empty> <pattern>: for each Rust line under apps/ and packages/ that matches,
# its file and the lines from it to the close of the item or block it opens.
guarded() {
  local at=$1 pattern=$2 file
  local -a found
  if [[ -n $at ]]; then
    mapfile -t found < <(git grep -l -E "$pattern" "$at" -- 'apps/*.rs' 'packages/*.rs' | sed "s|^$at:||" | grep -v '/tests/')
  else
    mapfile -t found < <(git grep -l -E "$pattern" -- 'apps/*.rs' 'packages/*.rs' | grep -v '/tests/')
  fi
  for file in "${found[@]}"; do
    echo "== $file"
    if [[ -n $at ]]; then
      git show "$at:$file"
    else
      cat "$file"
    fi | awk -v pattern="$pattern" '
      # From a matching line, print until the braces it opens close again, or until a line
      # ends with ";" outside any brace, which ends an item with no body. 400 lines at most.
      !on && $0 ~ pattern { on = 1; depth = 0; opened = 0; count = 0 }
      on {
        print
        count++
        line = $0
        sub(/\/\/.*/, "", line)
        opens = gsub(/\{/, "{", line)
        closes = gsub(/\}/, "}", line)
        depth += opens - closes
        if (opens > 0) opened = 1
        if ((opened && depth <= 0) || (!opened && line ~ /;[[:space:]]*$/) || count >= 400) on = 0
      }'
  done
}

macos_pattern='target_os *= *"macos"|target_vendor *= *"apple"'
browser_pattern='fn open_browser'

echo "since $since"
report speed '^packages/wasm/tests/' "${speed[@]}"
report esp32s3-diff '' "${esp32s3[@]}"
report replay '^packages/net/tests/(induction\.rs|common/)' "${replay[@]}"

why=()
if ! git diff --quiet "$since" ${rev:+"$rev"} -- "${installer[@]}"; then
  why+=("the installer")
fi
if [[ $(guarded "$since" "$browser_pattern") != "$(guarded "$rev" "$browser_pattern")" ]]; then
  why+=("the browser opening")
fi
if [[ $(guarded "$since" "$macos_pattern") != "$(guarded "$rev" "$macos_pattern")" ]]; then
  why+=("macOS-only code")
fi
if ((${#why[@]} == 0)); then
  printf '%-13s no\n' macbook
else
  list=${why[0]}
  for ((i = 1; i < ${#why[@]}; i++)); do
    list+=", ${why[i]}"
  done
  printf '%-13s yes  %s changed\n' macbook "$list"
fi
