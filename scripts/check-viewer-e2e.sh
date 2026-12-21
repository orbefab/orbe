#!/usr/bin/env bash
# Builds the viewer page, orbe-wasm's package and this repo's registry, then drives the page
# with no session token in headless Chromium. That page runs nano-button-led: presses and
# releases, the top view, hover and the glow. The package and the registry go to
# .scratch/wasm/pkg and .scratch/wasm/registry, where the page's dev and preview servers
# serve them. Needs what scripts/wasm.sh needs, Node 24, pnpm, cargo and a Chromium. It
# installs no browser. It uses the Chromium Playwright expects under ~/.cache/ms-playwright,
# or ORBE_CHROMIUM. Pass `--renders <dir>` to also save screenshots there. `--shard N/M`
# runs that Playwright shard. `--no-build` drives the page, package and registry already
# there, as CI's viewer jobs do with the ones its web build made. An unknown argument is an
# error. scripts/check.sh viewer runs this with no shard. check-viewer.sh does not run it, so
# that script needs no browser.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/e2e-args.sh
source scripts/e2e-args.sh
parse_e2e_args check-viewer-e2e "$@"
scripts/need-node-deps.sh scripts/check-viewer-e2e.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/check-viewer-e2e.sh" "scripts/check-viewer-e2e.sh $*"
if [[ $no_build -eq 0 ]]; then
  pnpm --filter @orbe/viewer-page build >/dev/null
  scripts/wasm.sh .scratch/wasm/pkg
  cargo build -p orbe --locked
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  rm -rf .scratch/wasm/registry
  "$target/debug/orbe" registry build . .scratch/wasm/registry >/dev/null
fi
export ORBE_E2E=viewer
if [[ -n $shard ]]; then
  pnpm exec playwright test --shard="$shard" 7>&- 9>&-
else
  pnpm exec playwright test 7>&- 9>&-
fi
