#!/usr/bin/env bash
# Runs every Block and every hard-case pack case on a base commit's orbe-run and on this
# tree's, and compares each pair of run folders.
#
# Usage: scripts/compare-runs.sh [--base <ref>] [--out <dir>] [compare options] [<name> ...]
#
# <ref> defaults to the merge base of origin/main and HEAD. scripts/main-baseline.sh gives
# that commit's release orbe-run and the netlist each Block's scene resolved to there. This
# tree gives its own release orbe-run, each Block's netlist from this tree's scene, and the
# pack cases in packages/engine/tests/pack, which both sides run. A Block run is the first
# 2 s of its scene, as in scripts/run-hashes.sh. A pack case runs to its own stop.
#
# Each <name> picks a Block or a pack case, as `blocks/<id>`, `pack/<case>` or the bare id.
# With no name it runs them all, four at a time, which takes about a minute.
#
# A run of the base side is the same each time, so the first comparison with a base keeps it in
# that commit's folder of scripts/main-baseline.sh, under runs/, and a later one unpacks it. The
# file is named by the hash of its netlist, which names each blob by its hash too. All of a
# base's runs take about 30 MB there and go with its folder.
#
# The run folders go to <dir>/base and <dir>/branch, <dir> taken from the repo root and by
# default .scratch/compare, and stay there to read. packages/engine/scripts/compare_runs.py
# compares the two trees, and --bar <share>, --time-ps <ps>, --limit <n> and --warnings pass
# to it. Its report is the output, and its exit status is the script's. That is 0 when every
# verdict is the same, 1 when one changed, and 2 when a run folder cannot be read in full. A
# run that cannot write its folder stops the script and exits 3.
#
# It needs python3, cargo and what scripts/main-baseline.sh needs. Outside CI it builds
# as a build job of scripts/check-lock.sh and runs as a light job.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  sed -n '5p' "$0" | sed 's/^# //' >&2
  exit 2
}

