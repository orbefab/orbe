#!/usr/bin/env bash
# Prints one SHA-256 for the files in <dir>: each regular file's path below <dir> and its bytes.
# Two folders print the same hash only when they hold the same files with the same bytes.
# Folders count only through the files in them. It fails when <dir> holds a symlink or anything
# else that is neither a regular file nor a folder.
#
# The site workflow's catalog job prints this for the registry it built, as a job output. The
# deploy job's scripts/site-assemble.sh checks the registry it downloaded against it.
#
# usage: scripts/tree-sha256.sh <dir>
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: scripts/tree-sha256.sh <dir>" >&2
  exit 2
fi
[[ -d $1 && ! -L $1 ]] || {
  echo "scripts/tree-sha256.sh: $1 is not a folder" >&2
  exit 1
}
cd -- "$1"
other=$(find . -mindepth 1 ! -type f ! -type d -print -quit)
[[ -z $other ]] || {
  echo "scripts/tree-sha256.sh: $1 has ${other#./}, which is neither a regular file nor a folder" >&2
  exit 1
}
# Each file's line is its hash and its ./ path, ended by NUL, so any name hashes as itself.
find . -type f -print0 | xargs -0 -r sha256sum -z -- | LC_ALL=C sort -z | sha256sum | cut -c1-64
