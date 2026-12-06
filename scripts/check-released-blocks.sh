#!/usr/bin/env bash
# Checks that each released Block still passes its own tests on this tree's engine, as a user
# who runs `orbe add <block>` with a new orbe gets it. <registry> is a registry folder built
# from the release tags, such as the one scripts/site.sh writes, and <orbe> is this tree's build.
#
# For each Block in the registry, the newest version is the one `orbe add` installs. A Block
# whose blocks/<id>/block.jsonc has that same version is skipped: scripts/registry.sh refuses a
# published version with other files or other part versions, so it is the tree's Block, and the
# Rust test `each_block_passes` already plays it. Every other Block, one the tree has raised or
# removed, is installed into an empty folder with `orbe add` and must pass `orbe test` there.
# A failure names the Block and its version, prints that run's output, and exits 1 once every
# Block has run.
#
# Needs node. It installs nothing.
#
# usage: scripts/check-released-blocks.sh <orbe> <registry>
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 2 ]]; then
  echo "usage: scripts/check-released-blocks.sh <orbe> <registry>" >&2
  exit 2
fi
orbe=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
registry=$(cd "$2" && pwd)
if [[ ! -x $orbe ]]; then
  echo "check-released-blocks: $1 is not an orbe binary" >&2
  exit 1
fi
if [[ ! -f $registry/index.json ]]; then
  echo "check-released-blocks: $2 has no index.json" >&2
  exit 1
fi

# One line per Block: its id and its newest version in the registry.
# shellcheck disable=SC2016 # javascript
mapfile -t newest < <(node -e '
const index = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"));
for (const row of index.items) if (row.type === "block") console.log(`${row.name} ${row.version}`);
' "$registry/index.json" | sort -k1,1 -k2,2V | awk '{ last[$1] = $2 } END { for (id in last) print id, last[id] }' | sort)
if [[ ${#newest[@]} -eq 0 ]]; then
  echo "check-released-blocks: $2 lists no Block" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ORBE_REGISTRY="file://$registry/{name}.json"
ran=0
skipped=0
failed=()
for row in "${newest[@]}"; do
  id=${row% *}
  version=${row#* }
  card=blocks/$id/block.jsonc
  if [[ -f $card ]] && [[ $(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$card") == "$version" ]]; then
    skipped=$((skipped + 1))
    continue
  fi
  project=$work/$id
  mkdir -p "$project"
  log=$work/$id.log
  ran=$((ran + 1))
  if (cd "$project" && "$orbe" add "$id" && "$orbe" test) >"$log" 2>&1; then
    echo "check-released-blocks: $id@$version passes"
  else
    echo "check-released-blocks: $id@$version, as released, fails on this tree's engine:" >&2
    sed 's/^/  /' "$log" >&2
    failed+=("$id@$version")
  fi
done

echo "check-released-blocks: $ran released Blocks differ from the tree and ran, $skipped match it and the Rust tests play them"
if [[ ${#failed[@]} -gt 0 ]]; then
  echo "check-released-blocks: these released Blocks fail on this tree's engine: ${failed[*]}" >&2
  exit 1
fi
