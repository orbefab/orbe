#!/usr/bin/env bash
# Checks the repo, in tiers. This header is where the tiers are written down: what each one runs
# and what it needs. The header of .github/workflows/ci.yml says what CI runs, and when.
# `lint` runs shellcheck on every shell script git tracks or would add, `scripts/main-baseline.test.sh`,
# `scripts/check-lock.test.sh`, `scripts/site-assemble.test.sh`, `scripts/next-version.test.sh`,
# `scripts/release-checks.test.sh`, `scripts/site-wrangler.sh check`, `scripts/check-toolchains.sh`,
# ruff and vulture on every such Python file, knip, `scripts/core-deps.sh`, cargo-machete,
# rustfmt, clippy, clippy again with the preview gate open (`--features orbe/preview`), a check
# that no Cargo.toml turns that gate on, and clippy on orbe-model, orbe-scene, orbe-session and
# orbe-wasm for wasm32.
# `fast` runs `lint`, then `rust`, except when `scripts/ci-scope.sh --worktree origin/main`
# prints `engine=false` (including uncommitted and untracked edits), in which case it skips
# Rust lint and tests and runs shellcheck, the main-baseline, check-lock, site-assemble,
# next-version and release-checks tests,
# the wrangler lock check, the toolchain check, ruff, vulture and knip only.
# `ORBE_CHECK_ALL=1` forces everything.
# `rust` is the Rust tests through cargo-nextest, except the engine tests marked `full tier`, then
# the tests of orbe-scene, orbe-registry and `apps/orbe/tests/preview.rs` with the preview gate open.
# `orbe-avr` and `orbe-microchip` are in that workspace run. Pass `--partition <spec>` (such as
# `hash:1/2`) after `rust` to run one nextest shard.
# `full` first fetches the capture orbe-net's WPA2-PSK replay test reads, which skips without it.
# `viewer` runs `check-viewer.sh`, `check-viewer-e2e.sh`, `check-block.sh` and `check-headed.sh`.
# `web` runs `viewer`, then `site-port.test.sh`, `check-site.sh` and `check-engines.sh`,
# each once. `check-site.sh` runs the asset-step tests on the site build.
# `check-assets.sh` stays separate, because it rebuilds every part model.
# `diff-esp32s3.sh` stays separate as a by-hand pre-release differential check against Espressif's
# QEMU on Linux; it does not run in PR CI or nightly.
# `engine-circuits` and `engine-wasm` are the steps of `full` beyond `fast` and
# `web`, except `scripts/check-speed.sh`. `full` runs those steps in the order below, then the
# speed check on the package `engine-wasm` built, then `web`. The wasm package check and the
# speed check run once, not again in `web`.
# `lint` needs uv, shellcheck, Node 24, pnpm, the repo's Node dependencies, and
# cargo-machete 0.10.1. uvx fetches ruff 0.17.4 and vulture 2.16. `fast`, `rust`,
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
# (`scripts/check-lock.sh`), with 4 cargo jobs and 4 nextest threads unless `CARGO_BUILD_JOBS` or
# `NEXTEST_TEST_THREADS` is set. `full` takes a build job for the steps before the speed check and
# another for `web`, and the speed check runs alone as a quiet job between them.
# Run a single cargo or nextest command outside these tiers through `scripts/queue.sh`, which
# takes the same lock.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  echo "usage: scripts/check.sh lint|fast|rust [--partition <spec>]|full|web|viewer|engine-circuits|engine-wasm" >&2
  exit 2
}

need_nextest() {
  if command -v cargo-nextest >/dev/null 2>&1; then
    return 0
  fi
  local version
  version=$(awk -F '"' '/^nextest-version[[:space:]]*=/ { print $2; exit }' .config/nextest.toml)
  echo "scripts/check.sh: cargo-nextest is not installed. Install it (cargo install cargo-nextest --version ${version} --locked) and re-run." >&2
  exit 1
}

rust_tests() {
  cargo nextest run --profile ci --locked "$@"
}

