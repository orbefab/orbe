#!/usr/bin/env bash
# Measurement 3. Every Block's 2 s netlist and every pack case through `orbe-run run --profile`,
# one at a time, then the session path (open, twenty `step 100ms`) of the 10 slowest Blocks on
# CI and nano-oled-sh1106.
set -u
root=/home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
cd "$root"
run=$root/.scratch/target/release/orbe-run
out=$root/.scratch/profile; rm -rf "$out"; mkdir -p "$out/runs"
rom=$(packages/engine/scripts/blobs.sh)
for f in .scratch/compare-1a/netlists/branch/*.json packages/engine/tests/pack/*/netlist.json; do
  case $f in *.full.json) continue ;; */netlist.json) n=pack-$(basename "$(dirname "$f")") ;; *) n=$(basename "$f" .json) ;; esac
  "$run" run "$f" --out "$out/runs/$n" --blobs .scratch/compare-1a/blobs --blobs "$rom" --profile > "$out/$n.json"
done
.scratch/target-prof/release/examples/profile_session \
  blocks/nano-max7219-scroll blocks/nano-dc-motor-mosfet blocks/nano-buzzer blocks/devkitc-oled-sh1106 \
  blocks/devkitc-lcd-st7789 blocks/devkitc-ds18b20 blocks/nano-max7219-matrix \
  blocks/devkitc-wifi-bmp280-poster blocks/devkitc-wifi-ntp-clock blocks/devkitc-bme280 blocks/nano-oled-sh1106 \
  > "$out/session.jsonl"
echo done
