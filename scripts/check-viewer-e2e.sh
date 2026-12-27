#!/usr/bin/env bash
# Builds the viewer page, orbe-wasm's package and this repo's registry, then drives the page
# with no session token in headless Chromium. That page runs nano-button-led: presses and
# releases, the top view, hover and the glow. The package and the registry go to
# .scratch/wasm/pkg and .scratch/wasm/registry, where the page's dev and preview servers
# serve them. Needs what scripts/wasm.sh needs, Node 24, pnpm, cargo and a Chromium. It
# installs no browser. It uses the Chromium Playwright expects under ~/.cache/ms-playwright,
# or ORBE_CHROMIUM. Pass `--renders <dir>` to also save screenshots there. `--shard N/M`
# runs that Playwright shard. `--no-build` drives the page, package and registry already
# there, as CI's viewer jobs do with the ones its build jobs made. An unknown argument is an
# error. It builds in a build slot and drives the browser as a light job, one suite at a time, on
# a free port unless ORBE_VIEWER_PORT is set. scripts/check.sh viewer runs this with no shard.
# check-viewer.sh does not run it, so that script needs no browser.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/e2e-args.sh
source scripts/e2e-args.sh
parse_e2e_args check-viewer-e2e "$@"
scripts/need-node-deps.sh scripts/check-viewer-e2e.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
# shellcheck source=scripts/site-port.sh
source scripts/site-port.sh
if [[ $no_build -eq 1 ]]; then
  check_lock "scripts/check-viewer-e2e.sh" "scripts/check-viewer-e2e.sh $*" light
else
  check_lock "scripts/check-viewer-e2e.sh" "scripts/check-viewer-e2e.sh $*" build
  pnpm --filter @orbe/viewer-page build >/dev/null
  scripts/wasm.sh .scratch/wasm/pkg
  cargo build -p orbe -p orbe-registry --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  rm -rf .scratch/wasm/registry
  "$target/debug/registry" . .scratch/wasm/registry >/dev/null
fi
check_lock_browser "scripts/check-viewer-e2e.sh"
export ORBE_E2E=viewer
run=(nice -n 10 pnpm exec playwright test ${shard:+"--shard=$shard"})
# A port the caller set, or that of the slot an outer job holds, is this run's own.
if [[ -n ${ORBE_VIEWER_PORT:-} ]]; then
  "${run[@]}" 4>&- 7>&- 9>&-
else
  with_fresh_ports ORBE_VIEWER_PORT -- "${run[@]}" 4>&- 7>&- 9>&-
fi
