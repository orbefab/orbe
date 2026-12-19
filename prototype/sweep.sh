#!/usr/bin/env bash
# Tolerance sweep: compare every Block and pack case with the prototype's tolerances scaled.
set -u
cd /home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76/.scratch/proto
export CARGO_TARGET_DIR=/home/alwurts/.t3/worktrees/embedded/t3-f6e05cd8-efed50268f037d76/.scratch/target-proto DO_NOT_TRACK=1
for s in "$@"; do
  start=$(date +%s)
  ORBE_TOL_SCALE=$s ../../scripts/queue.sh --quiet scripts/compare-runs.sh --base origin/main --warnings --limit 20 --out ../sweep-$s > ../sweep-$s.log 2>&1
  echo "exit $? in $(( $(date +%s) - start )) s" >> ../sweep-$s.log
done
