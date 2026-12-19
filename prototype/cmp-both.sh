#!/usr/bin/env bash
set -u
cd "$(dirname "$0")/.."
export DO_NOT_TRACK=1 CARGO_INCREMENTAL=0 CARGO_TARGET_DIR=$PWD/.scratch/target
scripts/compare-runs.sh --base origin/main --warnings --limit 12 --out .scratch/cmp-off > .scratch/cmp-off.txt 2> .scratch/cmp-off.err
echo "off exit $?" >> .scratch/cmp-off.txt
ORBE_SHIFT_RECORDS=1 ORBE_SHIFT_DEBUG=1 scripts/compare-runs.sh --base origin/main --warnings --limit 12 --out .scratch/cmp-on > .scratch/cmp-on.txt 2> .scratch/cmp-on.err
echo "on exit $?" >> .scratch/cmp-on.txt
