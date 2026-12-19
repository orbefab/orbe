#!/usr/bin/env bash
# Near sweep: each Block's 2 s netlist and each pack case on the prototype runner, writing the
# closest held approach of every rating to .scratch/near-out/<name>.jsonl.
set -u
root=/home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76
run=$root/.scratch/target-near/release/orbe-run
out=$root/.scratch/near-out; rm -rf "$out"; mkdir -p "$out/runs"
rom=$("$root/packages/engine/scripts/blobs.sh")
one() {
  local name=$1 netlist=$2
  ORBE_NEAR_OUT=$out/$name.jsonl "$run" run "$netlist" --out "$out/runs/$name" --blobs "$root/.scratch/compare-1a/blobs" --blobs "$rom" > "$out/$name.report.json"
}
export -f one; export run out root rom
{
  for f in "$root"/.scratch/compare-1a/netlists/branch/*.json; do
    case $f in *.full.json) continue ;; esac
    echo "$(basename "$f" .json) $f"
  done
  for f in "$root"/packages/engine/tests/pack/*/netlist.json; do
    echo "pack-$(basename "$(dirname "$f")") $f"
  done
} | xargs -P 6 -n 2 bash -c 'one "$0" "$1"'
echo done
