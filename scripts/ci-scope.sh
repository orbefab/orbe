#!/usr/bin/env bash
# Prints which slow CI jobs a diff needs to run.
# Usage:
#   scripts/ci-scope.sh <base> <head>
#   scripts/ci-scope.sh --worktree <base>
# Prints `engine=true|false` and `site=true|false`. With two commits, the diff
# is the changes <head> made since the merge base of the two commits; an empty
# diff prints `engine=false` and `site=false`. With --worktree, it compares
# committed, staged, unstaged and untracked files against the merge base of
# <base> and HEAD; an empty diff prints `engine=true` and `site=true` so a
# clean checkout runs everything.
#
# Both outputs are `false` when every changed file is README.md, AGENTS.md,
# under .agents/skills/, under .claude/skills/, under docs/ except
# docs/engine/diagnostics.md, docs/engine/netlist.md and
# docs/engine/run-folder.md (read by packages/engine tests), or under .github/
# except .github/workflows/ci.yml and .github/actions/. Files under apps/site/
# also skip `engine` (the engine jobs, viewer jobs, and `scripts/check.sh fast`
# Rust checks), while still setting `site=true` so the site build and tests run.
# .github/workflows/site.yml and .github/wrangler/, which the site deploy runs,
# count as files under apps/site/.
# parts/, blocks/, packages/, apps/orbe/, apps/viewer/, skills/orbe/ and the
# rest of what the engine, the wasm build, the viewer or the site reads set
# both `engine=true` and `site=true`. An unknown argument, or a commit git
# cannot resolve, exits 2.
set -euo pipefail
cd "$(dirname "$0")/.."

mode=commits
if [[ $# -eq 2 && $1 == --worktree && -n ${2:-} ]]; then
  mode=worktree
  if ! base=$(git merge-base "$2" HEAD 2>/dev/null); then
    echo "ci-scope: cannot resolve merge base of $2 and HEAD" >&2
    exit 2
  fi
  changed_paths() {
    git diff --name-only --no-renames "$base"
    git diff --cached --name-only --no-renames "$base"
    git ls-files --others --exclude-standard
  }
elif [[ $# -eq 2 && -n ${1:-} && -n ${2:-} && $1 != -* ]]; then
  if ! git rev-parse --verify --quiet "$1^{commit}" >/dev/null || ! git rev-parse --verify --quiet "$2^{commit}" >/dev/null; then
    echo "ci-scope: cannot resolve $1 or $2" >&2
    exit 2
  fi
  base=$1
  head=$2
  changed_paths() {
    git diff --name-only --no-renames "$base...$head"
  }
else
  echo "usage: scripts/ci-scope.sh <base> <head> | --worktree <base>" >&2
  exit 2
fi

under() {
  local path=$1 prefix=$2
  [[ $path == "$prefix" || ${path#"$prefix"/} != "$path" ]]
}

# A file every slow CI job (engine, viewer and site) can skip. ci.yml and
# .github/actions/ change how CI runs, and three files under docs/engine/ are
# read by packages/engine tests.
skippable() {
  local path=$1
  case "$path" in
    README.md | AGENTS.md) return 0 ;;
    .github/workflows/ci.yml) return 1 ;;
    docs/engine/diagnostics.md | docs/engine/netlist.md | docs/engine/run-folder.md) return 1 ;;
  esac
  under "$path" .github/actions && return 1
  # site.yml and .github/wrangler/ change how the site deploys.
  [[ $path != .github/workflows/site.yml ]] || return 1
  under "$path" .github/wrangler && return 1
  under "$path" .agents/skills && return 0
  under "$path" .claude/skills && return 0
  under "$path" docs && return 0
  under "$path" .github && return 0
  return 1
}

# A file only the site build and its deploy read.
site_only() {
  local path=$1
  under "$path" apps/site || under "$path" .github/wrangler || [[ $path == .github/workflows/site.yml ]]
}

engine=false
site=false
saw_path=0
while IFS= read -r path; do
  [[ -n $path ]] || continue
  saw_path=1
  if skippable "$path"; then
    continue
  fi
  site=true
  if ! site_only "$path"; then
    engine=true
    break
  fi
done < <(changed_paths)
if [[ $mode == worktree && $saw_path -eq 0 ]]; then
  engine=true
  site=true
fi
echo "engine=$engine"
echo "site=$site"
