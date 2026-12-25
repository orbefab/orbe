#!/usr/bin/env bash
# Bumps the workspace version in Cargo.toml, docs/engine/run-folder.md, Cargo.lock and the plugin's
# two plugin.json files, and fails unless Cargo.lock changes only the workspace crates' version lines.
# Usage: scripts/bump-version.sh X.Y.Z
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 1 || ! $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "usage: scripts/bump-version.sh X.Y.Z" >&2
  exit 2
fi
new=$1
plugins=(plugin/plugin.json plugin/.claude-plugin/plugin.json)
files=(Cargo.toml Cargo.lock docs/engine/run-folder.md "${plugins[@]}")
if ! git diff --quiet HEAD -- "${files[@]}"; then
  echo "bump-version.sh: ${files[*]} have uncommitted changes" >&2
  exit 1
fi

old=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
if [[ -z $old || $old == "$new" ]]; then
  echo "bump-version.sh: workspace version is '$old', nothing to bump to $new" >&2
  exit 1
fi

# `sed -i.bak` edits in place with GNU and BSD sed alike. A bare `-i` is GNU only.
sed -i.bak "/^\[workspace\.package\]/,/^\[/s/^version = \"$old\"$/version = \"$new\"/" Cargo.toml
sed -i.bak -e "s/\"engine_version\": \"$old\"/\"engine_version\": \"$new\"/" \
  -e "s/The current values are 0 and \`$old\`\./The current values are 0 and \`$new\`./" \
  docs/engine/run-folder.md
sed -i.bak "s/^  \"version\": \"$old\",$/  \"version\": \"$new\",/" "${plugins[@]}"
rm -f Cargo.toml.bak docs/engine/run-folder.md.bak "${plugins[@]/%/.bak}"
if [[ $(git diff --numstat -- docs/engine/run-folder.md | cut -f1) != 2 ]]; then
  echo "bump-version.sh: docs/engine/run-folder.md does not name $old twice" >&2
  exit 1
fi
if [[ $(git diff --numstat -- "${plugins[@]}" | cut -f1 | tr '\n' ' ') != "1 1 " ]]; then
  echo "bump-version.sh: ${plugins[*]} do not each name $old once" >&2
  exit 1
fi
cargo update --workspace --offline

other=$(git diff -U0 -- Cargo.lock | grep '^[-+][^-+]' | grep -vx -e "-version = \"$old\"" -e "+version = \"$new\"" || true)
if [[ -n $other ]]; then
  printf 'bump-version.sh: Cargo.lock changed more than workspace versions:\n%s\n' "$other" >&2
  exit 1
fi
echo "bumped $old -> $new"
