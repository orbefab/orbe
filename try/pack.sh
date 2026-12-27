#!/usr/bin/env bash
# Puts the trial's pages, its circuits and orbe-wasm into one folder that `python3 -m http.server` serves.
# usage: try/pack.sh <out> <orbe-wasm folder> <boards folder>, after `pnpm --filter @orbe/viewer-page build`
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1 wasm=$2 boards=$3
rm -rf "$out" && mkdir -p "$out/boards"
node try/registry.mjs "$out" lamp lamp-perf nano-button-led nano-led-fade nano-keypad devkitc-bme280 nano-joystick nano-light-comparator nano-rotary-encoder nano-pir reach level level-button+
cp "$boards/look-perf-30x20.glb" "$out/boards/"
cp try/add-project.py "$out/"
cp -r apps/viewer/dist/. "$out/" && cp -r "$wasm" "$out/orbe-wasm"
# An ESP32 starts from its ROM, which orbe has built in and a page loads beside orbe-wasm.
cp packages/scene/rom/esp32s3_rev0_rom.elf "$out/orbe-wasm/"
du -sh "$out"
