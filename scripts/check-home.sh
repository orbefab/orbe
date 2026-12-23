#!/usr/bin/env bash
# Checks the home page, apps/home: its type check, its build, and its browser tests in headless
# Chromium on that build, on `vite preview`. It needs Node 24, pnpm, the repo's Node dependencies and
# a Chromium found as check-viewer-e2e.sh finds it. It installs nothing.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -gt 0 ]]; then
  echo "scripts/check-home.sh: unknown argument $1" >&2
  exit 2
fi

scripts/need-node-deps.sh scripts/check-home.sh
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
# shellcheck source=scripts/site-port.sh
source scripts/site-port.sh
check_lock "scripts/check-home.sh" "scripts/check-home.sh" build
pnpm --filter @orbe/home build
# The build writes the route tree the type check reads.
pnpm --filter @orbe/home typecheck
check_lock_release_slot
check_lock_browser "scripts/check-home.sh"
export ORBE_E2E=home
with_fresh_ports ORBE_HOME_PORT -- nice -n 10 pnpm exec playwright test 4>&- 7>&- 9>&-
