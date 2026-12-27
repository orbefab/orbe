#!/usr/bin/env bash
# Warns when a pull request makes the repository more than 1 MiB bigger, packed as GitHub packs it
# to download, and names the biggest files that are new or changed since <base>. It never fails.
# scripts/esp32_programs.py keeps a compiled test program small.
#
#   scripts/repo-size.sh <base>
set -euo pipefail
cd "$(dirname "$0")/.."
base=${1:?usage: scripts/repo-size.sh <base>}
warn_kib=1024

packed_kib() { echo $(($(git archive --format=zip "$1" | wc -c) / 1024)); }
now=$(packed_kib HEAD)
grown=$((now - $(packed_kib "$base")))
echo "The repository packs to $((now / 1024)) MiB, $grown KiB more than before."
((grown > warn_kib)) || exit 0
echo "::warning title=The repository grows::This adds $grown KiB to its $((now / 1024)) MiB. The biggest new or changed files are in this step's log."
echo "The biggest new or changed files, in packed bytes:"
git diff -z --name-only --no-renames --diff-filter=AM "$base" HEAD |
  while IFS= read -r -d '' path; do
    echo "$(git show "HEAD:$path" | gzip -c | wc -c) $path"
  done | sort -rn | sed -n 1,10p
