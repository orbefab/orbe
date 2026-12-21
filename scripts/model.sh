#!/usr/bin/env bash
# Builds parts/<id>/model.py into parts/<id>/<id>.glb, then runs the asset step
# on those parts. Says to run scripts/check.sh fast when it finishes. Never installs anything.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  cat <<'EOF'
usage: scripts/model.sh <id>...
       scripts/model.sh --all

Build each part's model.py into parts/<id>/<id>.glb, then run the asset step on those parts.
Rebuild only the parts you changed. The same bytes on every run are proven on Linux x86_64.
--all builds every part that has model.py.
The parts build side by side, as many at once as ORBE_MODEL_JOBS says, or one per CPU.

Needs uv, Node 24, and the installed environments. This script does not install them.
EOF
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi
if [[ $# -eq 0 ]]; then
  usage >&2
  exit 2
fi

if ! command -v uv >/dev/null 2>&1; then
  echo "scripts/model.sh: uv is not installed. Install it from https://docs.astral.sh/uv/getting-started/installation/" >&2
  exit 1
fi
if ! command -v node >/dev/null 2>&1; then
  echo "scripts/model.sh: Node is not installed. Install Node 24." >&2
  exit 1
fi
node_major=$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || true)
node_major=${node_major//[^0-9]/}
if [[ -z "$node_major" || "$node_major" -lt 24 ]]; then
  echo "scripts/model.sh: Node 24 is required. Install Node 24." >&2
  exit 1
fi
if [[ ! -e packages/asset-step/node_modules/@gltf-transform/core && ! -e node_modules/@gltf-transform/core ]]; then
  echo "scripts/model.sh: Node dependencies are missing. Run: pnpm install --frozen-lockfile" >&2
  exit 1
fi
# Bytecode is not a published file of the part. Leaving it unwritten keeps the folder clean.
export PYTHONDONTWRITEBYTECODE=1
py=packages/cad/.venv/bin/python
if [[ ! -x "$py" ]] || ! UV_PYTHON_DOWNLOADS=never "$py" -c 'import build123d, cad' >/dev/null 2>&1; then
  echo "scripts/model.sh: the model environment is not installed. Run: uv sync --project packages/cad --frozen" >&2
  exit 1
fi

if [[ "$1" == "--all" ]]; then
  if [[ $# -ne 1 ]]; then
    usage >&2
    exit 2
  fi
  ids=()
  while IFS= read -r script; do
    ids+=("$(basename "$(dirname "$script")")")
  done < <(find parts -mindepth 2 -maxdepth 2 -name model.py | sort)
  if [[ ${#ids[@]} -eq 0 ]]; then
    echo "scripts/model.sh: no part has model.py" >&2
    exit 1
  fi
else
  ids=("$@")
fi

for id in "${ids[@]}"; do
  if [[ "$id" == -* || "$id" == */* || ! -f "parts/$id/model.py" ]]; then
    echo "scripts/model.sh: parts/$id/model.py does not exist" >&2
    exit 1
  fi
done

raw=$(mktemp -d)
logs=$(mktemp -d)
trap 'rm -rf "$raw" "$logs"' EXIT
# Each model.py writes only into its own folder, so the parts build side by side. Each part's
# output is printed whole, in the order of the ids, once its build ends.
jobs=${ORBE_MODEL_JOBS:-$(nproc 2>/dev/null || echo 1)}
if [[ ! "$jobs" =~ ^[1-9][0-9]*$ ]]; then
  echo "scripts/model.sh: ORBE_MODEL_JOBS must be a whole number of 1 or more" >&2
  exit 2
fi
build() {
  mkdir -p "$raw/$1"
  if UV_PYTHON_DOWNLOADS=never "$py" "parts/$1/model.py" "$raw/$1" >"$logs/$1" 2>&1; then
    touch "$logs/$1.ok"
  fi
}
running=0
for id in "${ids[@]}"; do
  if ((running >= jobs)); then
    wait -n || true
    running=$((running - 1))
  fi
  build "$id" &
  running=$((running + 1))
done
wait
failed=()
for id in "${ids[@]}"; do
  cat "$logs/$id"
  [[ -e "$logs/$id.ok" ]] || failed+=("$id")
done
if [[ ${#failed[@]} -gt 0 ]]; then
  echo "scripts/model.sh: model.py failed for: ${failed[*]}" >&2
  exit 1
fi

node packages/asset-step/asset-step.mjs --raw "$raw" "${ids[@]}"
echo "Run scripts/check.sh fast."
