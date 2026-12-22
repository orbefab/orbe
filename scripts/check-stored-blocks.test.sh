#!/usr/bin/env bash
# Proves scripts/check-stored-blocks.py checks each Block an orbe from --since on installs, fails
# when there is none, and names a row with no `orbe`. A stand-in orbe installs the Block the
# registry it is given serves, and refuses the one named `broken`. The cases run at the same time.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cat >"$work/orbe" <<'ORBE'
#!/usr/bin/env bash
case $1 in
  --version) echo "orbe $FAKE_VERSION" ;;
  add) [[ $2 != broken ]] || { echo "error: $2 does not install" >&2; exit 1; } ;;
esac
ORBE
chmod +x "$work/orbe"

# expect <exit> <orbe> <rows> <text>...: the script's exit code with that orbe on a catalog of
# `rows`, and text it prints. A row is `<name>@<version>:<orbe>`, with no orbe for a row that
# names none.
expect() {
  local want=$1 version=$2 rows=$3 dir code=0 text
  shift 3
  dir=$(mktemp -d "$work/case.XXXXXX")
  mkdir "$dir/catalog"
  {
    printf '{"items":[{"type":"part","name":"led","version":"0.1.0","orbe":"1.0.0"}'
    for row in $rows; do
      printf ',{"type":"block","name":"%s","version":"%s"' "${row%@*}" "$(cut -d@ -f2 <<<"${row%:*}")"
      [[ -z ${row#*:} ]] || printf ',"orbe":"%s"' "${row#*:}"
      printf '}'
    done
    printf ']}\n'
  } >"$dir/catalog/index.json"
  FAKE_VERSION=$version scripts/check-stored-blocks.py "$work/orbe" "$dir/catalog" >"$dir/out" 2>&1 || code=$?
  for text in "$@"; do
    grep -qF -- "$text" "$dir/out" || code="$code, without \"$text\""
  done
  [[ $code == "$want" ]] || {
    echo "scripts/check-stored-blocks.test.sh: $rows with orbe $version: exit $code, not $want: $(cat "$dir/out")" >&2
    return 1
  }
}

none="the catalog stores no Block that orbe 1.0.0 or newer installs, so nothing was checked"
pids=()
# The 1.0.0 release adds to a catalog of older Blocks, and orbe 1.0.0 installs the newest of each.
expect 0 1.0.0 "a@0.1.0:0.12.0 a@0.2.0:0.13.0 b@0.1.0:1.0.0" \
  "a@0.2.0 checks" "b@0.1.0 checks" "2 of 2 Blocks installed since 1.0.0 check with orbe 1.0.0" &
pids+=($!)
# A Block published after, and one only a newer orbe reads, which is left out.
expect 0 1.1.0 "a@0.2.0:0.13.0 a@0.3.0:1.1.0 a@0.4.0:1.2.0" \
  "a@0.2.0 checks" "a@0.3.0 checks" "2 of 2 Blocks installed since 1.0.0 check with orbe 1.1.0" &
pids+=($!)
expect 1 1.0.0 "a@0.2.0:1.0.0 broken@0.1.0:1.0.0" "a@0.2.0 checks" "broken@0.1.0 does not check" &
pids+=($!)
# Nothing to check fails from 1.0.0 on, and is fine before it.
expect 1 1.0.0 "" "$none" &
pids+=($!)
expect 1 1.4.0 "a@0.2.0:2.0.0" "$none" &
pids+=($!)
expect 0 0.13.0 "a@0.2.0:0.13.0" "orbe 0.13.0 is older than 1.0.0, so there is no Block to check yet" &
pids+=($!)
expect 1 1.0.0 "a@0.2.0:" "the index row of a@0.2.0 names no \`orbe\`" &
pids+=($!)
for pid in "${pids[@]}"; do
  wait "$pid"
done

echo "scripts/check-stored-blocks.test.sh: ok"
