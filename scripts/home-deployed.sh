#!/usr/bin/env bash
# Checks the home page at an address, such as https://orbefab.com or the Worker's own workers.dev
# address, right after a deploy. It exits 1 unless the page there is this checkout's commit and
# answers as docs/site.md, The home page, says. The build writes its commit to /commit.txt, and
# Cloudflare puts a deploy's files and its Worker live together, so that file tells which build the
# whole page is. Each check is tried again for a while, since a deploy takes a moment to show.
#
# usage: scripts/home-deployed.sh <address>
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 1 || ! $1 =~ ^https?://[^/]+/?$ ]]; then
  echo "usage: scripts/home-deployed.sh <address>, such as https://orbefab.com" >&2
  exit 2
fi
base=${1%/}
commit=$(git rev-parse HEAD)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# get <path> <status> [<content type>] [<curl argument>...]: saves the answer's body in $work/body,
# and fails unless it has that status and its content type starts with the one given.
get() {
  local path=$1 status=$2 type=${3:-} answer
  shift $(($# < 3 ? $# : 3))
  answer=$(curl -sS --max-time 30 -A orbe-home-check -o "$work/body" -w '%{http_code} %{content_type}' "$@" "$base$path") || return 1
  [[ $answer == "$status $type"* ]]
}

has() {
  grep -qF -- "$1" "$work/body"
}

commit_ok() {
  get /commit.txt 200 && [[ $(cat "$work/body") == "$commit" ]]
}

# The page, and each script and style it names.
page_ok() {
  local file files
  get / 200 text/html && has 'Copy for my agent' || return 1
  files=$(grep -oE '/assets/[A-Za-z0-9._-]+\.(js|css)' "$work/body" | sort -u)
  [[ $files == *.js* && $files == *.css* ]] || return 1
  for file in $files; do
    get "$file" 200 || return 1
  done
}

markdown_ok() {
  get / 200 text/markdown -H 'Accept: text/markdown' && has '# orbe'
}

llms_ok() {
  get /llms.txt 200 text/plain && has 'https://orbefab.com/orbe/install.sh'
}

# same <path> <file>: the address serves the repo's file.
same() {
  get "$1" 200 && cmp -s "$2" "$work/body"
}

# leads <path> <to>: a redirect, whose location may be a path or a whole address.
leads() {
  local answer
  answer=$(curl -sS --max-time 30 -A orbe-home-check -o /dev/null -w '%{http_code} %{redirect_url}' "$base$1") || return 1
  [[ $answer == "302 $2" ]]
}

missing_ok() {
  get /no-such-page 404 text/html && has '<title>Page not found | Orbefab</title>'
}

# check <tries> <what is wrong when it fails> <command>...
check() {
  local tries=$1 wrong=$2 i
  shift 2
  for ((i = 1; i <= tries; i++)); do
    if "$@"; then
      return 0
    fi
    [[ $i -eq $tries ]] || sleep 5
  done
  echo "scripts/home-deployed.sh: $base: $wrong" >&2
  exit 1
}

check 12 "/commit.txt is not $commit, so the page is another build" commit_ok
check 6 "/ is not the home page, or a script or style it names does not load" page_ok
check 6 "/ does not answer in Markdown when asked for it" markdown_ok
check 6 "/llms.txt does not say how to install orbe" llms_ok
check 6 "/sitemap.xml is not apps/home/public/sitemap.xml" same /sitemap.xml apps/home/public/sitemap.xml
check 6 "/logo.svg is not the brand's" same /logo.svg packages/brand/public/logo.svg
check 6 "/logo.png is not the brand's" same /logo.png packages/brand/public/logo.png
check 6 "/docs does not lead to /orbe/" leads /docs "$base/orbe/"
check 6 "/brand does not lead to the brand on GitHub" leads /brand https://github.com/orbefab/orbe/tree/main/packages/brand
check 6 "/no-such-page is not the home page's 404" missing_ok
echo "scripts/home-deployed.sh: $base is $commit, and every check passed"
