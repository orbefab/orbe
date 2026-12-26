#!/usr/bin/env bash
# Builds orbe from this tree and opens one of the boards here in the live page.
# usage: try/start.sh [thermistor/strip | thermistor/perf | thermistor/strip-mistake | devboard/scene | devboard/repaired]
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$PWD
which=${1:-thermistor/strip}
export DO_NOT_TRACK=1 ORBE_NO_COUNT=1 CARGO_TARGET_DIR="$repo/.scratch/target"
export ORBE_REGISTRY="file://$repo/.scratch/registry/{name}.json"
orbe=$CARGO_TARGET_DIR/debug/orbe
[[ -f "try/$which.jsonc" ]] || { sed -n 3p try/start.sh >&2; exit 2; }
pnpm install --frozen-lockfile
pnpm --filter @orbe/viewer-page build
cargo build -p orbe --locked
[[ -d .scratch/registry ]] || "$orbe" registry build . .scratch/registry
cd "try/${which%/*}"
if [[ ! -d parts ]]; then
  # shellcheck disable=SC2046
  "$orbe" add $(cat ./*.jsonc | grep -o '"type": "[a-z0-9-]*"' | cut -d'"' -f4 | sort -u)
fi
"$orbe" lint "${which##*/}.jsonc" || true
"$orbe" open "${which##*/}.jsonc" --headed
"$orbe" play
echo "Press U in the page to turn the board over. $orbe set temperature 40 lights the thermistor's LED."
