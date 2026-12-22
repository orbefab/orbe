#!/usr/bin/env bash
# Builds the registry the next release serves: the working tree's parts and Blocks published
# onto the registry the site stores. A stored record at id@version keeps its bytes and its
# `orbe`. A new record needs the release, or the newer `orbe` of a record it depends on, as
# docs/registry.md#versions says. The run fails when the working tree changes a part or
# Block at a version the site stores, since the site keeps serving the stored bytes.
#
# The stored registry is the catalog.tar.gz of the newest published release, fetched from
# GitHub, or --stored <dir>, a folder of it unpacked, or ORBE_STORED_CATALOG naming one. With
# --stored none, or when no published release has a catalog.tar.gz, the catalog starts again
# from the working tree.
#
# --version names the release. The Release workflow passes the tag's version. Without it the
# release is the workspace version in Cargo.toml when it is newer than every tag, else the
# minor after the newest tag.
#
# usage: scripts/registry.sh [--stored <dir>|none] [--version X.Y.Z] <orbe> <out>
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  echo "usage: scripts/registry.sh [--stored <dir>|none] [--version X.Y.Z] <orbe> <out>" >&2
  exit 2
}

stored=${ORBE_STORED_CATALOG:-}
version=""
while [[ $# -gt 0 ]]; do
  case $1 in
    --stored)
      [[ $# -ge 2 ]] || usage
      stored=$2
      shift 2
      ;;
    --version)
      [[ $# -ge 2 ]] || usage
      version=$2
      shift 2
      ;;
    -*) usage ;;
    *) break ;;
  esac
done
[[ $# -eq 2 ]] || usage
orbe=$1
out=$2
if [[ ! -x $orbe ]]; then
  echo "scripts/registry.sh: $orbe is not an orbe binary" >&2
  exit 1
fi
if [[ -n $stored && $stored != none && ! -f $stored/index.json ]]; then
  echo "scripts/registry.sh: $stored holds no index.json, so it is not a stored registry" >&2
  exit 1
fi

if [[ -z $version ]]; then
  version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
  if [[ -z $(git tag -l 'v*' 2>/dev/null) ]]; then
    git fetch -q --tags origin 2>/dev/null || true
  fi
  newest=$(git tag -l 'v*' 2>/dev/null | sed -n 's/^v\([0-9]*\.[0-9]*\.[0-9]*\)$/\1/p' | sort -V | tail -n 1)
  if [[ -n $newest && $(printf '%s\n' "$newest" "$version" | sort -V | tail -n 1) == "$newest" ]]; then
    IFS=. read -r major minor _ <<<"$newest"
    version=$major.$((minor + 1)).0
  fi
fi
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "scripts/registry.sh: $version is not a release version such as 0.13.0" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ -z $stored ]]; then
  url=https://github.com/orbefab/orbe/releases/latest/download/catalog.tar.gz
  if ! code=$(curl -sSL --retry 3 --retry-delay 2 -o "$work/stored.tar.gz" -w '%{http_code}' "$url"); then
    echo "scripts/registry.sh: could not fetch $url, the registry the site stores." >&2
    echo "Connect and run it again, or pass --stored <dir> or --stored none." >&2
    exit 1
  fi
  case $code in
    200)
      stored=$work/stored
      mkdir "$stored"
      tar -xzf "$work/stored.tar.gz" -C "$stored" --no-same-owner --no-same-permissions
      ;;
    404)
      echo "scripts/registry.sh: no published release has a catalog.tar.gz, so the catalog starts again from the working tree" >&2
      stored=none
      ;;
    *)
      echo "scripts/registry.sh: $url answered $code" >&2
      exit 1
      ;;
  esac
fi
stored_args=()
if [[ $stored != none ]]; then
  stored_args=(--stored "$stored")
fi

"$orbe" registry build . "$work/tree"

# shellcheck source=scripts/check-lock.sh
source scripts/check-lock.sh
check_lock "scripts/registry.sh" "scripts/registry.sh"
# With -p orbe, cargo turns on the features `cargo build -p orbe` does, so publish reuses
# those built crates and builds only itself.
cargo build -p orbe -p orbe-registry --bin publish --locked
target=$(cargo metadata --format-version 1 --no-deps |
  sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
"$target/debug/publish" "${stored_args[@]}" --version "$version" --source . "$work/tree" "$out"
