#!/usr/bin/env bash
# Proves scripts/site-assemble.sh copies every file of a clean build, names that read like cp
# options included, puts r/, _headers and install.sh from their own sources, and writes nothing
# when the build has something the deploy must not upload or the registry is not the one hashed.
# It runs the script on a small build and registry it writes.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fail() {
  echo "scripts/site-assemble.test.sh: $*" >&2
  exit 1
}

catalog=$work/catalog
mkdir -p "$catalog/files"
echo '{"items":[]}' >"$catalog/index.json"
echo part >"$catalog/files/abc"
sha256=$(scripts/tree-sha256.sh "$catalog")

clean=$work/clean
mkdir -p "$clean/assets" "$clean/parts/led" "$clean/r"
echo '<!doctype html><title>Get orbe</title>' >"$clean/index.html"
echo 'console.log(1)' >"$clean/assets/app.js"
echo '<p>led</p>' >"$clean/parts/led/index.html"
printf 'wrangler.json\n.dev.vars\n' >"$clean/.assetsignore"
echo '/orbe/* X-Evil: 1' >"$clean/_headers"
echo 'echo build' >"$clean/install.sh"
echo '{"items":["build"]}' >"$clean/r/index.json"
# GNU cp reads each of these as an option unless the name comes after -- or a path.
for name in --help --attributes-only --target-directory=.. -r; do
  echo "$name" >"$clean/$name"
done
echo deep >"$clean/parts/led/--help"

n=0
assemble() {
  n=$((n + 1))
  out=$work/out$n/client
  scripts/site-assemble.sh "$1" "$catalog" "${2:-$sha256}" "$out" >"$work/log" 2>&1
}

# The build's own install.sh, _headers, .assetsignore and r/ leave; the rest copies byte for byte.
expect=$work/expect
cp -R "$clean" "$expect"
rm -r "$expect/install.sh" "$expect/_headers" "$expect/.assetsignore" "$expect/r"
for install in 1 ''; do
  ORBE_SITE_INSTALL=$install assemble "$clean" || fail "it refused a clean build: $(cat "$work/log")"
  diff -r "$catalog" "$out/r" || fail "r/ is not the registry"
  cmp -s apps/site/_headers "$out/_headers" || fail "_headers is not apps/site/_headers"
  if [[ $install == 1 ]]; then
    cmp -s scripts/install.sh "$out/install.sh" || fail "install.sh is not scripts/install.sh"
  else
    [[ ! -e $out/install.sh ]] || fail "install.sh is there with ORBE_SITE_INSTALL unset"
  fi
  rm -rf "$out/r" "$out/_headers" "$out/install.sh"
  diff -r "$expect" "$out" || fail "the copy differs from the build"
done

# Each of these fails the script and leaves no folder behind.
refused() {
  local why=$1 build=$work/bad$n
  shift
  rm -rf "$build"
  cp -R "$clean" "$build"
  (cd "$build" && eval "$*")
  if assemble "$build"; then
    fail "it took a build with $why"
  fi
  [[ ! -e $work/out$n || -z $(ls -A "$work/out$n") ]] || fail "it left files behind for $why"
}
refused "_headers as a folder" 'rm _headers && mkdir _headers && echo x >_headers/x'
refused "install.sh as a folder" 'rm install.sh && mkdir install.sh && echo x >install.sh/index.html'
refused "r as a file" 'rm -r r && echo x >r'
refused "r as a symlink" 'rm -r r && ln -s parts r'
refused "a symlink in r/" 'ln -s ../index.html r/x.json'
refused "_headers as a symlink" 'rm _headers && ln -s index.html _headers'
refused "a symlinked file" 'ln -s index.html page.html'
refused "a symlinked folder" 'ln -s parts more'
refused "a FIFO" 'mkfifo pipe'
refused "a dotfile" 'echo x >.dev.vars'
refused "a dot folder" 'mkdir .well-known && echo x >.well-known/x'
refused "a longer .assetsignore" 'echo install.sh >>.assetsignore'
refused ".assetsignore as a folder" 'rm .assetsignore && mkdir .assetsignore'
refused "_redirects" 'echo "/orbe/install.sh https://example.com 302" >_redirects'
refused "_routes.json" 'echo {} >_routes.json'
refused "_worker.js" 'echo x >_worker.js'
refused "_worker.js as a folder" 'mkdir _worker.js && echo x >_worker.js/index.js'
refused "_headers below the top" 'echo x >parts/_headers'
refused "install.sh.html" 'echo x >install.sh.html'
refused "r.html" 'echo x >r.html'
refused "no index.html" 'rm index.html'

# A registry that is not the one the catalog job hashed fails too.
echo extra >"$catalog/files/def"
if assemble "$clean"; then
  fail "it took a registry with an added file"
fi
rm "$catalog/files/def"
echo changed >"$catalog/files/abc"
if assemble "$clean"; then
  fail "it took a registry with a changed file"
fi
if assemble "$clean" ''; then
  fail "it took a registry with no hash to check"
fi

echo "scripts/site-assemble.test.sh: ok"
