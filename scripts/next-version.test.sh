#!/usr/bin/env bash
# Proves scripts/next-version.sh names a patch only when every changed path ships nothing, and a
# minor for any other path, a path nobody listed included. It names what changed, says when a
# format change rules out a patch, and with --runs compares every run line. It runs the script
# in a small repo whose scripts/main-baseline.sh is a stub that hands back a run-hashes file the
# test wrote for each commit, and counts its calls.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
export FAKE_BASELINES=$work/baselines
export FAKE_CALLS=$work/calls
mkdir -p "$FAKE_BASELINES"
: >"$FAKE_CALLS"

fail() {
  echo "scripts/next-version.test.sh: $*" >&2
  exit 1
}

mkdir -p "$repo/scripts"
cp scripts/next-version.sh "$repo/scripts/"
cat >"$repo/scripts/main-baseline.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
sha=$(git rev-parse "$1^{commit}")
echo "$sha" >>"$FAKE_CALLS"
[[ -f $FAKE_BASELINES/$sha/run-hashes ]] || { echo "no fake baseline for $1" >&2; exit 1; }
echo "$FAKE_BASELINES/$sha"
EOF
chmod +x "$repo/scripts/main-baseline.sh"

put() {
  mkdir -p "$(dirname "$repo/$1")"
  printf '%s\n' "$2" >"$repo/$1"
}

put packages/scene/src/model.rs 'pub const PART_FORMATS: &[u32] = &[1, 2];
pub const SCENE_FORMATS: &[u32] = &[1];'
put packages/engine/src/netlist.rs 'pub const VERSIONS: &[u64] = &[1];'
put packages/engine/src/run_folder/mod.rs 'pub const FORMAT_VERSION: u64 = 0;'
put packages/registry/src/lib.rs 'pub const FORMAT: u32 = 1;'

