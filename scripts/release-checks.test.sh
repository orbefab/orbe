#!/usr/bin/env bash
# Proves scripts/release-checks.sh calls for each by-hand check from the paths that changed, that
# tests and Markdown call for none but a check's own test, and that a Mac is called for by the
# installer, the browser opening or macOS-only code, but not by code that only moved or by a
# change next to it. It runs the script in a small repo.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo

fail() {
  echo "scripts/release-checks.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts"
cp scripts/release-checks.sh "$repo/scripts/"

put() {
  mkdir -p "$(dirname "$repo/$1")"
  printf '%s\n' "$2" >"$repo/$1"
}

live='fn other() {}

fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    run(program, url);
}

fn after() {}'
put apps/orbe/src/live.rs "$live"
put packages/scene/src/files.rs '#[cfg(target_os = "macos")]
fn cache() -> &'"'"'static str {
    "Library/Caches"
}

#[cfg(target_os = "macos")]
use std::os::macos;

fn shared() {}'
put packages/engine/src/solve.rs 'fn solve() {}'
put packages/engine/tests/solve.rs '#[test] fn t() {}'
put packages/wasm/tests/speed.mjs 'const RUNS = 5;'
put packages/socs/espressif/src/s3/uart.rs 'fn uart() {}'
put packages/net/src/lib.rs 'fn net() {}'
put packages/net/tests/induction.rs 'fn replay() {}'
put packages/net/tests/http.rs 'fn http() {}'
put packages/registry/src/lib.rs 'fn registry() {}'
put scripts/install.sh 'echo install'
put apps/viewer/e2e/a.spec.ts 'test()'
put docs/a.md 'Docs.'

git -C "$repo" init -q
commit() {
  git -C "$repo" add -A
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
c0=$(commit base)
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.0.0 -m v1.0.0

# check <name> <change...> -- <want lines>: from the tagged commit, applies each change
# (`path|text`), commits, and checks the four lines the script prints.
check() {
  local name=$1 got want change
  shift
  git -C "$repo" reset -q --hard "$c0"
  while [[ $1 != -- ]]; do
    change=$1
    put "${change%%|*}" "${change#*|}"
    shift
  done
  shift
  rev=$(commit "$name")
  got=$(cd "$repo" && scripts/release-checks.sh "$rev" | tail -n +2 | awk '{ print $1, $2 }')
  want=$(printf '%s\n' "$@")
  [[ $got == "$want" ]] || fail "$name printed
$got
not
$want"
}

check nothing "docs/a.md|More." -- \
  "speed no" "esp32s3-diff no" "replay no" "macbook no"
check engine "packages/engine/src/solve.rs|fn solve() { fast() }" -- \
  "speed yes" "esp32s3-diff no" "replay no" "macbook no"
check tests-only "packages/engine/tests/solve.rs|#[test] fn u() {}" \
  "apps/viewer/e2e/a.spec.ts|test(1)" "packages/net/tests/http.rs|fn https() {}" -- \
  "speed no" "esp32s3-diff no" "replay no" "macbook no"
check speed-harness "packages/wasm/tests/speed.mjs|const RUNS = 7;" -- \
  "speed yes" "esp32s3-diff no" "replay no" "macbook no"
check registry "packages/registry/src/lib.rs|fn registry() { 1 }" -- \
  "speed no" "esp32s3-diff no" "replay no" "macbook no"
check s3 "packages/socs/espressif/src/s3/uart.rs|fn uart() { 1 }" -- \
  "speed yes" "esp32s3-diff yes" "replay no" "macbook no"
check net "packages/net/src/lib.rs|fn net() { 1 }" -- \
  "speed yes" "esp32s3-diff no" "replay yes" "macbook no"
check replay-test "packages/net/tests/induction.rs|fn replay() { 1 }" -- \
  "speed no" "esp32s3-diff no" "replay yes" "macbook no"
check installer "scripts/install.sh|echo install now" -- \
  "speed no" "esp32s3-diff no" "replay no" "macbook yes"
check browser "apps/orbe/src/live.rs|${live/run(program, url);/run(program, url, 1);}" -- \
  "speed no" "esp32s3-diff no" "replay no" "macbook yes"
check macos-item "packages/scene/src/files.rs|#[cfg(target_os = \"macos\")]
fn cache() -> &'static str {
    \"Library/Caches/orbe\"
}" -- \
  "speed yes" "esp32s3-diff no" "replay no" "macbook yes"
check macos-use "packages/scene/src/files.rs|#[cfg(target_os = \"macos\")]
fn cache() -> &'static str {
    \"Library/Caches\"
}

#[cfg(target_os = \"macos\")]
use std::os::darwin;

fn shared() {}" -- \
  "speed yes" "esp32s3-diff no" "replay no" "macbook yes"
check beside-macos "apps/orbe/src/live.rs|fn other() { 1 }

fn after() { 1 }

fn open_browser(url: &str) {
    let program = if cfg!(target_os = \"macos\") {
        \"open\"
    } else {
        \"xdg-open\"
    };
    run(program, url);
}" "packages/scene/src/files.rs|#[cfg(target_os = \"macos\")]
fn cache() -> &'static str {
    \"Library/Caches\"
}

#[cfg(target_os = \"macos\")]
use std::os::macos;

fn shared() { 1 }" -- \
  "speed yes" "esp32s3-diff no" "replay no" "macbook no"

# The reason names what called for the Mac.
git -C "$repo" reset -q --hard "$c0"
put scripts/install.sh 'echo again'
rev=$(commit reason)
line=$(cd "$repo" && scripts/release-checks.sh "$rev" | grep '^macbook')
[[ $line == *"the installer changed"* ]] || fail "the macbook line said: $line"

# --since compares against that tag, and the working tree is read without a commit.
put packages/engine/src/solve.rs 'fn solve() { 2 }'
first=$(cd "$repo" && scripts/release-checks.sh | sed -n '1,2p')
[[ $first == "since v1.0.0"$'\n'"speed         yes  packages/engine/src/solve.rs" ]] ||
  fail "the working tree printed $first"
git -C "$repo" checkout -q -- .
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.1.0 -m v1.1.0 "$rev"
[[ $(cd "$repo" && scripts/release-checks.sh "$rev" | grep '^macbook') == "macbook       no" ]] ||
  fail "the newest tag was not the base"
[[ $(cd "$repo" && scripts/release-checks.sh --since v1.0.0 "$rev" | grep '^macbook') == macbook*yes* ]] ||
  fail "--since v1.0.0 did not compare against v1.0.0"
set +e
(cd "$repo" && scripts/release-checks.sh --since v9.0.0 >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown --since tag exited $code, not 1"

echo "scripts/release-checks.test.sh: ok"
