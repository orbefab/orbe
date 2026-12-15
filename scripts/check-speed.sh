#!/usr/bin/env bash
# Checks that every AVR Block of this repo's registry plays live in a browser, and that each
# test scene speed.mjs names in SCENES plays at its own bar in the Worker. An id that
# starts with devkitc- is not timed here and is not held to the Worker bar. scripts/run-hashes.sh
# --time times every Block, those included. It runs packages/wasm/tests/speed.mjs, which plays
# each AVR Block in orbe-wasm's worker.js in headless Chromium, 5 times interleaved, and fails
# when a dedicated Worker median misses its bar (1.5x real time) or exceeds its 5 s first-picture
# budget. An EXEMPT entry with since, floor and why waives the 1.5x bar and fails when the median
# is more than 20% below that Block's measured floor. An entry with only firstPicture waives the
# 5 s budget, needs no floor, and leaves the Block on the 1.5x bar. knob-dial also runs on the
# main thread at 4x CPU throttle and fails more than 20% below its own floor. A 1.25x alarm used
# to watch that thread for every AVR Block and did not fail the check. It watched play rate on the
# page thread. knob-dial was the Block under the line.
# docs/wasm.md#speed says how it measures and states the speed tiers.
#
# Usage: scripts/check-speed.sh [--profile BLOCK] [PKG_DIR REGISTRY_DIR]
#
# With no directories it builds the package with scripts/wasm.sh and the registry with
# `orbe registry build` under .scratch/speed, and removes them after. scripts/check.sh full passes
# the ones scripts/check-wasm.sh built. `--profile BLOCK` instead records a CPU profile of one run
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
    trap 'rm -rf "$scratch"' EXIT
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
