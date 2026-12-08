#!/usr/bin/env bash
# Writes <out>, the folder the site's deploy job uploads, from three sources:
# - <build>, the build job's dist/client. That job ran the workspace's npm packages, so only its
#   regular files at ordinary paths are taken.
# - <catalog>, the registry the catalog job built with no npm package. It is r/.
# - this checkout: apps/site/_headers is _headers, and with ORBE_SITE_INSTALL=1,
#   scripts/install.sh is install.sh.
#
# The build's own install.sh, _headers and r/ are left out. So is its .assetsignore, which the
# Cloudflare Vite plugin writes, and which must hold only that plugin's two lines. Anything else
# in <build> that could change what wrangler uploads, how Cloudflare serves the folder, or what
# /orbe/install.sh and /orbe/r/ answer fails the script, and <out> is not written:
# - a symlink, or any other file that is not regular;
# - a name that starts with a dot;
# - _redirects, _routes.json or _worker.js anywhere, and _headers below the top;
# - install.sh.html, anything under install.sh/, or r.html, which html_handling would serve at
#   /orbe/install.sh or /orbe/r in place of those two.
# A clean build has none of them, so one means the build is not what this commit builds.
#
# It also fails when a text file it takes shows an install command other than
# `curl -fsSL https://orbefab.com/orbe/install.sh | sh`, the README's. That is a curl or wget
# command, or a pipe into a shell, anywhere but in that exact line. A page is read as it shows:
# character references decoded, and once more with its tags removed. A page that is not UTF-8
# fails too.
#
# usage: scripts/site-assemble.sh <build> <catalog> <out>
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "usage: scripts/site-assemble.sh <build> <catalog> <out>" >&2
  exit 2
fi
build=$(realpath -m -- "$1")
catalog=$(realpath -m -- "$2")
out=$(realpath -m -- "$3")
cd "$(dirname "$0")/.."
install_line='curl -fsSL https://orbefab.com/orbe/install.sh | sh'

fail() {
  echo "scripts/site-assemble.sh: $1 Nothing was deployed." >&2
  exit 1
}

[[ ! -e $out && ! -L $out ]] || fail "$out already exists."
[[ -f $build/index.html && ! -L $build/index.html ]] || fail "$build is not a site build."
[[ -f $catalog/index.json ]] || fail "$catalog is not a registry build."

if [[ -e $build/.assetsignore || -L $build/.assetsignore ]]; then
  [[ -f $build/.assetsignore && ! -L $build/.assetsignore && $(cat "$build/.assetsignore") == $'wrangler.json\n.dev.vars' ]] ||
    fail "the build's .assetsignore is not the one the Cloudflare Vite plugin writes."
fi

files=$(mktemp)
trap 'rm -f "$files"' EXIT
while IFS= read -r -d '' path; do
  rel=${path#"$build/"}
  case $rel in
    .assetsignore | _headers | install.sh) continue ;;
    .* | */.*) fail "the build has $rel. A name that starts with a dot is not part of the site." ;;
    _redirects | */_redirects | _routes.json | */_routes.json | _worker.js | */_worker.js | _worker.js/* | */_worker.js/* | */_headers)
      fail "the build has $rel, which would change how the site is served." ;;
    install.sh.html | install.sh/* | r.html)
      fail "the build has $rel, which would answer in place of install.sh or r/." ;;
  esac
  if [[ -L $path ]]; then
    fail "the build has a symlink at $rel."
  elif [[ -d $path ]]; then
    continue
  elif [[ -f $path ]]; then
    printf '%s\0' "$rel" >> "$files"
  else
    fail "the build has $rel, which is not a regular file."
  fi
done < <(find "$build" -mindepth 1 \( -path "$build/r" -prune \) -o -print0)

# Prints each file of the list that shows an install command other than the line, and a
# page that is not UTF-8.
read -r -d '' commands <<'EOF' || true
import html, os, re, sys

build, line, listing = sys.argv[1:]
command = re.compile(r"(?<![\w.-])(curl|wget)\s|\|\s+(sudo\s+)?(ba|da|z|k)?sh\b", re.I)
# With the tags removed, the text beside a command touches it, so this one needs no word edges.
joined = re.compile(r"(curl|wget)\s|\|\s+(sudo\s+)?(ba|da|z|k)?sh", re.I)
# The line where it ends: at a tag, a quote, a line break or the end, so `| sh -s -- ...` stays.
exact = re.compile(re.escape(line) + r"(?=[<\"'`\r\n]|$)")
for rel in open(listing, "rb").read().split(b"\0"):
    if not rel:
        continue
    name = rel.decode("utf-8", "replace")
    data = open(os.path.join(build.encode(), rel), "rb").read()
    page = rel.endswith(b".html")
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        if page:
            print(f"{name} is not UTF-8")
        continue
    found = command.search(exact.sub("", text))
    if page:
        found = found or command.search(exact.sub("", html.unescape(text)))
        found = found or joined.search(html.unescape(re.sub(r"<[^>]*>", "", text)).replace(line, ""))
    if found:
        print(name)
EOF
shown=$(python3 -I -c "$commands" "$build" "$install_line" "$files") ||
  fail "could not read the build's files."
[[ -z $shown ]] ||
  fail "the build shows an install command that is not \`$install_line\`, or has a page that is not UTF-8: $(echo "$shown" | head -5 | paste -sd' ')."

mkdir -p "$out"
(cd "$build" && xargs -0 -r cp --parents --no-dereference -t "$out") < "$files"
cp -R --no-dereference "$catalog" "$out/r"
cp apps/site/_headers "$out/_headers"
if [[ ${ORBE_SITE_INSTALL:-} == 1 ]]; then
  cp scripts/install.sh "$out/install.sh"
  echo "scripts/site-assemble.sh: $out has the build's pages and files, r/ from the catalog, and install.sh and _headers from this commit"
else
  echo "scripts/site-assemble.sh: $out has the build's pages and files, r/ from the catalog, and _headers from this commit"
fi
