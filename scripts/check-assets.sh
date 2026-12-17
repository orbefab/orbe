#!/usr/bin/env bash
# Runs the asset step's tests and the packages/cad tests, rebuilds every part that has model.py,
# and fails if that changes any file under parts/. Needs Node 24 and the packages/cad environment.
# check.sh does not run this. The Release workflow does, on each tag and each dry run, and
# reports a change without failing the run.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -ne 0 ]]; then
  echo "usage: scripts/check-assets.sh" >&2
  exit 2
fi
scripts/need-node-deps.sh scripts/check-assets.sh
node --test packages/asset-step/asset-step.test.mjs
uv run --project packages/cad --frozen pytest --rootdir=packages/cad packages/cad/tests
scripts/model.sh --all
changed=$(git status --porcelain -- parts)
if [ -n "$changed" ]; then
  echo "the asset step changed parts/:"
  echo "$changed"
  # The records say what moved, such as a hash, a size or a composition count.
  git --no-pager diff -- 'parts/*/asset.json'
  exit 1
fi
echo "parts/ is unchanged"
