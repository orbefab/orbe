#!/usr/bin/env bash
# Checks the repo, in tiers. This header is where the tiers are written down: what each one runs
# and what it needs. The header of .github/workflows/ci.yml says what CI runs, and when.
# `lint` runs shellcheck on every shell script git tracks or would add, `scripts/main-baseline.test.sh`,
# ruff on every such Python file, `scripts/core-deps.sh`, rustfmt, clippy, and clippy on
# orbe-model, orbe-scene, orbe-session and orbe-wasm for wasm32.
# `fast` runs `lint`, then `rust`, except when `scripts/ci-scope.sh --worktree origin/main`
# prints `engine=false` (including uncommitted and untracked edits), in which case it skips
# Rust lint and tests and runs shellcheck, the main-baseline test and ruff only.
# `ORBE_CHECK_ALL=1` forces everything.
# `rust` is the Rust tests through cargo-nextest, except the engine tests marked `full tier`.
# `orbe-avr` and `orbe-microchip` are in that workspace run. Pass `--partition <spec>` (such as
# `hash:1/2`) after `rust` to run one nextest shard.
# `rust-archive <file>` builds those test binaries once into a nextest archive and runs nothing.
# `rust --archive-file <file>` runs them from that archive without building. It extracts into
# `target/` here, where the binaries the tests start were built, so build and run it from the
# same checkout path with the default target folder, as CI does.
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
# `lint` needs uv and shellcheck. `fast`, `rust`, `full` and `engine-circuits` need
# cargo-nextest too.
# `viewer` needs Node 24, pnpm, the repo's Node dependencies, cargo, a Chromium as
# scripts/check-viewer-e2e.sh finds it, and the wasm-bindgen CLI that scripts/wasm.sh names.
# `web` needs those, and the Firefox and WebKit scripts/check-engines.sh finds, and what
# scripts/site.sh needs. Install the browsers with
# `pnpm exec playwright install chromium firefox webkit`. On Ubuntu, Firefox and WebKit
# also need `sudo pnpm exec playwright install-deps firefox webkit`.
# `full` and `engine-circuits` also need ngspice-42. `full` and `engine-wasm` need rustup with
# the wasm32-wasip1 target and that wasm-bindgen CLI.
# Outside CI, `scripts/check-lock.sh` takes the shared per-user check lock across worktrees,
# so cargo and nextest use every core. Set `CARGO_BUILD_JOBS` or `NEXTEST_TEST_THREADS` to use fewer.
# Run a single cargo or nextest command outside these tiers through `scripts/queue.sh`, which
# takes the same lock.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  echo "usage: scripts/check.sh lint|fast|rust [--partition <spec>] [--archive-file <file>]|rust-archive <file>|full|web|viewer|engine-circuits|engine-wasm" >&2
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
}

lint() {
  lint_tracked
  scripts/core-deps.sh
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
  cargo clippy -p orbe-engine --all-targets --locked --features runner -- -D warnings
  cargo clippy -p orbe-model -p orbe-scene -p orbe-session -p orbe-wasm \
    --target wasm32-unknown-unknown --locked -- -D warnings
}

rust() {
  blobs=$(packages/engine/scripts/blobs.sh)
  if [[ -n $archive ]]; then
    # Cargo makes the folder CARGO_TARGET_TMPDIR names when it builds, and the archive leaves it out.
    mkdir -p target/tmp
    cargo nextest run --profile ci --archive-file "$archive" --workspace-remap "$PWD" \
      --extract-to "$PWD" --extract-overwrite "$@"
  else
    rust_tests --workspace "$@"
  fi
}

rust_archive() {
  cargo nextest archive --workspace --locked --archive-file "$1"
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
  uv run packages/engine/scripts/pattern_header.py --check
  uv run packages/engine/scripts/catalog_sweep.py --check
  uv run packages/engine/scripts/ngspice_refs.py --check
  run_check st77916-replay render_st77916.py packages/engine/tests/circuits/st77916-replay/events.json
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

full() {
  # The WPA2-PSK replay test in orbe-net reads a capture the repo does not commit.
  packages/engine/scripts/blobs.sh --induction >/dev/null
  fast_all
  engine_ignored
  engine_python
  local wasm=.scratch/wasm/full
  (
    trap 'rm -rf "$wasm"' EXIT
    engine_wasm "$wasm"
    scripts/check-speed.sh "$wasm/pkg" "$wasm/registry"
  )
  web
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
archive=""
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
        --archive-file)
          [[ $# -ge 2 && -f $2 ]] || {
            echo "scripts/check.sh: --archive-file needs an archive that scripts/check.sh rust-archive wrote" >&2
            exit 2
          }
          archive=$2
          shift 2
          ;;
        *) usage ;;
      esac
    done
    ;;
  rust-archive)
    [[ $# -eq 1 ]] || usage
    archive=$1
    ;;
  *) usage ;;
esac

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/check.sh" "scripts/check.sh $cmd${partition:+ --partition $partition}${archive:+ $archive}"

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
  rust-archive)
    need_nextest
    rust_archive "$archive"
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
