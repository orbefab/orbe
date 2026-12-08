#!/usr/bin/env bash
# Builds the viewer page, orbe-wasm's package and this repo's registry, then drives the page in
# `?block=` mode in headless Chromium. One Block per runtime opens in the Worker, plays, and shows
# what it does: nano-button-led (AVR) lights @led1 while its button is held, devkitc-button-led
# (ESP32-S3) turns @board.led from red to green on a press, and devkitc-wifi-mqtt-relay (ESP32-S3
# on the network) prints its DHCP lease and the relay state it took from MQTT.
# The package and the registry go to .scratch/wasm/pkg and .scratch/wasm/registry, where the
# page's dev and preview servers serve them. Needs what scripts/wasm.sh needs, Node 24, pnpm,
# cargo and a Chromium, found as check-viewer-e2e.sh finds it. It installs nothing.
# scripts/check.sh web runs this. Pass `--renders <dir>` to also save screenshots there.
# `--shard N/M` runs that Playwright shard. An unknown argument is an error.
set -euo pipefail
cd "$(dirname "$0")/.."
shard=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --renders)
      if [[ $# -lt 2 || -z ${2:-} || ${2:-} == --* ]]; then
        echo "check-block: --renders needs a directory" >&2
        exit 2
      fi
      export ORBE_RENDERS=$2
      shift 2
      ;;
    --shard)
      if [[ $# -lt 2 || ! ${2:-} =~ ^[1-9][0-9]*/[1-9][0-9]*$ ]]; then
        echo "check-block: --shard needs N/M, such as 1/2" >&2
        exit 2
      fi
      shard_n=${2%/*}
      shard_m=${2#*/}
      if ((shard_n > shard_m)); then
        echo "check-block: --shard $2 is out of range" >&2
        exit 2
      fi
      shard=$2
      shift 2
      ;;
    *)
      echo "check-block: unknown argument $1" >&2
      exit 2
      ;;
  esac
done
scripts/need-node-deps.sh scripts/check-block.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/check-block.sh" "scripts/check-block.sh $*"
pnpm --filter @orbe/viewer-page build >/dev/null
scripts/wasm.sh .scratch/wasm/pkg
cargo build -p orbe --locked
target=$(cargo metadata --format-version 1 --no-deps |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
rm -rf .scratch/wasm/registry
"$target/debug/orbe" registry build . .scratch/wasm/registry >/dev/null
export ORBE_E2E=block
if [[ -n $shard ]]; then
  pnpm exec playwright test --shard="$shard" 7>&- 9>&-
else
  pnpm exec playwright test 7>&- 9>&-
fi
