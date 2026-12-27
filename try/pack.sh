#!/usr/bin/env bash
# Puts the trial's pages, its circuits and orbe-wasm into one folder that `python3 -m http.server` serves.
# usage: try/pack.sh <out> <orbe binary> <orbe-wasm folder>, after `pnpm --filter @orbe/viewer-page build`
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1 orbe=$2 wasm=$3
export DO_NOT_TRACK=1 ORBE_NO_COUNT=1
src=$(mktemp -d)
trap 'rm -rf "$src"' EXIT
mkdir "$src/parts" "$src/blocks"
for id in $(python3 -I try/used.py parts try/blocks/{level,level-button,reach}/scene.jsonc); do cp -r "parts/$id" "$src/parts/"; done
rm -rf "$out" && mkdir -p "$out/guides"
for block in level level-button reach; do
  cp -r "try/blocks/$block" "$src/blocks/"
  mv "$src/blocks/$block/guide.json" "$out/guides/$block.json"
  rm "$src/blocks/$block/guide.jsonc"
done
echo '{ "format": 1, "name": "@orbefab", "homepage": "https://orbefab.com/orbe" }' > "$src/registry.jsonc"
"$orbe" registry build "$src" "$out/registry" | tail -n 3
cp -r apps/viewer/dist/. "$out/" && cp -r "$wasm" "$out/orbe-wasm"
du -sh "$out"
