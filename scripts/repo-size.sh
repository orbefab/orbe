#!/usr/bin/env bash
# Fails when HEAD, packed as GitHub packs a repository to download, is over 45 MiB, and names the
# biggest files that are new or changed since <base>. Claude's plugin directory takes no
# repository over 50 MiB. scripts/esp32_programs.py keeps a compiled test program small.
#
#   scripts/repo-size.sh <base>
set -euo pipefail
cd "$(dirname "$0")/.."
base=${1:?usage: scripts/repo-size.sh <base>}
limit=45

size=$(git archive --format=zip HEAD | wc -c)
echo "The repository packs to $((size / 1048576)) MiB. The limit is $limit MiB."
((size > limit * 1048576)) || exit 0
echo "repo-size.sh: over the limit. The biggest new or changed files, in packed bytes:" >&2
git diff -z --name-only --no-renames --diff-filter=AM "$base" HEAD |
  while IFS= read -r -d '' path; do
    echo "$(git show "HEAD:$path" | gzip -c | wc -c) $path"
  done | sort -rn | sed -n 1,10p >&2
exit 1
