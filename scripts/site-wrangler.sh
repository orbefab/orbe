#!/usr/bin/env bash
# The deploy jobs of site.yml and deploy-home.yml install wrangler and nothing else, from
# .github/wrangler with `npm ci --ignore-scripts`. Its package-lock.json pins wrangler and every
# package under it by version and integrity hash, so a deploy job runs no package the lock does not name, and no install
# script. The workspace's pnpm install never runs there.
#
# `check` fails unless that lock's wrangler is the version and tarball pnpm-lock.yaml gives
# apps/site. `update` writes the lock again for the version pnpm-lock.yaml gives. Run it after
# a wrangler bump. It needs npm.
#
# usage: scripts/site-wrangler.sh check|update
set -euo pipefail
cd "$(dirname "$0")/.."

dir=.github/wrangler

fail() {
  echo "scripts/site-wrangler.sh: $1" >&2
  exit 1
}

# The version pnpm-lock.yaml resolves for apps/site's wrangler, without its peer suffix.
pnpm_version() {
  awk '/^  apps\/site:/ { s = 1; next }
    s && /^  [^ ]/ { s = 0 }
    s && /^      wrangler:/ { w = 1; next }
    w && /^        version:/ { print $2; exit }' pnpm-lock.yaml | sed 's/(.*//'
}

# The integrity pnpm-lock.yaml records for wrangler@<version>.
pnpm_integrity() {
  awk -v key="  wrangler@$1:" '$0 == key { s = 1; next }
    s { if (match($0, /integrity: [^,}]+/)) print substr($0, RSTART + 11, RLENGTH - 11); exit }' pnpm-lock.yaml
}

# A field of node_modules/wrangler in the npm lock.
npm_field() {
  awk -v field="\"$1\": " '/^    "node_modules\/wrangler": \{/ { s = 1; next }
    s && /^    }/ { exit }
    s && index($0, field) { sub(/.*": "/, ""); sub(/",?$/, ""); print; exit }' "$dir/package-lock.json"
}

version=$(pnpm_version)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "could not read apps/site's wrangler version from pnpm-lock.yaml"

case ${1:-} in
  check)
    [[ $# -eq 1 ]] || fail "usage: scripts/site-wrangler.sh check|update"
    fix="Run scripts/site-wrangler.sh update and commit $dir."
    want=$(grep -o '"wrangler": "[^"]*"' "$dir/package.json" | sed 's/.*: "//; s/"$//')
    [[ $want == "$version" ]] || fail "$dir/package.json asks for wrangler $want, and pnpm-lock.yaml has $version. $fix"
    got=$(npm_field version)
    [[ $got == "$version" ]] || fail "$dir/package-lock.json has wrangler ${got:-none}, and pnpm-lock.yaml has $version. $fix"
    integrity=$(pnpm_integrity "$version")
    [[ -n $integrity ]] || fail "could not read wrangler@$version's integrity from pnpm-lock.yaml"
    [[ $(npm_field integrity) == "$integrity" ]] || fail "$dir/package-lock.json and pnpm-lock.yaml name different wrangler@$version tarballs. $fix"
    ;;
  update)
    [[ $# -eq 1 ]] || fail "usage: scripts/site-wrangler.sh check|update"
    sed -i "s/\"wrangler\": \"[^\"]*\"/\"wrangler\": \"$version\"/" "$dir/package.json"
    rm -f "$dir/package-lock.json"
    (cd "$dir" && npm install --package-lock-only --ignore-scripts --no-audit --no-fund)
    "$0" check
    ;;
  *)
    fail "usage: scripts/site-wrangler.sh check|update"
    ;;
esac
