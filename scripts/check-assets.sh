#!/usr/bin/env bash
# Runs the asset step's tests and the packages/cad tests, rebuilds every part that has model.py,
# and fails if that changes any file under parts/. Needs Node 24 and the packages/cad environment.
#   scripts/check-assets.sh            does both halves
#   scripts/check-assets.sh --build    runs the tests and rebuilds every model, and fails only
#                                      when a test or a model build fails
#   scripts/check-assets.sh --compare  fails when parts/ differs from the commit, and prints
#                                      each changed record
# check.sh does not run this. The Release workflow does, on each tag and each dry run. There
# --build fails the run, and --compare reports a change without failing it, since a model can
# build to other GLB bytes on another CPU.
set -euo pipefail
cd "$(dirname "$0")/.."
build=1
compare=1
case "$*" in
  "") ;;
  --build) compare=0 ;;
  --compare) build=0 ;;
  *)
    echo "usage: scripts/check-assets.sh [--build | --compare]" >&2
    exit 2
    ;;
esac
if [ "$build" = 1 ]; then
  scripts/need-node-deps.sh scripts/check-assets.sh
  node --test packages/asset-step/asset-step.test.mjs
  uv run --project packages/cad --frozen pytest --rootdir=packages/cad packages/cad/tests
  scripts/model.sh --all
fi
if [ "$compare" = 1 ]; then
  changed=$(git status --porcelain -- parts)
  if [ -n "$changed" ]; then
    echo "the asset step changed parts/:"
    echo "$changed"
    # The records say what moved, such as a hash, a size or a composition count.
    git --no-pager diff -- 'parts/*/asset.json'
    exit 1
  fi
  echo "parts/ is unchanged"
fi