git -C "$repo" init -q
commit() {
  git -C "$repo" add -A
  git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
# hashes <commit> <line>...: the run-hashes the stub hands back for that commit.
hashes() {
  local sha=$1
  shift
  mkdir -p "$FAKE_BASELINES/$sha"
  printf '%s\n' "$@" >"$FAKE_BASELINES/$sha/run-hashes"
}
calls() { wc -l <"$FAKE_CALLS"; }
# expect <version> <args>...: next-version prints that version.
expect() {
  local want=$1 got
  shift
  got=$(cd "$repo" && scripts/next-version.sh "$@" 2>"$work/stderr") ||
    fail "next-version $* exited non-zero: $(cat "$work/stderr")"
  [[ $got == "$want" ]] || fail "next-version $* printed $got, not $want: $(cat "$work/stderr")"
}
said() {
  grep -qF -- "$1" "$work/stderr" || fail "stderr did not say $1: $(cat "$work/stderr")"
}

c0=$(commit base)
set +e
(cd "$repo" && scripts/next-version.sh >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "no release tag exited $code, not 1"
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.2.3 -m v1.2.3
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v1.1.0 -m v1.1.0 "$c0"

# change <path>...: from the tag, writes each path and commits.
change() {
  local path
  git -C "$repo" reset -q --hard "$c0"
  for path in "$@"; do
    put "$path" changed
  done
  commit change
}

# Paths that ship nothing: a patch, and nothing runs, even with --runs.
rev=$(change docs/a.md README.md packages/engine/README.md .agents/skills/x/SKILL.md \
  .claude/settings.json .github/workflows/ci.yml apps/site/pictures/a.webp \
  packages/engine/tests/solve.rs packages/engine/tests/circuits/c1/netlist.json \
  apps/orbe/tests/cli.rs apps/viewer/e2e/a.spec.ts scripts/site-assemble.test.sh \
  scripts/check-speed.sh scripts/diff_esp32s3.py scripts/check-release.sh \
  packages/net/tests/induction.rs packages/wasm/tests/speed.mjs scripts/release-checks.sh)
expect 1.2.4 "$rev"
said "1.2.4 is a patch: 18 paths changed since v1.2.3, and each ships nothing"
expect 1.2.4 --runs "$rev"
expect 1.1.1 --since v1.1.0 "$rev"
[[ $(calls) -eq 0 ]] || fail "a change that ships nothing ran the baselines"

# Any path that can ship: a minor, naming its part, Block, crate or app.
for path in packages/engine/src/solve.rs packages/cores/xtensa/src/lib.rs \
  packages/socs/espressif/src/s3/mcpwm.rs packages/socs/espressif/src/s3/tests/mcpwm.rs \
  packages/scene/src/a.rs packages/session/src/lib.rs packages/wasm/src/lib.rs \
  packages/mcu/src/lib.rs packages/model/src/lib.rs packages/crypto/src/sha256.rs \
  packages/registry/src/build.rs packages/viewer/src/glow.ts apps/viewer/src/main.ts \
  apps/orbe/src/main.rs apps/orbe/build.rs apps/orbe/Cargo.toml apps/orbe/skills/esp32.md \
  apps/orbe/skills/wifi.md skills/orbe/SKILL.md parts/esp32s3-devkitc-1/part.jsonc \
  parts/nano-board/nano-board.glb blocks/devkitc-ds18b20/scene.jsonc blocks/new-block/block.jsonc \
  blocks/b1/README.md Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml \
  pnpm-lock.yaml package.json .github/workflows/release.yml scripts/install.sh \
  scripts/release-build.sh scripts/wasm.sh packages/engine/scripts/blobs.sh new-folder/a.txt; do
  rev=$(change "$path")
  expect 1.3.0 "$rev"
  said "1.3.0 is a minor, since these changed since v1.2.3:"
done

# The groups name each part, Block and crate once, with its file count.
rev=$(change parts/esp32s3-devkitc-1/part.jsonc parts/usb-cable-micro-b/part.jsonc \
  packages/socs/espressif/src/s3/usb.rs packages/socs/espressif/src/s3/mod.rs \
  packages/engine/src/mcu/esp32s3.rs blocks/devkitc-ds18b20/scene.jsonc docs/a.md)
expect 1.3.0 "$rev"
said "packages/socs/espressif (2 files)"
said "parts/esp32s3-devkitc-1 (1 file)"
said "parts/usb-cable-micro-b (1 file)"
said "packages/engine (1 file)"
said "blocks/devkitc-ds18b20 (1 file)"
said "a patch by hand needs --runs first"
grep -q docs "$work/stderr" && fail "a doc was named as a change: $(cat "$work/stderr")"

# A format change says no patch is possible, and --runs does not run.
for pin in \
  "packages/scene/src/model.rs|pub const PART_FORMATS: &[u32] = &[1, 2, 3];
pub const SCENE_FORMATS: &[u32] = &[1];" \
  "packages/engine/src/netlist.rs|pub const VERSIONS: &[u64] = &[1, 2];" \
  "packages/engine/src/run_folder/mod.rs|pub const FORMAT_VERSION: u64 = 1;" \
  "packages/registry/src/lib.rs|pub const FORMAT: u32 = 2;" \
  "packages/registry/src/lib.rs|// moved"; do
  git -C "$repo" reset -q --hard "$c0"
  put "${pin%%|*}" "${pin#*|}"
  rev=$(commit format)
  expect 1.3.0 --runs "$rev"
  said "a format version changed"
done
[[ $(calls) -eq 0 ]] || fail "a format change ran the baselines"

# --runs compares every line, those of a Block whose inputs changed and a manifest included.
base=("aa  circuits/c1/manifest.json" "n1  blocks/b1/netlist.json" "r1  blocks/b1/run/traces/logic.vcd")
hashes "$c0" "${base[@]}"
rev=$(change packages/engine/src/solve.rs parts/chip/part.jsonc blocks/b1/scene.jsonc)
hashes "$rev" "${base[@]}"
expect 1.3.0 --runs "$rev"
said "every run gives the same result at v1.2.3 and $rev"
[[ $(calls) -eq 2 ]] || fail "--runs ran the baselines $(calls) times, not 2"
for lines in "aa  circuits/c1/manifest.json|n2  blocks/b1/netlist.json|r1  blocks/b1/run/traces/logic.vcd" \
  "zz  circuits/c1/manifest.json|n1  blocks/b1/netlist.json|r1  blocks/b1/run/traces/logic.vcd" \
  "aa  circuits/c1/manifest.json|n1  blocks/b1/netlist.json|r1  blocks/b1/run/traces/logic.vcd|n1  blocks/b2/netlist.json" \
  "aa  circuits/c1/manifest.json|n1  blocks/b1/netlist.json"; do
  IFS='|' read -r -a now <<<"$lines"
  hashes "$rev" "${now[@]}"
  expect 1.3.0 --runs "$rev"
  said "a run result changed"
done
set +e
(cd "$repo" && scripts/next-version.sh --runs >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 2 ]] || fail "--runs without a commit exited $code, not 2"

# Without a commit it reads the working tree, untracked files included.
git -C "$repo" reset -q --hard "$c0"
put docs/b.md new
expect 1.2.4
put packages/engine/src/new.rs new
expect 1.3.0
git -C "$repo" clean -q -fd

set +e
(cd "$repo" && scripts/next-version.sh --since v9.9.9 >/dev/null 2>&1)
code=$?
set -e
[[ $code -eq 1 ]] || fail "an unknown --since tag exited $code, not 1"

echo "scripts/next-version.test.sh: ok"
