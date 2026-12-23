#!/usr/bin/env bash
# Proves which stored catalog scripts/registry.sh builds a release on. A release from 1.0.0 on
# starts the catalog again in place of building on one of a release before 1.0.0, whichever way the
# catalog came, and builds on any later one. It fails on a catalog that does not tell. It runs the
# script in a small repo, with a stand-in cargo, curl and orbe, and a stand-in publish that prints
# what it was given. The cases run at the same time.
set -euo pipefail
cd "$(dirname "$0")/.."
unset ORBE_STORED_CATALOG

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo
mkdir -p "$repo/scripts" "$work/bin" "$work/target/debug"
cp scripts/registry.sh "$repo/scripts/"
echo 'check_lock() { :; }' >"$repo/scripts/check-lock.sh"
printf '[workspace.package]\nversion = "1.0.0"\n' >"$repo/Cargo.toml"
git -C "$repo" init -q
git -C "$repo" add -A
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m first
git -C "$repo" -c user.name=t -c user.email=t@t tag -a v0.13.0 -m v0.13.0

cat >"$work/bin/cargo" <<STUB
#!/usr/bin/env bash
[[ \$1 != metadata ]] || echo '{"target_directory":"$work/target"}'
STUB
# The newest published release's catalog is \$LATEST, a tar.gz. With none, the address answers 404.
cat >"$work/bin/curl" <<'STUB'
#!/usr/bin/env bash
while [[ $# -gt 0 ]]; do
  [[ $1 != -o ]] || out=$2
  shift
done
if [[ -n ${LATEST:-} ]]; then
  cp "$LATEST" "$out"
  printf 200
else
  printf 404
fi
STUB
printf '#!/usr/bin/env bash\n' >"$work/orbe"
cat >"$work/target/debug/publish" <<'STUB'
#!/usr/bin/env bash
on="nothing stored"
while [[ $# -gt 0 ]]; do
  case $1 in
    --stored) on=$(cat "$2/label") ;;
    --version) version=$2 ;;
  esac
  shift
done
echo "published $version on $on"
STUB
chmod +x "$work/bin/cargo" "$work/bin/curl" "$work/orbe" "$work/target/debug/publish"

# catalog <name> <orbe>...: a stored catalog with a row for each orbe, `-` for a row that names none.
catalog() {
  local name=$1 orbe rows=""
  shift
  mkdir "$work/$name"
  for orbe in "$@"; do
    rows+=",{\"name\":\"led\",\"version\":\"0.1.0\""
    [[ $orbe == - ]] || rows+=",\"orbe\":\"$orbe\""
    rows+="}"
  done
  printf '{"items":[%s]}\n' "${rows#,}" >"$work/$name/index.json"
  echo "$name" >"$work/$name/label"
  tar -czf "$work/$name.tar.gz" -C "$work/$name" .
}
catalog before 0.9.0 0.13.0
catalog first 1.0.0 1.0.0
catalog later 1.0.0 1.2.0 10.0.0
catalog both 0.13.0 1.0.0
catalog unnamed 1.0.0 -
catalog odd next
catalog empty
catalog broken 1.0.0
echo '{"items":' >"$work/broken/index.json"

# expect <exit> <text> [NAME=value]... [args]...: the script's exit code and text it prints.
expect() {
  local want=$1 text=$2 code=0 out
  shift 2
  local -a env=()
  while [[ ${1:-} == *=* ]]; do
    env+=("$1")
    shift
  done
  out=$(env "${env[@]}" PATH="$work/bin:$PATH" "$repo/scripts/registry.sh" "$@" "$work/orbe" "$work/out" 2>&1) || code=$?
  [[ $code == "$want" && $out == *"$text"* ]] || {
    echo "scripts/registry.test.sh: ${env[*]} $*: exit $code, not $want with \"$text\": $out" >&2
    return 1
  }
}

again="so the catalog of 1.0.0 starts again from the working tree"
unsure="cannot tell which release the stored catalog is from"
pids=()
run() {
  expect "$@" &
  pids+=($!)
}
# The published catalog, --stored and ORBE_STORED_CATALOG, each from before 1.0.0. The first takes
# the workspace version, which is newer than every tag.
run 0 "published 1.0.0 on nothing stored" LATEST="$work/before.tar.gz"
run 0 "$again" LATEST="$work/before.tar.gz"
run 0 "published 1.0.0 on nothing stored" --version 1.0.0 --stored "$work/before"
run 0 "published 1.0.0 on nothing stored" ORBE_STORED_CATALOG="$work/before" --version 1.0.0
run 0 "published 1.3.0 on nothing stored" --version 1.3.0 --stored "$work/before"
# A release before 1.0.0 builds on one, as it did.
run 0 "published 0.13.1 on before" LATEST="$work/before.tar.gz" --version 0.13.1
run 0 "published 0.14.0 on before" --version 0.14.0 --stored "$work/before"
# From then on each release builds on the one before.
run 0 "published 1.0.1 on first" LATEST="$work/first.tar.gz" --version 1.0.1
run 0 "published 1.0.1 on first" --version 1.0.1 --stored "$work/first"
run 0 "published 10.1.0 on later" --version 10.1.0 --stored "$work/later"
run 0 "published 1.0.0 on nothing stored" --version 1.0.0
run 0 "published 1.0.1 on nothing stored" --version 1.0.1 --stored none
# A catalog that does not tell, and what to do.
run 1 "$unsure" --version 1.0.0 --stored "$work/both"
run 1 "it holds records from before 1.0.0 and from after" --version 1.0.1 --stored "$work/both"
run 1 "led@0.1.0 names no orbe release" --version 1.0.1 --stored "$work/unnamed"
run 1 "led@0.1.0 names no orbe release" --version 1.0.1 --stored "$work/odd"
run 1 "it holds no record" --version 1.0.1 --stored "$work/empty"
run 1 "its index.json does not read" --version 1.0.1 --stored "$work/broken"
run 1 "or --stored none to start the catalog again" --version 1.0.1 --stored "$work/broken"
for pid in "${pids[@]}"; do
  wait "$pid"
done

echo "scripts/registry.test.sh: ok"
