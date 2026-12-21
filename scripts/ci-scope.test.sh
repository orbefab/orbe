#!/usr/bin/env bash
# Tests scripts/ci-scope.sh. Each case commits a few paths to a scratch repo that holds a copy
# of the script, and checks the six lines it prints. Then it checks merges from main's history,
# each with the lines its diff gives, when this checkout has those commits. A shallow checkout,
# as in CI's lint job, skips that part and says so. scripts/check.sh lint runs this.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=$PWD
failed=0

# The six lines as one word each: T for true, f for false, in the script's order.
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

all_f="rust=f engine=f wasm=f viewer=f site=f speed=f"
all_t="rust=T engine=T wasm=T viewer=T site=T speed=T"
case_paths "$all_f" README.md AGENTS.md docs/decisions.md .github/workflows/release.yml
case_paths "$all_t" Cargo.toml
case_paths "$all_t" .github/workflows/ci.yml
case_paths "$all_t" .github/actions/setup/action.yml
case_paths "$all_t" a-path-no-list-names
case_paths "rust=T engine=T wasm=T viewer=T site=T speed=f" docs/engine/toolchains.md
case_paths "rust=T engine=f wasm=f viewer=f site=f speed=f" docs/registry.md
case_paths "rust=T engine=f wasm=f viewer=f site=f speed=f" .agents/skills/write-part/SKILL.md
case_paths "rust=f engine=f wasm=f viewer=f site=T speed=f" apps/site/src/pages/home.tsx
case_paths "rust=f engine=f wasm=f viewer=f site=T speed=f" .github/workflows/site.yml
case_paths "rust=f engine=f wasm=f viewer=T site=f speed=f" apps/viewer/src/main.ts
case_paths "rust=f engine=f wasm=f viewer=T site=T speed=f" e2e/support.ts
case_paths "rust=T engine=f wasm=T viewer=T site=T speed=T" e2e/touch/knob.json
case_paths "$all_f" packages/cad/cad/__init__.py
case_paths "rust=f engine=f wasm=T viewer=T site=T speed=T" scripts/model.sh
case_paths "rust=T engine=T wasm=T viewer=T site=T speed=T" scripts/check.sh
case_paths "rust=T engine=f wasm=T viewer=T site=T speed=T" blocks/nano-button-led/block.jsonc
case_paths "rust=T engine=f wasm=T viewer=T site=T speed=T" apps/orbe/src/main.rs
case_paths "rust=T engine=T wasm=T viewer=T site=T speed=T" parts/led-5mm/part.jsonc
case_paths "rust=T engine=T wasm=T viewer=T site=T speed=T" packages/engine/src/lib.rs
case_paths "rust=T engine=f wasm=T viewer=T site=T speed=f" packages/viewer/src/protocol.ts
case_paths "rust=f engine=f wasm=T viewer=T site=T speed=f" pnpm-lock.yaml
case_paths "rust=f engine=f wasm=f viewer=T site=T speed=f" apps/viewer/src/main.ts apps/site/src/pages/home.tsx
case_paths "rust=T engine=f wasm=T viewer=T site=T speed=T" README.md apps/orbe/src/main.rs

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

# Merges from main, each with the lines its diff gives.
real=(
  "3e95a0d87053 $all_t"
  "d16637533604 rust=T engine=f wasm=T viewer=T site=T speed=T"
  "2454b5f97381 rust=f engine=f wasm=T viewer=T site=T speed=T"
  "e813450ff873 rust=f engine=f wasm=f viewer=f site=T speed=f"
  "989718d2f10d rust=T engine=f wasm=f viewer=T site=T speed=T"
  "9013dd524aad rust=f engine=f wasm=f viewer=T site=T speed=f"
  "982e7d88f041 $all_f"
  "b81b5204c091 rust=T engine=f wasm=T viewer=T site=T speed=f"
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
[[ $failed -eq 0 ]] || exit 1
echo "ci-scope.test: ok"