lint_tracked() {
  if ! command -v shellcheck >/dev/null 2>&1; then
    echo "scripts/check.sh: shellcheck is not installed. Install it (apt install shellcheck) and re-run." >&2
    exit 1
  fi
  local -a scripts py
  mapfile -t scripts < <(git ls-files --cached --others --exclude-standard '*.sh')
  if [[ ${#scripts[@]} -eq 0 ]]; then
    echo "scripts/check.sh: no shell script" >&2
    exit 1
  fi
  shellcheck -x "${scripts[@]}"
  scripts/main-baseline.test.sh
  scripts/check-lock.test.sh
  scripts/site-assemble.test.sh
  scripts/next-version.test.sh
  scripts/release-checks.test.sh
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
  if ! command -v pnpm >/dev/null 2>&1; then
    echo "scripts/check.sh: pnpm is not installed. Install Node 24 and pnpm, then run: pnpm install --frozen-lockfile" >&2
    exit 1
  fi
  if [[ ! -x node_modules/.bin/knip ]]; then
    echo "scripts/check.sh: knip is not installed. Run: pnpm install --frozen-lockfile" >&2
    exit 1
  fi
  node_modules/.bin/knip --no-progress
}

need_machete() {
  local got
  if ! got=$(cargo machete --version 2>/dev/null); then
    echo "scripts/check.sh: cargo-machete 0.10.1 is not installed." >&2
    echo "Install the 0.10.1 binary from https://github.com/bnjbvr/cargo-machete/releases/tag/v0.10.1" >&2
    exit 1
  fi
  if [[ $got != 0.10.1 ]]; then
    echo "scripts/check.sh: cargo-machete 0.10.1 is required (found ${got})." >&2
    echo "Install the 0.10.1 binary from https://github.com/bnjbvr/cargo-machete/releases/tag/v0.10.1" >&2
    exit 1
  fi
}

lint() {
  lint_tracked
  scripts/core-deps.sh
  need_machete
  cargo machete --skip-target-dir
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo clippy --workspace --all-targets --locked --features orbe/preview -- -D warnings
  # Only `--features` opens the preview gate, so no manifest may turn it on but a crate's own
  # `preview` feature, which passes it on.
  if git grep -nE '"([a-z-]+/)?preview"' -- '*Cargo.toml' | grep -vE '^[^:]+:[0-9]+:preview = \['; then
    echo "scripts/check.sh: the Cargo.toml line above turns on the preview gate. Only --features may." >&2
    exit 1
  fi
  cargo clippy -p orbe-engine --all-targets --locked --features runner -- -D warnings
  cargo clippy -p orbe-model -p orbe-scene -p orbe-session -p orbe-wasm \
    --target wasm32-unknown-unknown --locked -- -D warnings
}

rust() {
  blobs=$(packages/engine/scripts/blobs.sh)
  rust_tests --workspace "$@"
  # Again with the preview gate open: the crates whose reading it changes, and the end-to-end
  # run of each feature it opens.
  rust_tests -p orbe-scene -p orbe-registry -p orbe --features orbe/preview \
    -E 'package(orbe-scene) | package(orbe-registry) | binary_id(orbe::preview)' "$@"
}

engine_changed() {
  local out
  if [[ -n ${ORBE_CHECK_ALL:-} && ${ORBE_CHECK_ALL} != 0 ]]; then
    return 0
  fi
  if ! out=$(scripts/ci-scope.sh --worktree origin/main 2>/dev/null); then
    return 0
  fi
  ! printf '%s\n' "$out" | grep -qx 'engine=false'
}

fast_all() {
  need_nextest
  lint
  rust
}

fast() {
  if ! engine_changed; then
    echo "scripts/check.sh: fast skipped Rust lint and tests (no engine paths changed since origin/main; set ORBE_CHECK_ALL=1 to run all)"
    lint_tracked
    return 0
  fi
  fast_all
}

engine_ignored() {
  rust_tests -p orbe-engine --test circuit --run-ignored only
}

engine_wasm() {
  packages/engine/scripts/wasi-check.sh
  packages/scene/scripts/wasi-check.sh
  scripts/check-wasm.sh "$@"
}

run_check() {
  local circuit=$1 checker=$2 run
  shift 2
  run="${CARGO_TARGET_DIR:-target}/$circuit-check"
  rm -rf "$run"
  cargo run -q -p orbe-engine --features runner --bin orbe-run --locked -- \
    run "packages/engine/tests/circuits/$circuit/netlist.json" --out "$run" --blobs "$blobs" >/dev/null
  uv run "packages/engine/scripts/$checker" "$@" --check "$run"
  rm -rf "$run"
}

engine_python() {
  local name knob_dir
  uv run --project packages/engine/scripts --frozen pytest --rootdir=packages/engine/scripts packages/engine/scripts/tests
  uv run packages/engine/scripts/st77916_example.py --check
  uv run packages/engine/scripts/tft_example.py --check
  uv run packages/engine/scripts/pattern_header.py --check
  uv run packages/engine/scripts/catalog_sweep.py --check
  uv run packages/engine/scripts/ngspice_refs.py --check
  run_check st77916-replay render_st77916.py packages/engine/tests/circuits/st77916-replay/events.json
  run_check st7789-adafruit render_tft.py packages/engine/tests/circuits/st7789-adafruit/netlist.json
  run_check st7789-tft-espi render_tft.py packages/engine/tests/circuits/st7789-tft-espi/netlist.json
  run_check st7789-faults render_tft.py packages/engine/tests/circuits/st7789-faults/netlist.json
  run_check esp32s3-blink esp32s3_blink.py
  run_check esp32s3-pattern render_st77916.py --pattern packages/engine/tests/firmware/esp32s3/pattern.json
  for name in hello screen encoder touch dualcore echo ring uart pulls adc timers psram; do
    run_check "esp32s3-$name" "esp32s3_$name.py"
  done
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

# Each step takes its own class, since the speed check runs alone as a quiet job and could not
# start inside the build job of the steps around it.
full() {
  local wasm=.scratch/wasm/full
  (
    trap 'rm -rf "$wasm"' EXIT
    (
      take_lock
      # The WPA2-PSK replay test in orbe-net reads a capture the repo does not commit.
      packages/engine/scripts/blobs.sh --induction >/dev/null
      fast_all
      engine_ignored
      engine_python
      engine_wasm "$wasm"
    )
    scripts/check-speed.sh "$wasm/pkg" "$wasm/registry"
  )
  (
    take_lock
    web
  )
}

viewer() {
  scripts/check-viewer.sh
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
case "$cmd" in
  lint | fast | full | web | viewer | engine-circuits | engine-wasm)
    [[ $# -eq 0 ]] || usage
    ;;
  rust)
    while [[ $# -gt 0 ]]; do
      case "$1" in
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
  check_lock "scripts/check.sh" "scripts/check.sh $cmd${partition:+ --partition $partition}" build
}
if [[ $cmd != full ]]; then
  take_lock
fi

case "$cmd" in
  lint) lint ;;
  fast) fast ;;
  rust)
    need_nextest
    if [[ -n $partition ]]; then
      rust --partition "$partition"
    else
      rust
    fi
    ;;
  full) full ;;
  web) web ;;
  viewer) viewer ;;
  engine-circuits)
    need_nextest
    blobs=$(packages/engine/scripts/blobs.sh)
    engine_ignored
    engine_python
    ;;
  engine-wasm) engine_wasm ;;
  *) usage ;;
esac
