#!/usr/bin/env bash
# Prints the version the next release takes, after the newest tag vX.Y.Z.
# It is a patch, X.Y.(Z+1), when nothing under packages/ and Cargo.lock changed
# since that tag, and otherwise a minor, X.(Y+1).0. With <rev> it compares that
# commit, such as origin/main. Without one it compares the working tree.
#
# usage: scripts/next-version.sh [<rev>]
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -gt 1 ]]; then
  echo "usage: scripts/next-version.sh [<rev>]" >&2
  exit 2
fi
rev=("$@")

newest=$(git tag -l 'v*' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true)
if [[ -z $newest ]]; then
  echo "scripts/next-version.sh: no release tag vX.Y.Z" >&2
  exit 1
fi
IFS=. read -r major minor patch <<< "${newest#v}"
if git diff --quiet "$newest" "${rev[@]}" -- packages/ Cargo.lock; then
  echo "$major.$minor.$((patch + 1))"
else
  echo "$major.$((minor + 1)).0"
fi
