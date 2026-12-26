#!/usr/bin/env bash
# Checks the repo, in tiers. This header is where the tiers are written down: what each one runs
# and what it needs. The header of .github/workflows/ci.yml says what CI runs, and when.
# `lint` runs shellcheck on every shell script git tracks or would add, `scripts/main-baseline.test.sh`,
# `scripts/check-lock.test.sh`, `scripts/site-assemble.test.sh`, `scripts/next-version.test.sh`,
# `scripts/release-checks.test.sh`, `scripts/block-timing.test.sh`, `scripts/ci-scope.test.sh`,
# `scripts/check-stored-blocks.test.sh`, `scripts/registry.test.sh`,
# `scripts/ci-budget.test.mjs`,
# `scripts/site-wrangler.sh check`,
# `scripts/check-toolchains.sh`,
# ruff and vulture on every such Python file, knip, `scripts/core-deps.sh`, cargo-machete,
# rustfmt, clippy, clippy again with the preview gate open (`--features orbe/preview`) and
# orbe-engine's `runner` on, a check that no Cargo.toml turns that gate on, and clippy on
# orbe-model, orbe-scene, orbe-session and orbe-wasm for wasm32. `lint --no-rust` runs only the
# steps before scripts/core-deps.sh: shellcheck, the main-baseline, check-lock, site-assemble,
# next-version, release-checks, block-timing, ci-scope, check-stored-blocks, registry and
# ci-budget tests, the wrangler lock check, the toolchain check, ruff, vulture and knip.
# `fast` runs `lint`, then `rust`, except when `scripts/ci-scope.sh --worktree origin/main`
# prints `rust=false` (including uncommitted and untracked edits), in which case it runs only
# what `lint --no-rust` runs.
# `ORBE_CHECK_ALL=1` forces everything.
# `rust` is the Rust tests through cargo-nextest, except the engine tests marked `full tier`, then
# the tests of orbe-scene, orbe-registry and `apps/orbe/tests/preview.rs` with the preview gate open.
# `orbe-avr` and `orbe-microchip` are in that workspace run. Pass `--partition <spec>` (such as
# `hash:1/2`) after `rust` to run one nextest shard of each run, and `--pass 1` or `--pass 2`
# to run only the workspace run or only the run with the preview gate open. `--crates orbe`,
# `--crates engine` or `--crates rest` builds and runs one part of the workspace run: the CLI,
# the engine with its cores, chips and network, or every other crate, a new one included.
# `full` first fetches the capture orbe-net's WPA2-PSK replay test reads, which skips without it.
# `viewer` runs `check-viewer.sh`, `check-viewer-e2e.sh`, `check-block.sh` and `check-headed.sh`.
# `web` runs `viewer`, then `site-port.test.sh`, `check-site.sh` and `check-engines.sh`,
# each once. `check-site.sh` runs the asset-step tests on the site build.
# `check-assets.sh` stays separate, because it rebuilds every part model.
# `diff-esp32s3.sh` stays separate as a by-hand pre-release differential check against Espressif's
# QEMU on Linux; it does not run in PR CI or nightly.
# `engine-circuits` and `engine-wasm` are the steps of `full` beyond `fast` and
# `web`. `full` runs those steps in the order below, then `web`. The wasm package check runs
# once, not again in `web`. `engine-wasi` is the WASI half of `engine-wasm`, and
# `scripts/check-wasm.sh` is the rest, so CI runs the two side by side. CI's `block speed` job times every Block, and
# `scripts/check-speed.sh` stays a report run by hand.
# `lint` needs uv, shellcheck, Node 24, pnpm, the repo's Node dependencies, python3, rustup's
# wasm32-unknown-unknown target and cargo-machete 0.10.1. `lint`, `fast` and `full` look for
# them all before they wait for a slot or run anything. uvx fetches ruff 0.17.4 and vulture 2.16. `fast`, `rust`,
# `full` and `engine-circuits` need cargo-nextest too.
# `viewer` needs Node 24, pnpm, the repo's Node dependencies, cargo, a Chromium as
# scripts/check-viewer-e2e.sh finds it, and the wasm-bindgen CLI that scripts/wasm.sh names.
# `web` needs those, and the Firefox and WebKit scripts/check-engines.sh finds, and what
# scripts/site.sh needs. Install the browsers with
# `pnpm exec playwright install chromium firefox webkit`. On Ubuntu, Firefox and WebKit
# also need `sudo pnpm exec playwright install-deps firefox webkit`.
# `full` and `engine-circuits` also need ngspice-42. `full` and `engine-wasm` need rustup with
# the wasm32-wasip1 target and that wasm-bindgen CLI.
# Outside CI, each tier runs as a build job of the shared per-user check lock
# (`scripts/check-lock.sh`), with 4 cargo jobs and 4 nextest threads unless the computer sets
# another number of cores there, or `CARGO_BUILD_JOBS` or `NEXTEST_TEST_THREADS` is set. The steps
# of `lint` before scripts/core-deps.sh run first in `lint`, `fast` and `full`, as a light job, so
# they hold no slot, and `lint --no-rust` takes none. `viewer` and `web` hold no slot themselves.
# Each script they run takes one to build and frees it before it drives a browser.
# Before a push, run `lint` and the tests of the crates you changed once. `fast`, `rust`, `web`
# and `full` repeat what CI runs, so run them only to chase a CI failure or where CI cannot.
# Run a single cargo or nextest command outside these tiers through `scripts/queue.sh`, which
# takes the same lock.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  echo "usage: scripts/check.sh lint [--no-rust]|fast|rust [--pass 1|2] [--crates orbe|engine|rest] [--partition <spec>]|full|web|viewer|engine-circuits|engine-wasm|engine-wasi" >&2
  exit 2
}

