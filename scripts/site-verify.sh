#!/usr/bin/env bash
# Checks the site build in apps/site/dist/client before the deploy job uploads it. The job
# that built it ran the workspace's npm packages, so the deploy job trusts only what this
# script can hold to the checkout. It fails unless:
# - with ORBE_SITE_INSTALL=1, install.sh is scripts/install.sh byte for byte, and without
#   it there is no install.sh;
# - r/ is byte for byte <registry>, the registry a job with no npm package built;
# - there is no _redirects file, which could send a request for either somewhere else.
# The Worker and its config come from the checkout, so the build changes neither.
#
# usage: scripts/site-verify.sh <registry>
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 1 ]]; then
  echo "usage: scripts/site-verify.sh <registry>" >&2
  exit 2
fi
registry=$1
client=apps/site/dist/client

fail() {
  echo "scripts/site-verify.sh: $1 Nothing was deployed." >&2
  exit 1
}

[[ -f $client/index.html ]] || fail "$client is not a site build."
[[ -f $registry/index.json ]] || fail "$registry is not a registry build."

if [[ ${ORBE_SITE_INSTALL:-} == 1 ]]; then
  [[ -f $client/install.sh ]] || fail "the build has no install.sh, and ORBE_SITE_INSTALL is 1."
  cmp "$client/install.sh" scripts/install.sh ||
    fail "the build's install.sh differs from scripts/install.sh in this commit."
elif [[ -e $client/install.sh ]]; then
  fail "the build serves install.sh, and ORBE_SITE_INSTALL is not 1."
fi

if [[ -n $(find "$client" -name _redirects -print -quit) ]]; then
  fail "the build has a _redirects file, and the site has none."
fi

diff -rq --no-dereference "$registry" "$client/r" ||
  fail "the build's r/ differs from the registry built from this commit's tags."

echo "scripts/site-verify.sh: install.sh and r/ match this commit"
