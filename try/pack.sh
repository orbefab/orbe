#!/usr/bin/env bash
# Puts the page, the two builds and orbe-wasm into one folder that `python3 -m http.server` serves.
# usage: try/pack.sh <out> <orbe binary> <orbe-wasm folder>, after `pnpm --filter @orbe/viewer-page build`
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1 orbe=$2 wasm=$3
export DO_NOT_TRACK=1 ORBE_NO_COUNT=1
src=$(mktemp -d)
trap 'rm -rf "$src"' EXIT
# The mistake is the distance bar with its LED's resistor left out.
rm -rf try/blocks/reach-mistake/build && cp -r try/blocks/reach/build try/blocks/reach-mistake/build
ids=$(python3 -I try/used.py parts try/blocks/*/scene.jsonc)
mkdir "$src/parts" && for id in $ids; do cp -r "parts/$id" "$src/parts/"; done
cp -r try/blocks "$src/blocks" && echo '{ "format": 1, "name": "@orbefab", "homepage": "https://orbefab.com/orbe" }' > "$src/registry.jsonc"
rm -rf "$out" && mkdir -p "$out"
"$orbe" registry build "$src" "$out/registry" | tail -n 3
cp -r apps/viewer/dist/. "$out/" && cp -r "$wasm" "$out/orbe-wasm"
mv "$out/index.html" "$out/page.html"
echo '<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0;url=page.html?block=level&look=made&way=together">' > "$out/index.html"
du -sh "$out"
