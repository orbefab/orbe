#!/usr/bin/env bash
# Builds the viewer page, builds orbe with the page in it, then drives five live headed sessions
# in headless Chromium. The first is the first target: play, hold @btn1, see @led1 lit as
# `orbe get` reads it, close. It also holds `orbe render`'s picture to the page's, there and
# on the knob-dial Block. The second is the light divider: move the light slider, read the
# new light on the next frame and the divider voltage with `orbe get`. The third is a Nano
# reading a potentiometer: turn it with its slider and with `orbe set`, and see the knob turn
# and the LED follow. The fourth is a round touch panel on an ESP32-S3: tap, hold and drag on
# its glass, and read the points the firmware prints. The fifth is the knob-dial Block: drag its
# ring a quarter turn clockwise and half a turn back, see the session turn @knob.detents and the
# dial show its value, and tap its glass. Needs Node 24, pnpm, cargo and a Chromium,
# found as check-viewer-e2e.sh finds it. It never opens a desktop browser. Pass
# `--renders <dir>` to also save screenshots there. `--suite <name>`, which can repeat, runs
# only those of headed, world, knob, touch and dial, in that order. An unknown argument is an
# error. It runs the orbe cargo just built. cargo metadata names that target directory, so
# CARGO_TARGET_DIR is the binary under test. `--no-build` builds nothing and runs ORBE, an orbe
# built with the viewer page in it, as CI's Block browser jobs do with the one its orbe build
# made. It builds in a build slot and drives the browser as a light job, one suite at
# a time. scripts/check.sh web runs this.
set -euo pipefail
cd "$(dirname "$0")/.."
usage="Usage: scripts/check-headed.sh [--renders <dir>] [--suite <name>]... [--no-build]"
label=$*
suites=()
no_build=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --renders)
      if [[ $# -lt 2 || -z ${2:-} || ${2:-} == --* ]]; then
        echo "check-headed: --renders needs a directory" >&2
        exit 2
      fi
      export ORBE_RENDERS=$2
      shift 2
      ;;
    --suite)
      case ${2:-} in
        headed | world | knob | touch | dial) suites+=("$2") ;;
        *)
          echo "check-headed: --suite needs headed, world, knob, touch or dial" >&2
          exit 2
          ;;
      esac
      shift 2
      ;;
    --no-build)
      no_build=1
      shift
      ;;
    *)
      echo "check-headed: unknown argument $1" >&2
      exit 2
      ;;
  esac
done
scripts/need-node-deps.sh scripts/check-headed.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
if [[ $no_build -eq 0 ]]; then
  check_lock "scripts/check-headed.sh" "scripts/check-headed.sh $label" build
  pnpm --filter @orbe/viewer-page build >/dev/null
  cargo build -p orbe --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  orbe=$target/debug/orbe
else
  check_lock "scripts/check-headed.sh" "scripts/check-headed.sh $label" light
  orbe=${ORBE:-}
fi
if [[ -z $orbe || ! -e $orbe ]]; then
  echo "No orbe at $orbe. $usage" >&2
  exit 2
fi
export ORBE=$orbe
check_lock_browser "scripts/check-headed.sh"
for suite in headed world knob touch dial; do
  if [[ ${#suites[@]} -gt 0 && " ${suites[*]} " != *" $suite "* ]]; then
    continue
  fi
  export ORBE_E2E=$suite
  nice -n 10 pnpm exec playwright test 4>&- 7>&- 9>&-
done
