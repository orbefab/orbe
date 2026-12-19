#!/usr/bin/env bash
# Draws the site's card pictures with `orbe render --cards` and packs them as pictures.tar.gz:
# parts/<id>.webp for each listed part with a model, drawn on its own as its part page shows it,
# and blocks/<id>.webp for each Block, drawn from its scene as it runs to its moment. orbe draws
# each as a PNG, and cwebp turns it into WebP. The Release workflow runs it on the tag's tree, the
# draft carries the archive beside catalog.tar.gz, and the Site workflow shows the pictures of the
# release whose catalog it deploys.
#
# Usage: scripts/pictures.sh <orbe> <pictures.tar.gz>
#
# Needs cwebp (`apt install webp`), or CWEBP naming it. The tar holds no time, owner, mode or
# order of its own, so no clock or umask reaches it. The PNGs are the same bytes on every run,
# and so are the WebP files of one cwebp.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 2 ]]; then
  echo "usage: scripts/pictures.sh <orbe> <pictures.tar.gz>" >&2
  exit 2
fi
orbe=$1
out=$2
cwebp=${CWEBP:-cwebp}
if ! command -v "$cwebp" >/dev/null 2>&1; then
  echo "scripts/pictures.sh: no cwebp. Install it (apt install webp), or set CWEBP." >&2
  exit 2
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
"$orbe" render --cards . --out "$work/png"
count=0
for png in "$work"/png/parts/*.png "$work"/png/blocks/*.png; do
  [[ -e $png ]] || continue
  rel=${png#"$work"/png/}
  mkdir -p "$work/webp/$(dirname "$rel")"
  # The quality the site's cards were drawn at, and full alpha around the part.
  "$cwebp" -quiet -q 86 -m 6 -alpha_q 100 "$png" -o "$work/webp/${rel%.png}.webp"
  count=$((count + 1))
done
mkdir -p "$(dirname "$out")"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX -C "$work/webp" -cf - . |
  gzip -n >"$out"
png_bytes=$(du -cb "$work"/png/*/*.png | tail -1 | cut -f1)
webp_bytes=$(du -cb "$work"/webp/*/*.webp | tail -1 | cut -f1)
echo "$out holds $count pictures, $webp_bytes bytes of WebP from $png_bytes bytes of PNG"
