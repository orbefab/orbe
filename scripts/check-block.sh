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
# `--shard N/M` runs that Playwright shard. `--no-build` drives the page, package and registry
# already there. An unknown argument is an error. It builds in a build slot and drives the
# browser as a light job, one suite at a time, on a free port unless ORBE_VIEWER_PORT is set.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/e2e-args.sh
source scripts/e2e-args.sh
parse_e2e_args check-block "$@"
scripts/need-node-deps.sh scripts/check-block.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
# shellcheck source=scripts/site-port.sh
source scripts/site-port.sh
if [[ $no_build -eq 1 ]]; then
  check_lock "scripts/check-block.sh" "scripts/check-block.sh $*" light
else
  check_lock "scripts/check-block.sh" "scripts/check-block.sh $*" build
  pnpm --filter @orbe/viewer-page build >/dev/null
  scripts/wasm.sh .scratch/wasm/pkg
  cargo build -p orbe -p orbe-registry --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  rm -rf .scratch/wasm/registry
  "$target/debug/registry" . .scratch/wasm/registry >/dev/null
fi
check_lock_browser "scripts/check-block.sh"
export ORBE_E2E=block
run=(nice -n 10 pnpm exec playwright test ${shard:+"--shard=$shard"})
# A port the caller set, or that of the slot an outer job holds, is this run's own.
if [[ -n ${ORBE_VIEWER_PORT:-} ]]; then
  "${run[@]}" 4>&- 7>&- 9>&-
else
  with_fresh_ports ORBE_VIEWER_PORT -- "${run[@]}" 4>&- 7>&- 9>&-
fi