ref=""
out=.scratch/compare
compare_args=()
names=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --base)
      [[ $# -ge 2 ]] || usage
      ref=$2
      shift 2
      ;;
    --out)
      [[ $# -ge 2 ]] || usage
      out=$2
      shift 2
      ;;
    --bar | --time-ps | --limit)
      [[ $# -ge 2 ]] || usage
      compare_args+=("$1" "$2")
      shift 2
      ;;
    --warnings)
      compare_args+=("$1")
      shift
      ;;
    -h | --help)
      sed -n '2,29p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    -*) usage ;;
    *)
      names+=("${1#blocks/}")
      names[-1]=${names[-1]#pack/}
      shift
      ;;
  esac
done

if [[ -z $ref ]]; then
  ref=$(git merge-base origin/main HEAD)
fi
base=$(scripts/main-baseline.sh "$ref")

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/compare-runs.sh" "scripts/compare-runs.sh" build

target=$(cargo metadata --format-version 1 --no-deps |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
cargo build -q -p orbe-engine --features runner --release --locked --bin orbe-run
cargo build -q -p orbe-scene --release --locked --example netlist
runner=$target/release/orbe-run
resolve=$target/release/examples/netlist
rom=$(packages/engine/scripts/blobs.sh)
check_lock_release_slot

wanted() {
  local name=$1 want
  ((${#names[@]} == 0)) && return 0
  for want in "${names[@]}"; do
    [[ $want == "$name" ]] && return 0
  done
  return 1
}

# Sets analysis.transient.stop_ps to 2 s, as scripts/run-hashes.sh does for a Block.
cut_stop() {
  python3 - "$1" "$2" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    doc = json.load(handle)
doc["analysis"]["transient"]["stop_ps"] = 2_000_000_000_000
with open(sys.argv[2], "w", encoding="utf-8") as handle:
    json.dump(doc, handle)
PY
}

# Runs one netlist into a folder. orbe-run exits 1 for a run that ended on an error, and
# that folder is complete, so it compares like any other.
run() {
  local label=$1 bin=$2 netlist=$3 dest=$4 code
  shift 4
  rm -rf "$dest"
  mkdir -p "$(dirname "$dest")"
  code=0
  "$bin" run "$netlist" --out "$dest" --blobs "$rom" "$@" >"$dest.report.json" || code=$?
  if ((code > 1)); then
    echo "compare-runs: $label exited $code" >&2
    cat "$dest.report.json" >&2
    return 3
  fi
  rm -f "$dest.report.json"
}

# The same for the base side, from the runs kept for that commit, or kept there after it ran.
run_base() {
  local label=$1 netlist=$2 dest=$3 kept part
  kept=$base/runs/$(sha256sum "$netlist" | cut -d' ' -f1).tar.gz
  if [[ -f $kept ]]; then
    mkdir -p "$dest"
    tar -xzf "$kept" -C "$dest"
    return
  fi
  run "$label" "$base/orbe-run" "$netlist" "$dest" "${@:4}" || return
  # Two comparisons can keep one run at once. A rename leaves a whole file either way.
  mkdir -p "$base/runs"
  part=$(mktemp "$base/runs/.part.XXXXXX")
  if tar -C "$dest" -c . | gzip -1 >"$part"; then
    mv -f "$part" "$kept"
  else
    rm -f "$part"
  fi
}

base_block() {
  local name=$1
  cut_stop "$base/netlists/$name.json" "$out/netlists/base/$name.json" &&
    run_base "base blocks/$name" "$out/netlists/base/$name.json" "$out/base/blocks/$name" --blobs "$base/blobs"
}

branch_block() {
  local name=$1 blobs=$out/blobs/$1
  "$resolve" --blobs "$blobs" "blocks/$name/scene.jsonc" >"$out/netlists/branch/$name.full.json" &&
    cut_stop "$out/netlists/branch/$name.full.json" "$out/netlists/branch/$name.json" &&
    run "branch blocks/$name" "$runner" "$out/netlists/branch/$name.json" "$out/branch/blocks/$name" --blobs "$blobs"
}

base_pack() { run_base "base pack/$1" "packages/engine/tests/pack/$1/netlist.json" "$out/base/pack/$1"; }
branch_pack() { run "branch pack/$1" "$runner" "packages/engine/tests/pack/$1/netlist.json" "$out/branch/pack/$1"; }

# A run that fails stops the others, each a shell and the program it started.
stop_runs() {
  local shells
  mapfile -t shells < <(jobs -p)
  ((${#shells[@]} == 0)) || kill $(pgrep -P "$(IFS=,; echo "${shells[*]}")") "${shells[@]}" 2>/dev/null || true
}
trap stop_runs EXIT

# start <function> <name>: runs it beside at most three others.
running=0
start() {
  if ((running >= 4)); then
    wait -n || exit 3
    running=$((running - 1))
  fi
  echo "compare-runs: ${1/_/ } $2" >&2
  "$@" &
  running=$((running + 1))
}

rm -rf "$out/base" "$out/branch" "$out/netlists" "$out/blobs"
mkdir -p "$out/netlists/base" "$out/netlists/branch" "$out/blobs"
count=0
for netlist in "$base"/netlists/*.json; do
  name=$(basename "$netlist" .json)
  wanted "$name" || continue
  start base_block "$name"
  count=$((count + 1))
done
for scene in blocks/*/scene.jsonc; do
  name=$(basename "$(dirname "$scene")")
  wanted "$name" || continue
  start branch_block "$name"
  count=$((count + 1))
done
for netlist in packages/engine/tests/pack/*/netlist.json; do
  name=$(basename "$(dirname "$netlist")")
  wanted "$name" || continue
  start base_pack "$name"
  start branch_pack "$name"
  count=$((count + 1))
done
while ((running > 0)); do
  wait -n || exit 3
  running=$((running - 1))
done
if ((count == 0)); then
  echo "compare-runs: no Block or pack case is named ${names[*]}" >&2
  exit 2
fi

python3 packages/engine/scripts/compare_runs.py "${compare_args[@]}" "$out/base" "$out/branch"
