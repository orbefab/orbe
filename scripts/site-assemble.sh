#!/usr/bin/env bash
# Writes <out>, the folder the site's deploy job uploads, from three sources:
# - <build>, the build job's dist/client. That job ran the workspace's npm packages. Its pages,
#   scripts and other files are taken as they are, so they are as trusted as the workspace's
#   locked npm packages. Only its regular files at ordinary paths are taken.
# - <catalog>, the registry the catalog job built with no npm package. It is r/, and its
#   scripts/tree-sha256.sh hash must be <catalog-sha256>, which that job printed.
# - this checkout: apps/site/_headers is _headers, and with ORBE_SITE_INSTALL=1,
#   scripts/install.sh is install.sh.
#
# At _headers, install.sh and r the deploy puts its own, so the build's are left out. They must
# be what a clean build writes there: a regular file at the first two, a folder at r. Its
# .assetsignore, which the Cloudflare Vite plugin writes, is left out too, and must hold only
# that plugin's two lines. Anything else in <build> that could change what wrangler uploads,
# how Cloudflare serves the folder, or what /orbe/install.sh and /orbe/r/ answer fails the
# script, and <out> is not written:
# - a symlink, or anything else that is neither a regular file nor a folder;
# - a name that starts with a dot;
# - _redirects, _routes.json or _worker.js anywhere, and _headers below the top;
# - install.sh.html or r.html, which html_handling would serve at /orbe/install.sh or /orbe/r
#   in place of those two.
# A clean build has none of them, so one means the build is not what this commit builds.
#
# usage: scripts/site-assemble.sh <build> <catalog> <catalog-sha256> <out>
set -euo pipefail

if [[ $# -ne 4 ]]; then
  echo "usage: scripts/site-assemble.sh <build> <catalog> <catalog-sha256> <out>" >&2
  exit 2
fi
build=$(realpath -m -- "$1")
catalog=$(realpath -m -- "$2")
catalog_sha256=$3
out=$(realpath -m -- "$4")
cd "$(dirname "$0")/.."

fail() {
  echo "scripts/site-assemble.sh: $1 Nothing was deployed." >&2
  exit 1
}

[[ ! -e $out && ! -L $out ]] || fail "$out already exists."
[[ -f $build/index.html && ! -L $build/index.html ]] || fail "$build is not a site build."
[[ -f $catalog/index.json && ! -L $catalog/index.json ]] || fail "$catalog is not a registry build."
[[ $catalog_sha256 =~ ^[0-9a-f]{64}$ ]] || fail "the catalog's SHA-256 is missing."
sha256=$(scripts/tree-sha256.sh "$catalog") || fail "could not hash $catalog."
[[ $sha256 == "$catalog_sha256" ]] ||
  fail "$catalog hashes to $sha256, not $catalog_sha256, so it is not the registry the catalog job built."

if [[ -e $build/.assetsignore || -L $build/.assetsignore ]]; then
  [[ -f $build/.assetsignore && ! -L $build/.assetsignore && $(cat "$build/.assetsignore") == $'wrangler.json\n.dev.vars' ]] ||
    fail "the build's .assetsignore is not the one the Cloudflare Vite plugin writes."
fi

files=$(mktemp)
mkdir -p "$(dirname "$out")"
stage=$(mktemp -d "$out.XXXXXX")
trap 'rm -rf "$files" "$stage"' EXIT
# Each path is ./ and the name, so no name can read as an option to cp.
while IFS= read -r -d '' path; do
  rel=${path#./}
  if [[ -L $build/$rel ]]; then
    fail "the build has a symlink at $rel."
  elif [[ -f $build/$rel ]]; then
    kind='file'
  elif [[ -d $build/$rel ]]; then
    kind='folder'
  else
    fail "the build has $rel, which is neither a regular file nor a folder."
  fi
  case $kind:$rel in
    file:.assetsignore | file:_headers | file:install.sh | folder:r | *:r/*) continue ;;
    *:_headers | *:install.sh | *:r) fail "the build has a $kind at $rel, where the deploy puts its own." ;;
    *:.* | *:*/.*) fail "the build has $rel. A name that starts with a dot is not part of the site." ;;
    *:_redirects | *:*/_redirects | *:_routes.json | *:*/_routes.json | *:_worker.js | *:*/_worker.js | *:*/_headers)
      fail "the build has $rel, which would change how the site is served." ;;
    *:install.sh.html | *:r.html)
      fail "the build has $rel, which would answer in place of install.sh or r/." ;;
    file:*) printf '%s\0' "$path" >>"$files" ;;
  esac
done < <(cd "$build" && find . -mindepth 1 -print0)

(cd "$build" && xargs -0 -r cp --parents --no-dereference -t "$stage" --) <"$files"
[[ -f $stage/index.html ]] || fail "the copy of $build has no index.html."
cp -R --no-dereference -- "$catalog" "$stage/r"
cp -- apps/site/_headers "$stage/_headers"
if [[ ${ORBE_SITE_INSTALL:-} == 1 ]]; then
  cp -- scripts/install.sh "$stage/install.sh"
fi
chmod 755 "$stage"
mv -T -- "$stage" "$out"
if [[ ${ORBE_SITE_INSTALL:-} == 1 ]]; then
  echo "scripts/site-assemble.sh: $out has the build's pages and files, r/ from the catalog, and install.sh and _headers from this commit"
else
  echo "scripts/site-assemble.sh: $out has the build's pages and files, r/ from the catalog, and _headers from this commit"
fi
