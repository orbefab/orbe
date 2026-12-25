#!/usr/bin/env bash
# Writes a manifest of every engine run this repo checks.
#
# Usage: scripts/run-hashes.sh [--time | --keep <dir>]
#
# Runs each netlist in packages/engine/tests/circuits. Prints one line per
# run-folder file, `sha256  path`. A manifest.json line is the hash of its JSON
# with created_at removed, which is how packages/engine/scripts/wasi-check.sh
# compares two manifests. Every other file is hashed as written. The lines are
# sorted by path, so one circuit's files sit together.
#
# Each Block adds its resolved netlist, a short run of that netlist, and the
# stdout of `orbe test -v`. `blocks/<id>/netlist.json` is the netlist v1 its
# scene resolves to. `blocks/<id>/run/` is every file of that netlist run after
# analysis.transient.stop_ps is set to 2000000000000, which is 2 s. The scene
# stops at 7200 s on a 1 ms grid, and orbe-run rejects that trace, so the
# manifest hashes this 2 s run instead. `blocks/<id>/orbe-test` is the stdout
# of `orbe test -v` on that Block, which includes each expect's measured value.
#
# A Block scene that names blobs, such as a DevKitC-1 app image and its
# partition table, has those bytes written into a directory. Each file is named
# by its SHA-256. The run is given that directory after the ROM cache.
#
# A run that does not exit 0 stops the script. It names the circuit and the
# exit code, prints the runner's report, and exits with that code. A Block
# test that fails prints its output and exits with the test's status.
# Paths are relative to the repo root. Stderr names each circuit and Block as it starts. Four
# run at a time, and one at a time with --time.
#
# --time adds, after those lines, `time circuits/<name> <milliseconds>` for
# each circuit. The number is the median wall time of five runs of that
# netlist. It also runs every Block's 2 s netlist three times and prints a
# table of simulated seconds per wall second. The median is the middle run.
# The table is a report to compare two builds on one machine. CI's
# `block speed` job holds each Block to its floor, from its session
# (scripts/block-timing.sh). Those extra runs happen only with --time, so a
# hash run without it stays one run per Block.
# Leave --time off when you diff two manifests. The timing waits until the
# 1-minute load is at most 2, and exits 2 if it is still above 2 after 10 minutes.
#
# --keep writes what it made of each Block into <dir>: `orbe-test/<id>`, the stdout of
# `orbe test -v`, `netlists/<id>.json`, the resolved netlist, and `blobs/`, the blobs those
# netlists name. scripts/main-baseline.sh keeps them, so it plays no Block a second time.
#
# RUNNER is the binary that accepts `run <netlist> --out <dir> [--blobs <dir>]`.
# When RUNNER is unset, the script builds release orbe-run.
#
# The script needs bash, python3, sha256sum and cargo. It installs nothing.
# Outside CI it builds as a build job of scripts/check-lock.sh, then runs as a
# light job, or with --time as a quiet job, alone on the machine. So run it on
# its own, or with --time through scripts/queue.sh --quiet.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/run-hashes.sh [--time | --keep <dir>]" >&2
  exit 2
}

need() {
  local tool=$1 hint=$2
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "run-hashes: $tool is not installed. $hint" >&2
    exit 1
  fi
}

mask_manifest() {
  python3 - "$1" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    doc = json.load(handle)
doc.pop("created_at", None)
sys.stdout.write(json.dumps(doc, separators=(",", ":"), ensure_ascii=False))
PY
}

# A Block scene stops at 7200 s. orbe-run rejects that trace, so the hashed run
# is the same netlist with its stop cut to 2 s. The bytes other than stop_ps stay.
cut_stop() {
  python3 - "$1" "$2" <<'PY'
import json
import re
import sys

src, dest = sys.argv[1], sys.argv[2]
stop = 2_000_000_000_000
with open(src, encoding="utf-8") as handle:
    text = handle.read()
doc = json.loads(text)
try:
    doc["analysis"]["transient"]["stop_ps"] = stop
except (KeyError, TypeError):
    sys.stderr.write(f"run-hashes: {src} has no analysis.transient.stop_ps\n")
    sys.exit(1)
rewritten, count = re.subn(
    r'("stop_ps"\s*:\s*)-?\d+',
    lambda match: match.group(1) + str(stop),
    text,
    count=1,
)
if count != 1 or json.loads(rewritten) != doc:
    sys.stderr.write(f"run-hashes: could not set stop_ps in {src}\n")
    sys.exit(1)
with open(dest, "w", encoding="utf-8") as handle:
    handle.write(rewritten)
PY
}

