#!/usr/bin/env bash
# Reports how fast every AVR Block of this repo's registry, and each test scene speed.mjs names
# in SCENES, plays in a browser. It runs packages/wasm/tests/speed.mjs, which plays each one in
# orbe-wasm's worker.js in headless Chromium, 5 times interleaved, and prints each median and
# first-picture time. It holds no Block to a bar, and fails only when a run does. An id that
# starts with devkitc- is not timed here. CI's `block speed` job holds each Block to its floor,
# from its session on the CI runner (scripts/block-timing.sh).
# docs/wasm.md#speed says how it measures.
#
# Usage: scripts/check-speed.sh [--profile BLOCK] [PKG_DIR REGISTRY_DIR]
#
# With no directories it builds the package with scripts/wasm.sh and the registry with
# `orbe registry build` under .scratch/speed, and removes them after. Directories that
# scripts/check-wasm.sh kept can be passed instead. `--profile BLOCK` instead records a CPU profile of one run
# of BLOCK on the main thread at 4x and prints the functions with the most self time.
#
# Outside CI it times as a quiet job of scripts/check-lock.sh, alone on the machine, so run it on
# its own or through scripts/queue.sh --quiet.
#
# Needs Node 24, the repo's Node dependencies and a Chromium, found as check-viewer-e2e.sh finds
# it, and with no directories what scripts/wasm.sh needs. It installs nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v node >/dev/null || ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) >= 24 ? 0 : 1)'; then
  echo "scripts/check-speed.sh: needs node 24 or later. Install it and re-run." >&2
  exit 2
fi
scripts/need-node-deps.sh scripts/check-speed.sh
profile=()
if [[ ${1:-} == --profile ]]; then
  [[ $# -ge 2 ]] || {
    echo "usage: scripts/check-speed.sh [--profile BLOCK] [PKG_DIR REGISTRY_DIR]" >&2
    exit 2
  }
  profile=(--profile "$2")
  shift 2
fi
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
case $# in
  2)
    pkg=$1
    registry=$2
    ;;
  0)
    scratch=.scratch/speed
    rm -rf "$scratch"
    check_lock_on_exit rm -rf "$scratch"
    # The build is a build job; the timing below waits for the machine to itself.
    (
      check_lock "scripts/check-speed.sh" "scripts/check-speed.sh build" build
      scripts/wasm.sh "$scratch/pkg" >/dev/null
      cargo build -q -p orbe --locked
      target=$(cargo metadata --format-version 1 --no-deps |
        sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
      "$target/debug/orbe" registry build . "$scratch/registry" >/dev/null
    )
    pkg=$scratch/pkg
    registry=$scratch/registry
    ;;
  *)
    echo "usage: scripts/check-speed.sh [--profile BLOCK] [PKG_DIR REGISTRY_DIR]" >&2
    exit 2
    ;;
esac
check_lock "scripts/check-speed.sh" "scripts/check-speed.sh $*" quiet
node packages/wasm/tests/speed.mjs "$pkg" "$registry" "${profile[@]}" 7>&- 9>&-
