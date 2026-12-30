#!/usr/bin/env bash
# Prints which CI jobs a diff needs to run.
# Usage:
#   scripts/ci-scope.sh <base> <head>
#   scripts/ci-scope.sh --worktree <base>
# Prints one `<name>=true|false` line for each of these, in this order:
#   rust    the Rust tests, and lint's Rust steps: rustfmt, clippy, cargo-machete and
#           scripts/core-deps.sh
#   engine  the engine circuit checks, `scripts/check.sh engine-circuits`
#   wasm    the WASI and wasm package checks, `scripts/check.sh engine-wasm`
#   viewer  the viewer checks and the Block browser suites
#   site    the site build and its suites
#   home    the home page's build and its browser tests
#   speed   the Block speed check
#   cad     the part model helper tests in `packages/cad/tests`
# With two commits, the diff is the changes <head> made since the merge base of the two
# commits; an empty diff prints every name false. With --worktree, it compares committed,
# staged, unstaged and untracked files against the merge base of <base> and HEAD; an empty diff
# prints every name true, so a clean checkout runs everything.
#
# A name is false only when every changed file is one that job never reads, as the lists
# below say. Any other file, such as Cargo.toml, .github/workflows/ci.yml, a file under
# .github/actions/ or a path not named here, sets every name true. Main and the nightly run
# run every job, whatever this prints.
#
# It prints nothing and exits 2 on an unknown argument, and whenever a git command fails, such
# as on a commit git cannot resolve or two commits with no merge base, as a shallow clone can
# leave them. A caller that reads its lines must fail or run everything then.
#
# Sourced, it only defines NAMES and the functions below, which is how scripts/ci-scope.test.sh
# asks about one path at a time.

NAMES=(rust engine wasm viewer site home speed cad)

under() {
  local path=$1 prefix=$2
  [[ $path == "$prefix" || ${path#"$prefix"/} != "$path" ]]
}

# Read by no job: the top-level notes, the docs no test reads, and .github/ files other
# than CI, its setup action and the two deploys. docs/engine/ and docs/registry.md are read
# by Rust tests.
none() {
  local path=$1
  case $path in
    README.md | AGENTS.md) return 0 ;;
    .github/workflows/ci.yml | .github/workflows/site.yml | .github/workflows/deploy-home.yml) return 1 ;;
  esac
  under "$path" docs/engine && return 1
  [[ $path != docs/registry.md ]] || return 1
  under "$path" docs && return 0
  under "$path" .github/actions && return 1
  under "$path" .github/wrangler && return 1
  under "$path" .github && return 0
  return 1
}

# The site's own source and its deploy, which only the site jobs read.
site_own() {
  local path=$1
  under "$path" apps/site || under "$path" .github/wrangler || [[ $path == .github/workflows/site.yml ]]
}

# The home page's own source, its check and its deploy, which only its own job reads.
home_own() {
  case $1 in
    scripts/check-home.sh | scripts/home-deployed.sh | .github/workflows/deploy-home.yml) return 0 ;;
  esac
  under "$1" apps/home
}

# The contributor skills. A Rust test checks their folders and links.
contributor_skills() {
  under "$1" .agents || under "$1" .claude
}

# Files only the Node, Python and browser checks read: the viewer page, the part models'
# source, the asset step, the brand, the browser suites and their config. e2e/touch/ is
# read by a Rust test too.
web_only() {
  local path=$1
  case $path in
    playwright.config.ts | knip.jsonc | ruff.toml) return 0 ;;
  esac
  under "$path" e2e/touch && return 1
  under "$path" apps/viewer || under "$path" packages/cad || under "$path" packages/asset-step ||
    under "$path" packages/brand || under "$path" e2e
}

# Scripts a Rust job runs or a Rust test reads. Every other script under scripts/ is shell
# that lint checks.
rust_script() {
  case $1 in
    scripts/check.sh | scripts/check-lock.sh | scripts/check-stored-blocks.py | scripts/ci-scope.sh) return 0 ;;
    scripts/core-deps.sh | scripts/install.sh) return 0 ;;
  esac
  return 1
}

# The Node packages, which no Rust build or Rust test reads.
node_packages() {
  case $1 in
    package.json | pnpm-lock.yaml | pnpm-workspace.yaml) return 0 ;;
  esac
  return 1
}

# Files cargo or a Rust test finds by name in the whole tree, wherever they are: cargo-machete
# reads each Cargo.toml, and a test in apps/orbe/tests/skills.rs lists each SKILL.md.
whole_tree() {
  case ${1##*/} in
    Cargo.toml | SKILL.md) return 0 ;;
  esac
  return 1
}

# Files the Rust tests and lint's Rust steps never read.
free_rust() {
  local path=$1
  whole_tree "$path" && return 1
  none "$path" || site_own "$path" || home_own "$path" || web_only "$path" || node_packages "$path" && return 0
  under "$path" scripts && ! rust_script "$path"
}