has_nextest() {
  if command -v cargo-nextest >/dev/null 2>&1; then
    return 0
  fi
  local version
  version=$(awk -F '"' '/^nextest-version[[:space:]]*=/ { print $2; exit }' .config/nextest.toml)
  echo "scripts/check.sh: cargo-nextest is not installed. Install it (cargo install cargo-nextest --version ${version} --locked) and re-run." >&2
  return 1
}

rust_tests() {
  cargo nextest run --profile ci --locked "$@"
}

shellcheck_tracked() {
  local -a scripts
  mapfile -t scripts < <(git ls-files --cached --others --exclude-standard '*.sh')
  if [[ ${#scripts[@]} -eq 0 ]]; then
    echo "scripts/check.sh: no shell script" >&2
    return 1
  fi
  shellcheck -x "${scripts[@]}"
}

# Runs shellcheck and the tests of the scripts side by side, since the tests mostly sleep. Each prints
# its output whole, in the order below, and any failure fails the step once all have ended.
script_checks() (
  checks=(shellcheck_tracked)
  for name in main-baseline check-lock site-assemble next-version release-checks block-timing \
    ci-scope check-stored-blocks registry; do
    checks+=("scripts/$name.test.sh")
  done
  logs=$(mktemp -d "${TMPDIR:-/tmp}/script-checks.XXXXXX")
  trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$logs"' EXIT
  for i in "${!checks[@]}"; do
    ("${checks[$i]}" >"$logs/$i" 2>&1 && touch "$logs/$i.ok") &
  done
  wait
  failed=0
  for i in "${!checks[@]}"; do
    cat "$logs/$i"
    if [[ ! -e $logs/$i.ok ]]; then
      echo "scripts/check.sh: ${checks[$i]} failed" >&2
      failed=1
    fi
  done
  exit "$failed"
)

lint_tracked() {
  local -a py
  script_checks
  node --test --test-reporter=dot scripts/ci-budget.test.mjs
  scripts/site-wrangler.sh check
  scripts/check-toolchains.sh
  # A download cut short through `curl | sh` must run nothing, so the installer does all its
  # work in main and calls it on its last line.
  [[ $(grep -v '^[[:space:]]*$' scripts/install.sh | tail -n 1) == 'main "$@"' ]] || {
    echo "scripts/check.sh: scripts/install.sh must end with the line: main \"\$@\"" >&2
    exit 1
  }
  mapfile -t py < <(git ls-files --cached --others --exclude-standard '*.py')
  if [[ ${#py[@]} -eq 0 ]]; then
    echo "scripts/check.sh: no Python file" >&2
    exit 1
  fi
  # uvx fetches this one ruff on its own, without the CAD project's dependencies.
  uvx ruff@0.17.4 check "${py[@]}"
  uvx ruff@0.17.4 format --check "${py[@]}"
  # One scan, so a use in another file still counts. scripts/vulture-allow.txt drops
  # six known lines only. dont_write_bytecode is the assignment's effect. location places
  # a build123d part. CE_PITCH and VIEW are unused, and the catalog hashes model.py, so
  # deleting them republishes the part. Another name, or one of these names in another file, is reported.
  local out status remaining
  set +e
  out=$(uvx vulture@2.16 "${py[@]}")
  status=$?
  set -e
  if [[ $status -ne 0 && $status -ne 3 ]]; then
    printf '%s\n' "$out" >&2
    exit "$status"
  fi
  remaining=$(printf '%s\n' "$out" | grep -Ev -f scripts/vulture-allow.txt || true)
  if [[ -n $remaining ]]; then
    printf '%s\n' "$remaining"
    exit 3
  fi
  node_modules/.bin/knip --no-progress
}

# Names every tool lint needs that is missing, and how to install it, then exits 1.
# need_lint_tools <1 with the Rust steps, 0 without> [nextest]
need_lint_tools() {
  local missing=0 got
  [[ ${2:-} != nextest ]] || has_nextest || missing=1
  lacks() {
    echo "scripts/check.sh: $1" >&2
    missing=1
  }
  command -v shellcheck >/dev/null 2>&1 ||
    lacks "shellcheck is not installed. Install it: apt install shellcheck"
  command -v uvx >/dev/null 2>&1 ||
    lacks "uv is not installed. Install it: https://docs.astral.sh/uv/getting-started/installation/"
  if ! command -v node >/dev/null 2>&1 || ! command -v pnpm >/dev/null 2>&1; then
    lacks "Node 24 or pnpm is not installed. Install both, then run: pnpm install --frozen-lockfile"
  elif [[ ! -f node_modules/.modules.yaml || ! -x node_modules/.bin/knip ]]; then
    lacks "Node dependencies are missing. Run: pnpm install --frozen-lockfile"
  fi
  if [[ $1 -eq 1 ]]; then
    command -v python3 >/dev/null 2>&1 ||
      lacks "python3 is not installed. Install it: apt install python3"
    got=$(cargo machete --version 2>/dev/null) || got=none
    [[ $got == 0.10.1 ]] ||
      lacks "cargo-machete 0.10.1 is required (found ${got}). Install the 0.10.1 binary from https://github.com/bnjbvr/cargo-machete/releases/tag/v0.10.1"
    if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed | grep -qx wasm32-unknown-unknown; then
      lacks "rustup has no wasm32-unknown-unknown target. Run: rustup target add wasm32-unknown-unknown"
    fi
  fi
  [[ $missing -eq 0 ]] || exit 1
}

lint_rust() {
  scripts/core-deps.sh
  cargo machete --skip-target-dir
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  # The second run also turns on orbe-engine's runner, which builds orbe-run.
  cargo clippy --workspace --all-targets --locked --features orbe/preview,orbe-engine/runner -- -D warnings
  # Only `--features` opens the preview gate, so no manifest may turn it on but a crate's own
  # `preview` feature, which passes it on.
  if git grep -nE '"([a-z-]+/)?preview"' -- '*Cargo.toml' | grep -vE '^[^:]+:[0-9]+:preview = \['; then
    echo "scripts/check.sh: the Cargo.toml line above turns on the preview gate. Only --features may." >&2
    exit 1
  fi
  cargo clippy -p orbe-model -p orbe-scene -p orbe-session -p orbe-wasm \
    --target wasm32-unknown-unknown --locked -- -D warnings
}

# What `--crates engine` builds. `rest` is the workspace without these and orbe, so a crate this
# list lacks still runs.
ENGINE_CRATES=(orbe-engine orbe-device-check orbe-espressif orbe-microchip orbe-mcu orbe-avr
  orbe-xtensa orbe-net orbe-crypto orbe-model)

# The cargo arguments that pick the crates `--crates <name>` runs, one per line.
crate_args() {
  case $1 in
    all) echo --workspace ;;
    orbe) printf '%s\n' -p orbe ;;
    engine) printf -- '-p\n%s\n' "${ENGINE_CRATES[@]}" ;;
    rest)
      printf '%s\n' --workspace --exclude orbe
      printf -- '--exclude\n%s\n' "${ENGINE_CRATES[@]}"
      ;;
  esac
}

# `rust [pass] [nextest args]`: pass 1 is the workspace run, or the part of it `crates` names,
# pass 2 the run with the preview gate open, and `both` runs one, then the other.
rust() {
  local pass=$1
  shift
  blobs=$(packages/engine/scripts/blobs.sh)
  if [[ $pass != 2 ]]; then
    local -a picked
    mapfile -t picked < <(crate_args "$crates")
    rust_tests "${picked[@]}" "$@"
  fi
  if [[ $pass != 1 ]]; then
    # Again with the preview gate open: the crates whose reading it changes, and the end-to-end
    # run of each feature it opens.
    rust_tests -p orbe-scene -p orbe-registry -p orbe --features orbe/preview \
      -E 'package(orbe-scene) | package(orbe-registry) | (package(orbe) & test(/^preview::/))' "$@"
  fi
}

rust_changed() {
  local out
  if [[ -n ${ORBE_CHECK_ALL:-} && ${ORBE_CHECK_ALL} != 0 ]]; then
    return 0
  fi
  if ! out=$(scripts/ci-scope.sh --worktree origin/main 2>/dev/null); then
    return 0
  fi
  ! printf '%s\n' "$out" | grep -qx 'rust=false'
}

fast_all() {
  lint_rust
  rust both
}

fast() {
  if ! rust_changed; then
    echo "scripts/check.sh: fast skipped Rust lint and tests (no change since origin/main reaches them; set ORBE_CHECK_ALL=1 to run all)"
    return 0
  fi
  fast_all
}

engine_ignored() {
  rust_tests -p orbe-engine --test circuit --run-ignored only
}

engine_wasi() {
  packages/engine/scripts/wasi-check.sh
  packages/scene/scripts/wasi-check.sh
  packages/render/scripts/wasi-check.sh
}

engine_wasm() {
  engine_wasi
  scripts/check-wasm.sh "$@"
}

# One circuit check: release orbe-run runs the example, and its checker reads the run.
run_check() {
  local circuit=$1 checker=$2 run
  shift 2
  run="$target/$circuit-check"
  rm -rf "$run"
  # Each step returns on failure, since errexit is off in a function that runs in a list.
  "$target/release/orbe-run" run "packages/engine/tests/circuits/$circuit/netlist.json" \
    --out "$run" --blobs "$blobs" >/dev/null || return 1
  uv run "packages/engine/scripts/$checker" "$@" --check "$run" || return 1
  rm -rf "$run"
}

# The circuit checks run side by side, one per CPU. Each prints its output whole, in the
# order below, and any failure fails the step once all have ended.
run_checks() {
  local logs jobs running=0 i failed=0
  local -a checks=(
    "st77916-replay render_st77916.py packages/engine/tests/circuits/st77916-replay/events.json"
    "st7789-adafruit render_tft.py packages/engine/tests/circuits/st7789-adafruit/netlist.json"
    "st7789-tft-espi render_tft.py packages/engine/tests/circuits/st7789-tft-espi/netlist.json"
    "st7789-faults render_tft.py packages/engine/tests/circuits/st7789-faults/netlist.json"
    "esp32s3-blink esp32s3_blink.py"
    "esp32s3-pattern render_st77916.py --pattern packages/engine/tests/firmware/esp32s3/pattern.json"
  )
  for i in hello screen encoder touch dualcore echo ring uart pulls adc timers psram; do
    checks+=("esp32s3-$i esp32s3_$i.py")
  done
  logs=$(mktemp -d "${TMPDIR:-/tmp}/run-checks.XXXXXX")
  jobs=$(nproc 2>/dev/null || echo 1)
  for i in "${!checks[@]}"; do
    if ((running >= jobs)); then
      wait -n || true
      running=$((running - 1))
    fi
    # The words of each line are the arguments.
    # shellcheck disable=SC2086
    (run_check ${checks[$i]} >"$logs/$i" 2>&1 && touch "$logs/$i.ok") &
    running=$((running + 1))
  done
  wait
  for i in "${!checks[@]}"; do
    cat "$logs/$i"
    if [[ ! -e $logs/$i.ok ]]; then
      echo "scripts/check.sh: the circuit check failed: ${checks[$i]}" >&2
      failed=1
    fi
  done
  rm -rf "$logs"
  return "$failed"
}

engine_python() {
  local knob_dir target
  target=$(cargo metadata --format-version 1 --no-deps |
    sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
  # The release orbe-run that ngspice_refs.py and the circuit checks run.
  cargo build -q --release --locked -p orbe-engine --features runner --bin orbe-run
  uv run --project packages/engine/scripts --frozen pytest --rootdir=packages/engine/scripts packages/engine/scripts/tests
  uv run packages/engine/scripts/st77916_example.py --check
  uv run packages/engine/scripts/tft_example.py --check
  uv run packages/engine/scripts/pattern_header.py --check
  uv run packages/engine/scripts/catalog_sweep.py --check
  uv run packages/engine/scripts/ngspice_refs.py --check
  run_checks
  knob_dir=$(mktemp -d "${TMPDIR:-/tmp}/knob-script.XXXXXX")
  (
    trap 'rm -rf "$knob_dir"' EXIT
    cp packages/engine/tests/firmware/esp32s3/arduino/checks/knob/netlist.json "$knob_dir/netlist.json"
    uv run packages/engine/scripts/esp32s3_knob.py script \
      packages/engine/tests/firmware/esp32s3/arduino/checks/knob/refs.json \
      "$knob_dir/netlist.json"
    cmp packages/engine/tests/firmware/esp32s3/arduino/checks/knob/netlist.json "$knob_dir/netlist.json"
  )
}

full() {
  local wasm=.scratch/wasm/full
  (
    trap 'rm -rf "$wasm"' EXIT
    # The WPA2-PSK replay test in orbe-net reads a capture the repo does not commit.
    packages/engine/scripts/blobs.sh --induction >/dev/null
    fast_all
    engine_ignored
    engine_python
    engine_wasm "$wasm"
  )
  # Each script of `web` takes a slot of its own.
  check_lock_release
  web
}

viewer() {
  scripts/queue.sh scripts/check-viewer.sh
  scripts/check-viewer-e2e.sh
  scripts/check-block.sh
  scripts/check-headed.sh
}

web() {
  viewer
  scripts/site-port.test.sh
  scripts/check-site.sh
  scripts/check-engines.sh
}

[[ $# -ge 1 ]] || usage
cmd=$1
shift
partition=""
crates=all
pass=both
with_rust=1
case "$cmd" in
  fast | full | web | viewer | engine-circuits | engine-wasm | engine-wasi)
    [[ $# -eq 0 ]] || usage
    ;;
  lint)
    case $# in
      0) ;;
      1)
        [[ $1 == --no-rust ]] || usage
        with_rust=0
        ;;
      *) usage ;;
    esac
    ;;
  rust)
    while [[ $# -gt 0 ]]; do
      case "$1" in
        --pass)
          [[ ${2:-} == 1 || ${2:-} == 2 ]] || usage
          pass=$2
          shift 2
          ;;
        --crates)
          [[ ${2:-} == orbe || ${2:-} == engine || ${2:-} == rest ]] || usage
          crates=$2
          pass=1
          shift 2
          ;;
        --partition)
          if [[ $# -lt 2 || ! ${2:-} =~ ^(count|hash):[1-9][0-9]*/[1-9][0-9]*$ ]]; then
            echo "scripts/check.sh: --partition needs count:N/M or hash:N/M, such as hash:1/2" >&2
            exit 2
          fi
          part_nm=${2#*:}
          part_n=${part_nm%/*}
          part_m=${part_nm#*/}
          if ((part_n > part_m)); then
            echo "scripts/check.sh: --partition $2 is out of range" >&2
            exit 2
          fi
          partition=$2
          shift 2
          ;;
        *) usage ;;
      esac
    done
    ;;
  *) usage ;;
esac

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
take_lock() {
  local label="scripts/check.sh $cmd"
  [[ $pass == both ]] || label+=" --pass $pass"
  [[ $crates == all ]] || label+=" --crates $crates"
  [[ -z $partition ]] || label+=" --partition $partition"
  [[ $with_rust -eq 1 ]] || label+=" --no-rust"
  check_lock "scripts/check.sh" "$label" build
}
# What is missing shows before the wait for a slot.
case "$cmd" in
  lint) need_lint_tools "$with_rust" ;;
  fast | full)
    if [[ $cmd == full ]] || rust_changed; then
      need_lint_tools 1 nextest
    else
      need_lint_tools 0
    fi
    ;;
  rust | engine-circuits) has_nextest || exit 1 ;;
  viewer | web) scripts/need-node-deps.sh scripts/check.sh ;;
esac
# The steps of lint before scripts/core-deps.sh compile nothing, so they run first, as a light job
# that holds no build slot.
case "$cmd" in
  lint | fast | full)
    check_lock "scripts/check.sh" "scripts/check.sh $cmd, the steps with no Rust" light
    lint_tracked
    check_lock_release
    ;;
esac
if [[ $cmd != viewer && $cmd != web && $with_rust -eq 1 ]]; then
  take_lock
fi

case "$cmd" in
  lint)
    if [[ $with_rust -eq 1 ]]; then
      lint_rust
    fi
    ;;
  fast) fast ;;
  rust)
    if [[ -n $partition ]]; then
      rust "$pass" --partition "$partition"
    else
      rust "$pass"
    fi
    ;;
  full) full ;;
  web) web ;;
  viewer) viewer ;;
  engine-circuits)
    blobs=$(packages/engine/scripts/blobs.sh)
    engine_ignored
    engine_python
    ;;
  engine-wasm) engine_wasm ;;
  engine-wasi) engine_wasi ;;
  *) usage ;;
esac
