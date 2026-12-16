#!/usr/bin/env bash
# Proves scripts/release-checks.sh skips a check only when every changed path is on its list of
# paths that feed none of it. Each path a check reads, a path nobody listed and a check's own
# harness call for it. It runs the script in a small repo.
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
git -C "$repo" init -q
git -C "$repo" add -A
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m base
c0=$(git -C "$repo" rev-parse HEAD)
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.0.0 -m v1.0.0

# lines <rev or empty>: the yes or no of each check, on one line.
lines() {
  (cd "$repo" && scripts/release-checks.sh ${1:+"$1"}) | tail -n +2 | awk '{ printf "%s%s", sep, $2; sep = " " }'
}

# check <want> <path>...: from the tag, writes each path, commits, and checks the yes or no of
# speed, esp32s3-diff, replay and macbook, in that order.
check() {
  local want=$1 path got rev
  shift
  git -C "$repo" reset -q --hard "$c0"
  for path in "$@"; do
    mkdir -p "$(dirname "$repo/$path")"
    echo changed >"$repo/$path"
  done
  git -C "$repo" add -A
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m change
  rev=$(git -C "$repo" rev-parse HEAD)
  got=$(lines "$rev")
  [[ $got == "$want" ]] || fail "$* gave $got, not $want"
}

all="yes yes yes yes"
none="no no no no"

# Docs, contributor skills, CI config other than the release build, the site, and tests no
# check runs feed none of them.
check "$none" docs/a.md README.md packages/engine/README.md .agents/skills/x/SKILL.md \
  .claude/settings.json .github/workflows/ci.yml .github/actions/setup/action.yml \
  apps/site/src/page.ts apps/site/pictures/a.webp
check "$none" packages/engine/tests/solve.rs apps/orbe/tests/cli.rs apps/viewer/e2e/a.spec.ts \
  e2e/engines.spec.ts scripts/site-assemble.test.sh

# Build inputs, the catalog, fixtures, shared crates and the runner call for every check.
for path in .cargo/config.toml Cargo.toml Cargo.lock rust-toolchain.toml pnpm-lock.yaml \
  package.json blocks/nano-button-led/scene.jsonc blocks/nano-button-led/README.md \
  parts/nano-board/part.jsonc packages/engine/tests/circuits/atmega-blink/netlist.json \
  packages/engine/tests/circuits/esp32s3-hello/netlist.json \
  packages/scene/tests/fixtures/esp32s3-stock-serial/app.bin packages/crypto/src/sha256.rs \
  packages/mcu/src/lib.rs packages/model/src/lib.rs packages/engine/src/bin/orbe-run.rs \
  packages/engine/src/mcu/mod.rs packages/engine/scripts/blobs.sh \
  packages/socs/espressif/src/s3/tests/mcpwm.rs packages/socs/espressif/src/s3/boot/state.txt \
  apps/orbe/src/live/place.rs apps/orbe/src/live/mod.rs apps/orbe/src/live/mac_sub.rs \
  apps/orbe/Cargo.toml apps/orbe/build.rs apps/orbe/skills/esp32.md skills/orbe/SKILL.md \
  .github/workflows/release.yml scripts/install.sh scripts/release-build.sh packages/viewer/src/glow.ts \
  apps/viewer/src/main.ts packages/net/src/lib.rs new-folder/thing.txt; do
  check "$all" "$path"
done

# A check's harness calls for it, and is on every other check's list.
check "yes no no no" scripts/check-speed.sh
check "yes no no no" scripts/run-hashes.sh
check "yes no no no" scripts/block-speed-floors
check "yes no no no" packages/wasm/tests/speed.mjs
check "no yes no no" scripts/diff-esp32s3.sh
check "no yes no no" scripts/diff_esp32s3.py
check "no no yes no" packages/net/tests/induction.rs
check "no no yes no" packages/net/tests/http.rs
check "no no no yes" scripts/check-release.sh

# One path a check reads among docs still calls for it.
check "$all" docs/a.md packages/engine/src/solve.rs

# The line names the first three paths and counts the rest.
check "$all" docs/a.md packages/a.rs packages/b.rs packages/c.rs packages/d.rs
line=$(cd "$repo" && scripts/release-checks.sh HEAD | grep '^speed')
[[ $line == "speed         yes  packages/a.rs packages/b.rs packages/c.rs and 1 more" ]] ||
  fail "the speed line said: $line"

# Without a commit it reads the working tree, untracked files included.
git -C "$repo" reset -q --hard "$c0"
mkdir -p "$repo/docs"
echo new >"$repo/docs/b.md"
[[ $(lines) == "$none" ]] || fail "an untracked doc gave $(lines)"
mkdir -p "$repo/packages/engine/src"
echo new >"$repo/packages/engine/src/new.rs"
[[ $(lines) == "$all" ]] || fail "an untracked source file gave $(lines)"
git -C "$repo" clean -q -fd

# --since compares against that tag, the newest tag is the default, and an unknown tag fails.
check "$all" Cargo.lock
rev=$(git -C "$repo" rev-parse HEAD)
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.1.0 -m v1.1.0 "$rev"
[[ $(lines "$rev") == "$none" ]] || fail "the newest tag was not the base"
[[ $(cd "$repo" && scripts/release-checks.sh --since v1.0.0 "$rev" | head -n 1) == "since v1.0.0" ]] ||
  fail "--since v1.0.0 did not name v1.0.0"
[[ $(cd "$repo" && scripts/release-checks.sh --since v1.0.0 "$rev" | awk '{ print $2 }' | tail -n +2 | sort -u) == yes ]] ||
  fail "--since v1.0.0 did not compare against v1.0.0"
set +e
(cd "$repo" && scripts/release-checks.sh --since v9.0.0 >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown --since tag exited $code, not 1"

echo "scripts/release-checks.test.sh: ok"