hash_tree() {
  local dir=$1 prefix=$2 file rel digest
  while IFS= read -r file; do
    rel=${file#"$dir"/}
    if [[ ${rel##*/} == manifest.json ]]; then
      digest=$(mask_manifest "$file" | sha256sum)
    else
      digest=$(sha256sum "$file")
    fi
    digest=${digest%% *}
    printf '%s  %s\n' "$digest" "$prefix/$rel"
  done < <(find "$dir" -type f -print | LC_ALL=C sort)
}

run_netlist() {
  local label=$1 netlist=$2 out=$3 code=0
  shift 3
  rm -rf "$out"
  "$RUNNER" run "$netlist" --out "$out" --blobs "$blobs" "$@" >"$out.report.json" || code=$?
  if ((code != 0)); then
    echo "run-hashes: $label exited $code" >&2
    cat "$out.report.json" >&2
    exit "$code"
  fi
  if [[ ! -f $out/manifest.json ]]; then
    echo "run-hashes: $label wrote no manifest.json" >&2
    exit 1
  fi
}

median_ms() {
  local -a sorted
  local mid
  mapfile -t sorted < <(printf '%s\n' "$@" | LC_ALL=C sort -n)
  mid=${sorted[$((${#sorted[@]} / 2))]}
  awk -v n="$mid" 'BEGIN { printf "%.3f", n / 1000000 }'
}

time_flag=0
keep=""
case $#:${1:-} in
  0:) ;;
  1:--time) time_flag=1 ;;
  2:--keep)
    mkdir -p "$2/orbe-test" "$2/netlists" "$2/blobs"
    keep=$(cd "$2" && pwd)
    ;;
  *) usage ;;
esac

need python3 "Install it (apt install python3) and re-run."
need sha256sum "Install it (apt install coreutils) and re-run."
need cargo "Install Rust and re-run."
if [[ $time_flag -eq 1 ]] && ! date +%s%N >/dev/null 2>&1; then
  echo "run-hashes: date cannot print nanoseconds, so --time cannot time a run." >&2
  exit 1
fi

lock_label="scripts/run-hashes.sh"
if [[ $time_flag -eq 1 ]]; then
  lock_label="scripts/run-hashes.sh --time"
fi
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/run-hashes.sh" "$lock_label" build

scratch=$(mktemp -d "${TMPDIR:-/tmp}/run-hashes.XXXXXX")
lines=$(mktemp)
times=$(mktemp)
block_samples=$(mktemp)
# A run that fails stops the others, each a shell and the program it started.
clean_up() {
  local shells
  mapfile -t shells < <(jobs -p)
  ((${#shells[@]} == 0)) || kill $(pgrep -P "$(IFS=,; echo "${shells[*]}")") "${shells[@]}" 2>/dev/null || true
  rm -rf "$scratch" "$lines" "$times" "$block_samples"
}
trap clean_up EXIT

# Timing includes this script's own build in the 1-minute load, so wait that out.
# A machine that stays busy does not get a number.
wait_for_quiet_load() {
  local load waited=0 limit=600
  while true; do
    load=$(awk '{print $1}' /proc/loadavg)
    if ! awk -v load="$load" 'BEGIN { exit (load > 2) ? 0 : 1 }'; then
      echo "run-hashes: load before ${load}" >&2
      return 0
    fi
    if ((waited >= limit)); then
      echo "run-hashes: 1-minute load is ${load}, still above 2 after ${limit}s. Not timing." >&2
      exit 2
    fi
    if ((waited == 0)); then
      echo "run-hashes: 1-minute load is ${load}, above 2. Waiting for it to fall." >&2
    fi
    sleep 15
    waited=$((waited + 15))
  done
}

blobs=$(packages/engine/scripts/blobs.sh)
target=$(cargo metadata --format-version 1 --no-deps |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
if [[ -z $target ]]; then
  echo "run-hashes: cargo metadata did not name a target directory" >&2
  exit 1
fi

if [[ -z ${RUNNER:-} ]]; then
  cargo build -q -p orbe-engine --features runner --release --locked --bin orbe-run
  RUNNER=$target/release/orbe-run
fi
if [[ ! -x $RUNNER ]]; then
  echo "run-hashes: RUNNER is not an executable ($RUNNER)" >&2
  exit 1
fi
cargo build -q -p orbe --release --locked
cargo build -q -p orbe-scene --release --locked --example netlist
orbe=$target/release/orbe
resolve=$target/release/examples/netlist
if [[ $time_flag -eq 1 ]]; then
  check_lock_release
  check_lock "scripts/run-hashes.sh" "$lock_label" quiet
  wait_for_quiet_load
else
  check_lock_release_slot
fi

# hash_circuit <name>: runs one circuit and writes its lines to its own file under $scratch/lines.
hash_circuit() {
  local name=$1 out=$scratch/circuit-$1 netlist=packages/engine/tests/circuits/$1/netlist.json start end
  local -a samples=()
  echo "run-hashes: circuits/$name" >&2
  if [[ $time_flag -eq 1 ]]; then
    for _ in 1 2 3 4 5; do
      start=$(date +%s%N)
      run_netlist "$netlist" "$netlist" "$out"
      end=$(date +%s%N)
      samples+=("$((end - start))")
    done
    printf 'time circuits/%s %s\n' "$name" "$(median_ms "${samples[@]}")" >>"$times"
  else
    run_netlist "$netlist" "$netlist" "$out"
  fi
  hash_tree "$out" "circuits/$name" >"$scratch/lines/circuit-$name"
  rm -rf "$out"
}

# hash_block <name>: the same for one Block, and what --keep keeps of it.
hash_block() {
  local name=$1 dir=$scratch/block-$1 scene=blocks/$1/scene.jsonc digest start end code=0
  local -a samples=()
  echo "run-hashes: blocks/$name" >&2
  mkdir "$dir"
  "$resolve" --blobs "$dir/blobs" "$scene" >"$dir/netlist.json"
  digest=$(sha256sum "$dir/netlist.json")
  digest=${digest%% *}
  printf '%s  %s\n' "$digest" "blocks/$name/netlist.json" >"$dir/lines"
  if [[ -n $keep ]]; then
    cp "$dir/netlist.json" "$keep/netlists/$name.json"
    if compgen -G "$dir/blobs/*" >/dev/null; then
      # Two Blocks can hold one blob. The later copy is the same bytes.
      cp --remove-destination "$dir"/blobs/* "$keep/blobs/"
    fi
  fi
  cut_stop "$dir/netlist.json" "$dir/short.json"
  if [[ $time_flag -eq 1 ]]; then
    for _ in 1 2 3; do
      start=$(date +%s%N)
      run_netlist "blocks/$name" "$dir/short.json" "$dir/run" --blobs "$dir/blobs"
      end=$(date +%s%N)
      samples+=("$((end - start))")
    done
    printf '%s %s\n' "$name" "${samples[*]}" >>"$block_samples"
  else
    run_netlist "blocks/$name" "$dir/short.json" "$dir/run" --blobs "$dir/blobs"
  fi
  hash_tree "$dir/run" "blocks/$name/run" >>"$dir/lines"
  # This hashes the output, not the speed, so a step gets longer than the default 120 s on a
  # busy machine.
  "$orbe" test -v --step-timeout 600s "blocks/$name" >"$dir/test.out" || code=$?
  if ((code != 0)); then
    echo "run-hashes: blocks/$name orbe test exited $code" >&2
    cat "$dir/test.out" >&2
    exit "$code"
  fi
  if [[ -n $keep ]]; then
    cp "$dir/test.out" "$keep/orbe-test/$name"
  fi
  digest=$(sha256sum "$dir/test.out")
  digest=${digest%% *}
  printf '%s  %s\n' "$digest" "blocks/$name/orbe-test" >>"$dir/lines"
  mv "$dir/lines" "$scratch/lines/block-$name"
  rm -rf "$dir"
}

# start <function> <name>: runs it beside at most three others. With --time each runs alone.
most=4
[[ $time_flag -eq 0 ]] || most=1
running=0
# Waits for one of them, and ends the script with its code when it failed.
reap() {
  local code=0
  wait -n || code=$?
  ((code == 0)) || exit "$code"
  running=$((running - 1))
}
start() {
  ((running < most)) || reap
  "$@" &
  running=$((running + 1))
}

mkdir "$scratch/lines"
for netlist in packages/engine/tests/circuits/*/netlist.json; do
  start hash_circuit "$(basename "$(dirname "$netlist")")"
done
for scene in blocks/*/scene.jsonc; do
  start hash_block "$(basename "$(dirname "$scene")")"
done
while ((running > 0)); do
  reap
done
cat "$scratch"/lines/* >"$lines"

LC_ALL=C sort -k2 -o "$lines" "$lines"
cat "$lines"
if [[ $time_flag -eq 1 ]]; then
  LC_ALL=C sort -o "$times" "$times"
  cat "$times"
  echo "run-hashes: load after $(awk '{print $1}' /proc/loadavg)" >&2
  python3 - "$block_samples" <<'PY'
import sys
from pathlib import Path

sim_s = 2.0

samples = {}
for raw_line in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines():
    if not raw_line.strip():
        continue
    name, *ns_text = raw_line.split()
    samples[name] = sorted(int(text) for text in ns_text)


def rate(ns):
    return sim_s * 1e9 / ns


width = max(len(name) for name in samples)
print(f"{'block':<{width}}  {'sim/wall':>8}  spread")
for name, ns in sorted(samples.items()):
    print(f"{name:<{width}}  {rate(ns[len(ns) // 2]):8.3f}  {rate(ns[-1]):.3f} to {rate(ns[0]):.3f}")
PY
fi
