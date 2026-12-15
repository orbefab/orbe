#!/usr/bin/env bash
# Writes a manifest of every engine run this repo checks.
#
# Usage: scripts/run-hashes.sh [--time]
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
# Paths are relative to the repo root. Stderr names each circuit and Block as it starts.
#
# --time adds, after those lines, `time circuits/<name> <milliseconds>` for
# each circuit. The number is the median wall time of five runs of that
# netlist. It also runs every Block's 2 s netlist three times and prints a
# table of simulated seconds per wall second. The median is the middle run.
# Each Block has a floor in scripts/block-speed-floors, the same unit, and the
# script exits 1 when a median is more than 20% below its floor. A median
# exactly 20% below still passes. Those extra runs and the floor check happen
# only with --time, so a hash run without it stays one run per Block.
# Leave --time off when you diff two manifests. The timing waits until the
# 1-minute load is at most 2, and exits 2 if it is still above 2 after 10 minutes.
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
  echo "usage: scripts/run-hashes.sh [--time]" >&2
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
  local label=$1 netlist=$2 out=$3 code
  shift 3
  rm -rf "$out"
  set +e
  "$RUNNER" run "$netlist" --out "$out" --blobs "$blobs" "$@" >"$scratch/report.json"
  code=$?
  set -e
  if ((code != 0)); then
    echo "run-hashes: $label exited $code" >&2
    cat "$scratch/report.json" >&2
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
case $# in
  0) ;;
  1)
    [[ $1 == --time ]] || usage
    time_flag=1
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
if [[ $time_flag -eq 1 && ! -f scripts/block-speed-floors ]]; then
  echo "run-hashes: scripts/block-speed-floors is missing, so --time cannot check Block floors." >&2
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
trap 'rm -rf "$scratch" "$lines" "$times" "$block_samples"' EXIT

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

for netlist in packages/engine/tests/circuits/*/netlist.json; do
  name=$(basename "$(dirname "$netlist")")
  echo "run-hashes: circuits/$name" >&2
  out=$scratch/run
  if [[ $time_flag -eq 1 ]]; then
    samples=()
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
  hash_tree "$out" "circuits/$name" >>"$lines"
done

for scene in blocks/*/scene.jsonc; do
  name=$(basename "$(dirname "$scene")")
  echo "run-hashes: blocks/$name" >&2
  rm -rf "$scratch/blobs"
  "$resolve" --blobs "$scratch/blobs" "$scene" >"$scratch/netlist.json"
  digest=$(sha256sum "$scratch/netlist.json")
  digest=${digest%% *}
  printf '%s  %s\n' "$digest" "blocks/$name/netlist.json" >>"$lines"
  cut_stop "$scratch/netlist.json" "$scratch/short.json"
  if [[ $time_flag -eq 1 ]]; then
    samples=()
    for _ in 1 2 3; do
      start=$(date +%s%N)
      run_netlist "blocks/$name" "$scratch/short.json" "$scratch/run" --blobs "$scratch/blobs"
      end=$(date +%s%N)
      samples+=("$((end - start))")
    done
    printf '%s %s\n' "$name" "${samples[*]}" >>"$block_samples"
  else
    run_netlist "blocks/$name" "$scratch/short.json" "$scratch/run" --blobs "$scratch/blobs"
  fi
  hash_tree "$scratch/run" "blocks/$name/run" >>"$lines"
  set +e
  "$orbe" test -v "blocks/$name" >"$scratch/test.out"
  code=$?
  set -e
  if ((code != 0)); then
    echo "run-hashes: blocks/$name orbe test exited $code" >&2
    cat "$scratch/test.out" >&2
    exit "$code"
  fi
  digest=$(sha256sum "$scratch/test.out")
  digest=${digest%% *}
  printf '%s  %s\n' "$digest" "blocks/$name/orbe-test" >>"$lines"
done

LC_ALL=C sort -k2 -o "$lines" "$lines"
cat "$lines"
if [[ $time_flag -eq 1 ]]; then
  LC_ALL=C sort -o "$times" "$times"
  cat "$times"
  echo "run-hashes: load after $(awk '{print $1}' /proc/loadavg)" >&2
  python3 - scripts/block-speed-floors "$block_samples" <<'PY'
import sys
from pathlib import Path

floors_path, samples_path = sys.argv[1], sys.argv[2]
sim_s = 2.0
keep = 0.8

floors = {}
for raw_line in Path(floors_path).read_text(encoding="utf-8").splitlines():
    line = raw_line.split("#", 1)[0].strip()
    if not line:
        continue
    parts = line.split()
    if len(parts) != 2:
        sys.stderr.write(f"run-hashes: bad floor line: {line}\n")
        sys.exit(1)
    name, text = parts
    try:
        floor = float(text)
    except ValueError:
        sys.stderr.write(f"run-hashes: floor for {name} is not a number\n")
        sys.exit(1)
    if name in floors or not floor > 0:
        sys.stderr.write(f"run-hashes: floor for {name} must be positive and unique\n")
        sys.exit(1)
    floors[name] = floor

samples = {}
for raw_line in Path(samples_path).read_text(encoding="utf-8").splitlines():
    if not raw_line.strip():
        continue
    name, *ns_text = raw_line.split()
    if len(ns_text) < 3:
        sys.stderr.write(f"run-hashes: {name} has fewer than 3 timings\n")
        sys.exit(1)
    if name in samples:
        sys.stderr.write(f"run-hashes: {name} was timed twice\n")
        sys.exit(1)
    samples[name] = [int(text) for text in ns_text]

missing = sorted(set(samples) - set(floors))
extra = sorted(set(floors) - set(samples))
if missing or extra:
    if missing:
        sys.stderr.write("run-hashes: no floor for " + ", ".join(missing) + "\n")
    if extra:
        sys.stderr.write("run-hashes: floor names unknown Block " + ", ".join(extra) + "\n")
    sys.exit(1)

def rate(ns):
    return float(f"{sim_s * 1e9 / ns:.3f}")

rows = []
failed = []
for name in sorted(samples):
    ns = sorted(samples[name])
    slow = rate(ns[-1])
    fast = rate(ns[0])
    mid = rate(ns[len(ns) // 2])
    floor = floors[name]
    limit = floor * keep
    # The printed rate is already rounded to 0.001. The tiny slack keeps a
    # median that lands on the 80% line from failing on binary rounding.
    ok = mid + 1e-9 >= limit
    if not ok:
        failed.append(name)
    rows.append((ok, name, mid, floor, slow, fast, limit))

width = max(len(name) for _, name, *_ in rows)
print(f"{'':4} {'block':<{width}}  {'sim/wall':>8}  {'floor':>8}  spread")
for ok, name, mid, floor, slow, fast, limit in rows:
    status = "ok  " if ok else "FAIL"
    print(f"{status} {name:<{width}}  {mid:8.3f}  {floor:8.3f}  {slow:.3f} to {fast:.3f}")
sys.stdout.flush()
if failed:
    sys.stderr.write(
        f"run-hashes: {len(failed)} of {len(rows)} Blocks are more than 20% below their floor\n"
    )
    sys.exit(1)
print(f"run-hashes: all {len(rows)} Blocks are at or above 80% of their floor")
PY
fi
