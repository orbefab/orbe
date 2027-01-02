#!/usr/bin/env bash
# Tests scripts/ci-scope.sh. Each case commits a few paths to a scratch repo that holds a copy
# of the script, and checks the lines it prints. A git command that fails must leave it
# printing nothing and exiting 2. Then it checks merges from main's history, each with the lines
# its diff gives, when this checkout has those commits. A shallow checkout, as in CI's lint job,
# skips that part and says so. Last, it reads the repo paths each job's own files name, and
# requires that a change to one runs the job. scripts/check.sh lint runs this.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$PWD
failed=0

# The lines as one word each: T for true, f for false, in the script's order.
short() { sed 's/=true$/=T/; s/=false$/=f/' | tr '\n' ' ' | sed 's/ $//'; }

scratch=$(mktemp -d "${TMPDIR:-/tmp}/ci-scope-test.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
git -C "$scratch" init -q -b main
git -C "$scratch" config user.email ci-scope@test.invalid
git -C "$scratch" config user.name ci-scope
mkdir -p "$scratch/scripts"
cp scripts/ci-scope.sh "$scratch/scripts/"
git -C "$scratch" add scripts/ci-scope.sh
git -C "$scratch" commit -q -m base
base=$(git -C "$scratch" rev-parse HEAD)

# case <want> <path>...: commits the paths on a branch from base and checks the lines.
case_paths() {
  local want=$1 got head
  shift
  git -C "$scratch" checkout -q -B case "$base"
  for path in "$@"; do
    mkdir -p "$scratch/$(dirname "$path")"
    echo "$RANDOM" >>"$scratch/$path"
    git -C "$scratch" add "$path"
  done
  git -C "$scratch" commit -q -m case
  head=$(git -C "$scratch" rev-parse HEAD)
  got=$("$scratch/scripts/ci-scope.sh" "$base" "$head" | short)
  if [[ $got != "$want" ]]; then
    echo "ci-scope.test: $* gave $got, want $want" >&2
    failed=1
  fi
}

all_f="rust=f engine=f wasm=f viewer=f site=f home=f speed=f cad=f"
all_t="rust=T engine=T wasm=T viewer=T site=T home=T speed=T cad=T"
case_paths "$all_f" README.md AGENTS.md docs/decisions.md .github/workflows/release.yml
case_paths "rust=f engine=f wasm=f viewer=T site=T home=T speed=f cad=f" ruff.toml
case_paths "$all_t" Cargo.toml
case_paths "$all_t" .github/workflows/ci.yml
case_paths "$all_t" .github/actions/setup/action.yml
case_paths "$all_t" a-path-no-list-names
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=f cad=f" docs/engine/toolchains.md
case_paths "rust=T engine=f wasm=f viewer=f site=f home=f speed=f cad=f" docs/registry.md
case_paths "rust=T engine=f wasm=f viewer=f site=f home=f speed=f cad=f" .agents/skills/write-part/SKILL.md
case_paths "rust=f engine=f wasm=f viewer=f site=T home=f speed=f cad=f" apps/site/src/pages/home.tsx
case_paths "rust=f engine=f wasm=f viewer=f site=T home=f speed=f cad=f" .github/workflows/site.yml
case_paths "rust=f engine=f wasm=f viewer=f site=f home=T speed=f cad=f" apps/home/src/server.ts scripts/check-home.sh
case_paths "rust=f engine=f wasm=f viewer=f site=f home=T speed=f cad=f" .github/workflows/deploy-home.yml scripts/home-deployed.sh
case_paths "rust=f engine=f wasm=f viewer=T site=T home=T speed=f cad=f" packages/brand/src/header.tsx
case_paths "rust=T engine=f wasm=f viewer=T site=T home=T speed=T cad=f" skills/orbe/SKILL.md
case_paths "rust=f engine=f wasm=f viewer=T site=f home=f speed=f cad=f" apps/viewer/src/main.ts
case_paths "rust=f engine=f wasm=f viewer=T site=T home=T speed=f cad=f" e2e/support.ts
case_paths "rust=T engine=f wasm=T viewer=T site=T home=T speed=T cad=f" e2e/touch/knob.json
case_paths "rust=f engine=f wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/cad/__init__.py
case_paths "rust=f engine=f wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/tests/test_cable.py
case_paths "rust=f engine=f wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/uv.lock
case_paths "rust=f engine=f wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/fonts/LiberationSans-Regular.ttf
case_paths "rust=f engine=f wasm=T viewer=T site=T home=f speed=T cad=f" scripts/model.sh
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f" scripts/check.sh
case_paths "rust=T engine=f wasm=T viewer=T site=T home=f speed=T cad=f" blocks/nano-button-led/block.jsonc
case_paths "rust=T engine=f wasm=T viewer=T site=T home=f speed=T cad=f" apps/orbe/src/main.rs
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f" parts/led-5mm/part.jsonc
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=T" parts/usb-c-socket/model.py
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=T" parts/led-5mm/model.py
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f" packages/engine/src/lib.rs
case_paths "rust=T engine=f wasm=T viewer=T site=T home=f speed=f cad=f" packages/viewer/src/protocol.ts
case_paths "rust=f engine=f wasm=T viewer=T site=T home=T speed=f cad=f" pnpm-lock.yaml
case_paths "rust=f engine=f wasm=f viewer=T site=T home=f speed=f cad=f" apps/viewer/src/main.ts apps/site/src/pages/home.tsx
case_paths "rust=T engine=f wasm=T viewer=T site=T home=f speed=T cad=f" README.md apps/orbe/src/main.rs
# The engine circuit checks read the ROM and the stock sketches, and a pytest there runs
# compare-runs.sh.
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f" packages/scene/rom/esp32s3_rev0_rom.elf
case_paths "rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f" packages/scene/tests/fixtures/esp32s3-stock-blink/app.bin
case_paths "rust=T engine=f wasm=T viewer=T site=T home=f speed=T cad=f" packages/scene/src/lib.rs
case_paths "rust=f engine=T wasm=T viewer=T site=T home=f speed=T cad=f" scripts/compare-runs.sh
# A Rust test lists every SKILL.md in the repo, and cargo-machete every Cargo.toml. The engine
# list starts from the Rust one, so a stray SKILL.md runs the engine checks too.
case_paths "rust=T engine=T wasm=f viewer=f site=f home=f speed=f cad=f" docs/SKILL.md
case_paths "rust=T engine=T wasm=f viewer=f site=T home=f speed=f cad=f" apps/site/SKILL.md
case_paths "rust=T engine=T wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/deep/er/SKILL.md
case_paths "rust=T engine=T wasm=f viewer=f site=f home=f speed=f cad=T" packages/cad/Cargo.toml

# A diff with no path needs nothing. A clean worktree runs everything.
got=$("$scratch/scripts/ci-scope.sh" "$base" "$base" | short)
[[ $got == "$all_f" ]] || {
  echo "ci-scope.test: an empty diff gave $got" >&2
  failed=1
}
git -C "$scratch" checkout -q main
got=$(cd "$scratch" && scripts/ci-scope.sh --worktree main | short)
[[ $got == "$all_t" ]] || {
  echo "ci-scope.test: a clean worktree gave $got" >&2
  failed=1
}
echo x >"$scratch/README.md"
got=$(cd "$scratch" && scripts/ci-scope.sh --worktree main | short)
[[ $got == "$all_f" ]] || {
  echo "ci-scope.test: an untracked README.md gave $got" >&2
  failed=1
}
for args in "" "--worktree" "only-one" "--bad x" "no-such-commit $base"; do
  # The words are the arguments.
  # shellcheck disable=SC2086
  if "$scratch/scripts/ci-scope.sh" $args >/dev/null 2>&1; then
    echo "ci-scope.test: ci-scope.sh $args did not fail" >&2
    failed=1
  elif [[ $? -ne 2 ]]; then
    echo "ci-scope.test: ci-scope.sh $args did not exit 2" >&2
    failed=1
  fi
done

# refuses <what> <command>...: the command prints no line and exits 2.
refuses() {
  local what=$1 out code=0
  shift
  out=$("$@" 2>/dev/null) || code=$?
  if [[ $code -ne 2 || -n $out ]]; then
    echo "ci-scope.test: $what exited $code and printed '$(tr '\n' ' ' <<<"$out")', want 2 and nothing" >&2
    failed=1
  fi
}

# Two commits with no merge base, as a clone of depth 1 leaves them. git resolves both.
git -C "$scratch" checkout -q -B pr "$base"
echo x >"$scratch/Cargo.toml"
git -C "$scratch" add Cargo.toml
git -C "$scratch" commit -q -m pr
pr=$(git -C "$scratch" rev-parse HEAD)
git -C "$scratch" checkout -q main
git -C "$scratch" commit -q --allow-empty -m "main moved"
tip=$(git -C "$scratch" rev-parse HEAD)
shallow=$scratch/shallow
git init -q "$shallow"
for commit in "$tip" "$pr"; do
  git -C "$shallow" fetch -q --depth=1 "file://$scratch" "$commit"
done
git -C "$shallow" checkout -q "$pr"
refuses "two commits of a shallow clone" "$shallow/scripts/ci-scope.sh" "$tip" "$pr"
refuses "the worktree of a shallow clone" "$shallow/scripts/ci-scope.sh" --worktree "$tip"

# A git that fails on the command whose words FAIL_GIT starts with, and is git otherwise.
mkdir "$scratch/bin"
cat >"$scratch/bin/git" <<'EOF'
#!/usr/bin/env bash
if [[ "$*" == "$FAIL_GIT"* ]]; then
  echo "git: made to fail" >&2
  exit 128
fi
exec "$REAL_GIT" "$@"
EOF
chmod +x "$scratch/bin/git"
real_git=$(command -v git)
with_git() { REAL_GIT=$real_git FAIL_GIT=$1 PATH="$scratch/bin:$PATH" "${@:2}"; }
refuses "a failing diff of two commits" with_git "diff --name-only" "$scratch/scripts/ci-scope.sh" "$base" "$pr"
for command in "diff --name-only" "diff --cached" "ls-files --others"; do
  refuses "a failing git $command in the worktree" with_git "$command" "$scratch/scripts/ci-scope.sh" --worktree main
done
got=$(with_git "no such command" "$scratch/scripts/ci-scope.sh" "$base" "$pr" | short)
[[ $got == "$all_t" ]] || {
  echo "ci-scope.test: the stand-in git gave $got" >&2
  failed=1
}

# Merges from main, each with the lines its diff gives.
real=(
  "3e95a0d87053 rust=T engine=T wasm=T viewer=T site=T home=f speed=T cad=f"
  "d16637533604 rust=T engine=f wasm=T viewer=T site=T home=f speed=T cad=f"
  "2454b5f97381 rust=f engine=f wasm=T viewer=T site=T home=f speed=T cad=f"
  "e813450ff873 rust=f engine=f wasm=f viewer=f site=T home=f speed=f cad=f"
  "989718d2f10d rust=T engine=f wasm=f viewer=T site=T home=T speed=T cad=f"
  "9013dd524aad rust=f engine=f wasm=f viewer=T site=T home=T speed=f cad=f"
  "982e7d88f041 $all_f"
  "b81b5204c091 rust=T engine=f wasm=T viewer=T site=T home=T speed=f cad=f"
)
checked=0
for line in "${real[@]}"; do
  commit=${line%% *}
  want=${line#* }
  if ! git -C "$repo" rev-parse --verify --quiet "$commit^2^{commit}" >/dev/null; then
    continue
  fi
  got=$(scripts/ci-scope.sh "$commit^1" "$commit" | short)
  checked=$((checked + 1))
  if [[ $got != "$want" ]]; then
    echo "ci-scope.test: merge $commit gave $got, want $want" >&2
    failed=1
  fi
done
if [[ $checked -eq 0 ]]; then
  echo "ci-scope.test: this checkout has none of the ${#real[@]} merges, so only the scratch cases ran"
elif [[ $checked -ne ${#real[@]} ]]; then
  echo "ci-scope.test: checked $checked of the ${#real[@]} merges this checkout has"
fi

# reads <job> <pathspec>...: every tracked file or folder that a line of these files names, a
# comment aside, must run the job. A path a line builds from pieces is not found.
# shellcheck source=scripts/ci-scope.sh
source scripts/ci-scope.sh
tracked=$(git ls-files | awk -F/ '{
  path = $1
  for (i = 2; i <= NF + 1; i++) {
    if (!(path in seen)) { seen[path]; print path }
    path = path "/" $i
  }
}' | LC_ALL=C sort)
# Named and never read. The Rust files name these scripts in messages, and the two Blocks'
# firmware and the programs of packages/scene/tests/fixtures run in circuit tests that the Rust
# tests run and the engine circuit checks do not.
declare -A not_read=(
  [rust]="scripts/bless.sh scripts/model.sh scripts/site.sh scripts/tone-cases.sh"
  [engine]="blocks/nano-button-led/build/button.ino.hex blocks/nano-oled/build/hello.ino.hex packages/scene/tests/fixtures"
)
reads() {
  local job=$1 path named
  shift
  named=$(git ls-files -z -- "$@" | xargs -0 grep -IhvE '^[[:space:]]*(//|#[^![]|\*)' |
    grep -oE '[A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+)+' | sed -E 's#^(\.\./)+##; s#[./]+$##' | LC_ALL=C sort -u)
  named=$(LC_ALL=C comm -12 <(echo "$tracked") <(echo "$named"))
  if [[ -z $named ]]; then
    echo "ci-scope.test: the files of the $job job name no path" >&2
    failed=1
  fi
  while read -r path; do
    if "free_$job" "$path" && [[ " ${not_read[$job]:-} " != *" $path "* ]]; then
      echo "ci-scope.test: a file of the $job job names $path, and a change to it skips the job. Fix free_$job, or list it in not_read if the job never reads it." >&2
      failed=1
    fi
  done <<<"$named"
}
reads rust '*.rs' scripts/core-deps.sh
reads engine packages/engine/tests/circuit packages/engine/tests/support packages/engine/scripts
reads wasm '*/wasi-check.sh' packages/wasm scripts/{check-wasm,wasm,install-wasm-bindgen}.sh
reads viewer apps/viewer packages/viewer e2e scripts/{check-viewer,check-viewer-e2e,check-block,check-headed,e2e-args}.sh
reads site apps/site scripts/{check-site,site,registry,site-install,site-assemble,site-port,site-deploy-pointer}.sh
reads home apps/home packages/brand scripts/{check-home,home-deployed}.sh
reads speed scripts/block-timing.sh
# packages/cad builds its repo paths (`parts/<part>/model.py`, `fonts/`) from pieces, so no
# tracked path is named literally there.
[[ $failed -eq 0 ]] || exit 1
echo "ci-scope.test: ok"
