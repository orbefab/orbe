#!/usr/bin/env bash
# Puts the trial's pages, the guides, `check.mjs`, `judge.mjs` and orbe-wasm into one folder that
# `python3 -m http.server` serves. With `--wishes` the page opens the three wishes of try/wishes, each
# made in two ways.
# usage: try/pack.sh <out> <orbe-wasm folder> [--wishes], after `pnpm --filter @orbe/viewer-page build`
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1 wasm=$2
rm -rf "$out" && mkdir -p "$out"
shown=
[[ ${3:-} == --wishes ]] && shown=+
node try/registry.mjs "$out" "level$shown" level-button+ "lamp$shown"
cp try/{add-project.py,judge.mjs,senses.jsonc,guide-ready.md,guide-own.md} "$out/"
cp try/in-scene-readme.txt "$out/README.txt"
cp -r apps/viewer/dist/. "$out/" && cp -r "$wasm" "$out/orbe-wasm"
[[ -f "$out/orbe-wasm/esp32s3_rev0_rom.elf" ]] || cp packages/scene/rom/esp32s3_rev0_rom.elf "$out/orbe-wasm/"
esbuild=(node_modules/.pnpm/esbuild@*/node_modules/esbuild/bin/esbuild)
"${esbuild[0]}" try/check.ts --bundle --minify --platform=node --format=esm --alias:three="$PWD/packages/viewer/node_modules/three/build/three.module.js" --log-level=warning --outfile="$out/check.mjs"
if [[ -n $shown ]]; then
  made=$(mktemp -d)
  trap 'rm -rf "$made"' EXIT
  while IFS=: read -r wish title; do
    for way in ready own; do
      node try/wish.mjs "$wish" "try/wishes/$wish/things-$way.jsonc" "$made/$wish-$way"
      python3 "$out/add-project.py" "$made/$wish-$way" "$title, $([[ $way == own ]] && echo "of simple shapes" || echo "ready-made")"
    done
  done <<<$'parking:Parking helper\nnight-lamp:Night lamp\nmailbox:Mailbox'
fi
du -sh "$out"
