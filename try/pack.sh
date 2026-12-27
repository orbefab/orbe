#!/usr/bin/env bash
# Puts the trial's pages, its circuits and orbe-wasm into one folder that `python3 -m http.server` serves.
# usage: try/pack.sh <out> <orbe-wasm folder> <boards folder>, after `pnpm --filter @orbe/viewer-page build`
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1 wasm=$2 boards=$3
blocks=(lamp lamp-perf level level-button reach)
rm -rf "$out" && mkdir -p "$out/guides" "$out/stories" "$out/boards"
node try/registry.mjs "$out/registry" "${blocks[@]}"
for block in "${blocks[@]}"; do
  [ -f "try/blocks/$block/guide.json" ] && cp "try/blocks/$block/guide.json" "$out/guides/$block.json"
  # The words stand beside the scene as JSON with comments, and the page reads plain JSON.
  [ -f "try/blocks/$block/try.jsonc" ] && sed -E 's@^\s*//.*@@; s@,(\s*)$@,\1@' "try/blocks/$block/try.jsonc" > "$out/stories/$block.json" && node -e 'JSON.parse(require("fs").readFileSync(process.argv[1],"utf8"))' "$out/stories/$block.json"
done
cp "$boards/look-perf-30x20.glb" "$out/boards/"
cp -r apps/viewer/dist/. "$out/" && cp -r "$wasm" "$out/orbe-wasm"
du -sh "$out"
