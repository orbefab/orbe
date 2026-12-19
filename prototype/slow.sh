#!/usr/bin/env bash
# Slow never changes a result. Part 1: every Block's 2 s netlist and every pack case, each run
# 4 times over, 12 at once pinned to 3 cores, so 4 processes share each core, compared byte for byte with the run
# folders compare-runs wrote at normal load. Part 2: every Block's `orbe test -v` at 4x
# oversubscription the same way, compared with the baseline's text. Part 3: five Blocks stepped as one
# `step 2s` and as twenty `step 100ms` while part 1's load runs, snapshot and serial compared.
set -u
root=/home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
cd "$root"
run=$root/.scratch/target/release/orbe-run
base=$HOME/.cache/orbe/baseline/190a1d6be7592c3cc2efa16f17a8b385b86af2f9
orbe=$base/orbe
out=$root/.scratch/slow; rm -rf "$out"; mkdir -p "$out"
rom=$(packages/engine/scripts/blobs.sh)
jobs=12
pin="taskset -c 0-2"
list() {
  for f in .scratch/compare-1a/netlists/branch/*.json; do
    case $f in *.full.json) continue ;; esac
    n=$(basename "$f" .json); echo "blocks/$n $f"
  done
  for f in packages/engine/tests/pack/*/netlist.json; do
    n=$(basename "$(dirname "$f")"); echo "pack/$n $f"
  done
}
one() {
  local name=$1 netlist=$2 copy=$3
  "$run" run "$netlist" --out "$out/runs/$copy/$name" --blobs "$root/.scratch/compare-1a/blobs" --blobs "$rom" > /dev/null 2>&1
}
export -f one; export run out root rom
start=$(date +%s)
# Part 1, 4 copies of each run at once.
for c in 1 2 3 4; do list | sed "s/\$/ $c/"; done | shuf --random-source=<(yes) | $pin xargs -P "$jobs" -n 3 bash -c 'one "$0" "$1" "$2"' &
load=$!
# Part 3 under that load.
split() {
  local b=$1
  local s1=slow-a-$b s2=slow-b-$b
  "$orbe" open --session "$s1" "blocks/$b/scene.jsonc" > /dev/null
  "$orbe" step 2s --session "$s1" > "$out/split-$b.a.step"
  "$orbe" snapshot --json --session "$s1" > "$out/split-$b.a.json"
  "$orbe" get serial --session "$s1" > "$out/split-$b.a.serial"
  "$orbe" close --session "$s1" > /dev/null
  "$orbe" open --session "$s2" "blocks/$b/scene.jsonc" > /dev/null
  for i in $(seq 20); do "$orbe" step 100ms --session "$s2" >> "$out/split-$b.b.step"; done
  "$orbe" snapshot --json --session "$s2" > "$out/split-$b.b.json"
  "$orbe" get serial --session "$s2" > "$out/split-$b.b.serial"
  "$orbe" close --session "$s2" > /dev/null
  for k in json serial; do
    if cmp -s "$out/split-$b.a.$k" "$out/split-$b.b.$k"; then echo "split $b $k same"; else echo "split $b $k DIFFERS"; fi
  done
}
export -f split; export orbe
for b in nano-led-fade nano-lcd1602 devkitc-wifi-mqtt-relay nano-max7219-matrix devkitc-ds18b20; do $pin bash -c 'split "$0"' "$b"; done
wait "$load"
echo "part 1 load took $(( $(date +%s) - start )) s"
same=0; differ=0
while read -r name netlist; do
  for c in 1 2 3 4; do
    if diff -rq ".scratch/compare-1a/branch/$name" "$out/runs/$c/$name" > /dev/null; then same=$((same+1)); else differ=$((differ+1)); echo "run $name copy $c DIFFERS"; fi
  done
done < <(list)
echo "part 1: $same same, $differ differ"
# Part 2.
mkdir -p "$out/test"
for d in blocks/*/; do basename "$d"; done | sed 'p;p;p' | awk '{print $0" "NR}' | \
  $pin xargs -P "$jobs" -n 2 bash -c 'cd '"$root"' && '"$orbe"' test -v "blocks/$0" > "'"$out"'/test/$0.$1" 2>&1'
same=0; differ=0
for f in "$out"/test/*; do
  b=$(basename "$f"); b=${b%.*}
  if cmp -s "$f" "$base/orbe-test/$b"; then same=$((same+1)); else differ=$((differ+1)); echo "test $b ($f) DIFFERS"; fi
done
echo "part 2: $same same, $differ differ"
