#!/usr/bin/env bash
# Builds orbe-render's unit tests for wasm32-wasip1 and runs, under node:wasi, the one that holds a
# picture to its golden PNG byte for byte. The same test passes natively, so a pass here means both
# targets draw the same bytes. It needs rustup with the wasm32-wasip1 target and node with
# node:wasi. It installs nothing. A missing target exits 2 with the command that adds it. A node
# without node:wasi prints a skip line and passes, unless CI is set, when it fails.
#
# Usage: packages/render/scripts/wasi-check.sh
set -euo pipefail

if [[ $# -gt 0 ]]; then
  echo "usage: $0" >&2
  exit 2
fi
for tool in node rustup; do
  if ! command -v "$tool" >/dev/null; then
    echo "$tool not found" >&2
    exit 2
  fi
done
if ! node --disable-warning=ExperimentalWarning --input-type=module -e 'import { WASI } from "node:wasi"' >/dev/null 2>&1; then
  echo "wasi-check: skip WASI orbe-render tests, node:wasi is not available"
  # A local machine may lack the experimental module. CI must not treat that as a pass.
  if [[ -n ${CI:-} ]]; then
    exit 1
  fi
  exit 0
fi
if ! rustup target list --installed | grep -qx wasm32-wasip1; then
  echo "wasi-check: rustup has no wasm32-wasip1 target. Add it with:" >&2
  echo "  rustup target add wasm32-wasip1" >&2
  exit 2
fi
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "packages/render/scripts/wasi-check.sh" "packages/render/scripts/wasi-check.sh"
wasm=$(cargo test -p orbe-render --lib --target wasm32-wasip1 --no-run --locked --message-format json |
  sed -n 's/.*"executable":"\([^"]*orbe_render-[^"]*\.wasm\)".*/\1/p' | tail -n 1)
if [[ -z $wasm ]]; then
  echo "wasi-check: cargo named no orbe-render test binary for wasm32-wasip1" >&2
  exit 1
fi
# The test holds its golden PNG in the binary, so the run needs no folder.
filter='tests::the_still_life_'
if ! report=$(node --disable-warning=ExperimentalWarning --input-type=module - "$wasm" "$filter" <<'JS'
import { WASI } from 'node:wasi';
import { readFile } from 'node:fs/promises';

const [wasmPath, filter] = process.argv.slice(2);
const wasi = new WASI({
  version: 'preview1',
  args: ['orbe-render', filter, '--test-threads=1'],
  returnOnExit: true,
});
const mod = await WebAssembly.compile(await readFile(wasmPath));
const inst = await WebAssembly.instantiate(mod, wasi.getImportObject());
process.exitCode = wasi.start(inst);
JS
); then
  echo "$report" >&2
  echo "wasi-check: orbe-render's $filter test failed under WASI" >&2
  exit 1
fi
if ! grep -q "test result: ok. 1 passed" <<<"$report"; then
  echo "$report" >&2
  echo "wasi-check: expected orbe-render's $filter test to pass under WASI" >&2
  exit 1
fi
echo "wasi-check: the still life draws the same bytes under WASI as natively"
