#!/usr/bin/env bash
# Draws each part's 3D model as main has it and as this checkout has it, one PNG a part.
# It draws with orbe's own renderer, so it opens no session and no browser.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  cat <<'USAGE'
usage: scripts/part-pictures.sh <id>...

Write .scratch/part-pictures/<id>.png for each part: main's model on top and this checkout's
below it. Each shows the viewer's usual view, a close-up of its middle and the view on a phone
416 px wide, under them the part from above, and under that its underside, turned over left to
right. A part much longer from front to back than it is wide shows its far half on the left and
its near half on the right.

main is origin/main as this checkout last fetched it. A part it does not have shows only the new
model. Build a changed part with scripts/model.sh <id> first.
USAGE
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  usage
  exit 0
fi
if [[ $# -eq 0 ]]; then
  usage >&2
  exit 2
fi
say() { echo "scripts/part-pictures.sh: $*" >&2; }

if ! command -v cargo >/dev/null 2>&1; then
  say "cargo is not installed. Install it from https://rustup.rs"
  exit 1
fi
if ! main=$(git rev-parse --verify --quiet --short 'origin/main^{commit}'); then
  say "this checkout has no origin/main. Run: git fetch origin main:refs/remotes/origin/main"
  exit 1
fi
sha256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1; }
for id in "$@"; do
  if [[ "$id" == -* || "$id" == */* || ! -f "parts/$id/part.jsonc" ]]; then
    say "parts/$id/part.jsonc does not exist"
    exit 1
  fi
  # The model on disk must be the one model.py draws now.
  if [[ -f "parts/$id/model.py" ]] && ! grep -qs "$(sha256 "parts/$id/model.py")" "parts/$id/asset.json"; then
    say "parts/$id/$id.glb is not built from its model.py. Run: scripts/model.sh $id"
    exit 1
  fi
done

out=.scratch/part-pictures
mkdir -p "$out"
old=$(mktemp -d "$out/main.XXXXXX")
trap 'rm -rf "$old"' EXIT
git archive origin/main parts | tar -x -C "$old"

scripts/queue.sh cargo build --quiet --locked -p orbe-render --example part_pictures
target=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
for id in "$@"; do
  bands=("new=parts")
  if [[ -f "$old/parts/$id/part.jsonc" ]]; then
    bands=("main $main=$old/parts" "${bands[@]}")
  else
    say "main has no $id, so the picture shows only the new model"
  fi
  scripts/queue.sh --light "$target/debug/examples/part_pictures" "$id" "$out/$id.png" "${bands[@]}"
  echo "$PWD/$out/$id.png"
done
