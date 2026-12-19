#!/usr/bin/env bash
# Times each shift-register Block's 2 s run and its `orbe test`, and the s3-max7219-shifter
# pack case, on the base binaries and on this tree's with ORBE_SHIFT_RECORDS=1, three times
# each, alternating. Run under scripts/queue.sh --quiet. Writes TSV rows: kind name side rep
# seconds exit.
set -euo pipefail
cd "$(dirname "$0")/.."
export DO_NOT_TRACK=1
B=${B:?base baseline dir}
cmp=${CMP:-.scratch/cmp-on}
rel=.scratch/target/release
rom=$(packages/engine/scripts/blobs.sh)
blocks=(nano-max7219-scroll nano-max7219-matrix nano-shift-leds)
tmp=$(mktemp -d .scratch/time-XXXX)
t() {
  local s e c=0
  s=$(date +%s.%N)
  "$@" >/dev/null 2>&1 || c=$?
  e=$(date +%s.%N)
  python3 -c "print(f'{$e - $s:.3f}\t$c')"
}
for rep in 1 2 3; do
  for id in "${blocks[@]}"; do
    echo -e "run\t$id\tbase\t$rep\t$(t "$B/orbe-run" run "$cmp/netlists/base/$id.json" --out "$tmp/b" --blobs "$B/blobs")"
    echo -e "run\t$id\tbranch\t$rep\t$(t env ORBE_SHIFT_RECORDS=1 "$rel/orbe-run" run "$cmp/netlists/branch/$id.json" --out "$tmp/r" --blobs "$cmp/blobs")"
    echo -e "test\t$id\tbase\t$rep\t$(t "$B/orbe" test "blocks/$id")"
    echo -e "test\t$id\tbranch\t$rep\t$(t env ORBE_SHIFT_RECORDS=1 "$rel/orbe" test "blocks/$id")"
  done
  n=packages/engine/tests/pack/s3-max7219-shifter/netlist.json
  echo -e "pack\ts3-max7219-shifter\tbase\t$rep\t$(t "$B/orbe-run" run "$n" --out "$tmp/b" --blobs "$rom")"
  echo -e "pack\ts3-max7219-shifter\tbranch\t$rep\t$(t env ORBE_SHIFT_RECORDS=1 "$rel/orbe-run" run "$n" --out "$tmp/r" --blobs "$rom")"
  echo -e "proxy\ts3-no-shifter-no-bus\tbase\t$rep\t$(t "$B/orbe-run" run .scratch/s3proxy/netlist.json --out "$tmp/p" --blobs "$rom")"
done
rm -rf "$tmp"