# Files the engine circuit checks never read. They build orbe-engine, the crates it runs and
# orbe-run, and read parts/ for the catalog sweep, the ESP32-S3 ROM in packages/scene/rom, the
# sketches in packages/scene/tests/fixtures, and scripts/compare-runs.sh, which a pytest runs.
# Not blocks/.
free_engine() {
  local path=$1
  under "$path" packages/scene/rom || under "$path" packages/scene/tests/fixtures && return 1
  [[ $path != scripts/compare-runs.sh ]] || return 1
  # Cargo loads every workspace manifest, whichever crate it builds.
  [[ ${path##*/} != Cargo.toml ]] || return 1
  free_rust "$path" || contributor_skills "$path" || [[ $path == docs/registry.md ]] && return 0
  under "$path" apps/orbe || under "$path" blocks || under "$path" skills || under "$path" e2e && return 0
  local crate
  for crate in scene registry session render wasm viewer; do
    under "$path" "packages/$crate" && return 0
  done
  return 1
}

# Files the WASI and wasm package checks never read.
free_wasm() {
  local path=$1
  none "$path" || site_own "$path" || home_own "$path" || web_only "$path" || contributor_skills "$path" && return 0
  under "$path" skills || [[ $path == docs/registry.md ]]
}

# Files the viewer checks and the Block browser suites never read.
free_viewer() {
  local path=$1
  none "$path" || site_own "$path" || home_own "$path" || contributor_skills "$path" || [[ $path == docs/registry.md ]] && return 0
  under "$path" packages/cad || under "$path" packages/asset-step
}

# Files the site build and its suites never read. The site uses packages/viewer, not the
# viewer page in apps/viewer.
free_site() {
  local path=$1
  none "$path" || home_own "$path" || contributor_skills "$path" || [[ $path == docs/registry.md ]] && return 0
  under "$path" apps/viewer || under "$path" packages/cad
}

# Files the home page's build and its browser tests never read. They read apps/home,
# packages/brand, the orbe skill, the Node packages, the config they extend and the scripts
# scripts/check-home.sh runs.
free_home() {
  local path=$1
  case $path in
    skills/orbe/SKILL.md | packages/viewer/tsconfig.json | packages/viewer/src/registry.ts) return 1 ;;
    scripts/check-home.sh | scripts/home-deployed.sh | scripts/check-lock.sh | scripts/need-node-deps.sh | scripts/site-port.sh) return 1 ;;
    docs/registry.md) return 0 ;;
  esac
  none "$path" || site_own "$path" || contributor_skills "$path" && return 0
  local folder
  for folder in apps/orbe apps/viewer blocks docs parts scripts skills; do
    under "$path" "$folder" && return 0
  done
  # Every package but the brand is the simulator, its viewer or a tool for parts.
  under "$path" packages && ! under "$path" packages/brand
}

# Files the Block speed check never reads: it builds release orbe and times every Block.
free_speed() {
  local path=$1
  none "$path" || site_own "$path" || home_own "$path" || web_only "$path" || node_packages "$path" || contributor_skills "$path" && return 0
  under "$path" docs || under "$path" packages/viewer
}

# Files the part model helper tests in packages/cad/tests never read. They read packages/cad
# and the parts/*/model.py modules they import.
free_cad() {
  local path=$1
  under "$path" packages/cad && return 1
  [[ $path == parts/*/model.py ]] && return 1
  case $path in
    playwright.config.ts | knip.jsonc | ruff.toml) return 0 ;;
  esac
  none "$path" || site_own "$path" || home_own "$path" || node_packages "$path" || contributor_skills "$path" && return 0
  local folder
  for folder in apps blocks docs e2e packages parts scripts skills; do
    under "$path" "$folder" && return 0
  done
  return 1
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then
  return 0
fi

set -euo pipefail
cd "$(dirname "$0")/.."

mode=commits
if [[ $# -eq 2 && $1 == --worktree && -n ${2:-} ]]; then
  mode=worktree
  if ! base=$(git merge-base "$2" HEAD 2>/dev/null); then
    echo "ci-scope: cannot resolve merge base of $2 and HEAD" >&2
    exit 2
  fi
  # Joined with &&, since errexit is off in a command substitution, where a failure of any
  # but the last command would be lost.
  changed_paths() {
    git diff --name-only --no-renames "$base" &&
      git diff --cached --name-only --no-renames "$base" &&
      git ls-files --others --exclude-standard
  }
elif [[ $# -eq 2 && -n ${1:-} && -n ${2:-} && $1 != -* ]]; then
  if ! base=$(git merge-base "$1^{commit}" "$2^{commit}" 2>/dev/null); then
    echo "ci-scope: cannot resolve merge base of $1 and $2" >&2
    exit 2
  fi
  head=$2
  changed_paths() {
    git diff --name-only --no-renames "$base" "$head"
  }
else
  echo "usage: scripts/ci-scope.sh <base> <head> | --worktree <base>" >&2
  exit 2
fi

# Read whole before the loop. A process substitution would drop its exit code, and a git
# failure would then print every name false.
if ! paths=$(changed_paths); then
  echo "ci-scope: git could not list the changed files" >&2
  exit 2
fi

declare -A need=()
for name in "${NAMES[@]}"; do
  need[$name]=false
done
saw_path=0
while IFS= read -r path; do
  [[ -n $path ]] || continue
  saw_path=1
  for name in "${NAMES[@]}"; do
    [[ ${need[$name]} == false ]] || continue
    "free_$name" "$path" || need[$name]=true
  done
done <<<"$paths"
for name in "${NAMES[@]}"; do
  if [[ $mode == worktree && $saw_path -eq 0 ]]; then
    need[$name]=true
  fi
  echo "$name=${need[$name]}"
done
