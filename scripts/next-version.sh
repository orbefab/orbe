#!/usr/bin/env bash
# Prints the version the next release takes, after the newest tag vX.Y.Z.
#
# usage: scripts/next-version.sh [--no-run] [--since <tag>] [<rev>]
#
# The release is a minor, X.(Y+1).0, when one of these changed since that tag, and a patch,
# X.Y.(Z+1), otherwise. Stdout is the version alone. Stderr says why.
#
# 1. A format version. These are the lines `pub const PART_FORMATS: &[u32] = &[...]` and
#    `pub const SCENE_FORMATS: &[u32] = &[...]` in packages/scene/src/model.rs, which a default
#    build reads, `pub const VERSIONS` in packages/engine/src/netlist.rs, `pub const
#    FORMAT_VERSION` in packages/engine/src/run_folder/mod.rs and `pub const FORMAT` in
#    packages/registry/src/lib.rs. A line that is gone counts as changed.
# 2. The CLI output the repo pins. These are the lines of every ```console block in
#    apps/orbe/skills/*.md, which the skills test runs against the binary and matches line for
#    line, with each X.Y.Z masked, since a part's version shows there and changes with the
#    part. Then the `<code> <file>:<line>:<col>` of each finding in each
#    packages/scene/tests/bad/*/expect that both commits hold, which `orbe check` prints. A new
#    case is new coverage, so only a case both hold counts. Then the `pub const EXIT_` lines in
#    packages/session/src/lib.rs, the exit codes.
# 3. A run result. When none of the Rust that orbe, orbe-run and the netlist resolve are built
#    from changed, every binary a run uses is the same, so nothing runs. That Rust is
#    packages/ and apps/orbe/, but for the TypeScript and CAD packages packages/viewer, cad,
#    brand and asset-step, Markdown and tests/ folders, and Cargo.toml, Cargo.lock and
#    rust-toolchain.toml. Otherwise scripts/main-baseline.sh gives the scripts/run-hashes.sh output of
#    the tag and of <rev>, built once per commit and cached, and the script compares the lines
#    whose runs read the same inputs at both commits:
#      circuits/<name>/...       when packages/engine/tests/circuits/<name>/ did not change;
#      blocks/<id>/netlist.json  when no file the resolve reads changed: blocks/<id>/ but its
#                                block.jsonc, README.md and firmware/ sources, and each part its
#                                scene reaches by "type", all the way down, but its 3D model
#                                (model.py, asset.json and *.glb) and its LICENSE*, NOTICE*
#                                and REUSE.toml. Its <id>.anchors.json counts, since
#                                placement on a breadboard reads it;
#      blocks/<id>/run/...       when blocks/<id>/netlist.json has the same hash at both;
#      blocks/<id>/orbe-test     when that netlist hash is the same and blocks/<id>/tests/ did
#                                not change.
#    Each run's manifest.json line is left out. It holds the engine version, which the version
#    bump changes, and the input, blobs, seed and formats, which the other lines and the format
#    check cover. One differing line makes a minor, and so does a comparison with no line in it.
#
# <rev> is the commit to compare, such as origin/main. Without it the script reads the working
# tree, which cannot run, so code changes there make a minor, as --no-run does. --no-run never
# runs. It names the minor whenever a run would decide, which is the most a run could give.
# scripts/registry.sh passes it, since a site build must not build two commits. It names this
# version only on a format no tag reads, and a new format makes a minor at once.
# --since <tag> compares against that tag instead of the newest, to check a past release.
#
# A commit main-baseline.sh has not cached takes it about five minutes, under the shared check
# lock. ORBE_BASELINE_DIR chooses its cache, as main-baseline.sh says.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

usage() {
  echo "usage: scripts/next-version.sh [--no-run] [--since <tag>] [<rev>]" >&2
  exit 2
}

no_run=0
since=""
rev=""
while [[ $# -gt 0 ]]; do
  case $1 in
    --no-run)
      no_run=1
      shift
      ;;
    --since)
      [[ $# -ge 2 ]] || usage
      since=$2
      shift 2
      ;;
    -*) usage ;;
    *)
      [[ -z $rev ]] || usage
      rev=$1
      shift
      ;;
  esac
done

if [[ -z $since ]]; then
  since=$(git tag -l 'v*' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true)
  if [[ -z $since ]]; then
    echo "scripts/next-version.sh: no release tag vX.Y.Z" >&2
    exit 1
  fi
elif ! [[ $since =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || ! git rev-parse -q --verify "refs/tags/$since" >/dev/null; then
  echo "scripts/next-version.sh: $since is not a release tag vX.Y.Z here. Run git fetch --tags and re-run." >&2
  exit 1
fi
if [[ -n $rev ]] && ! git rev-parse -q --verify "${rev}^{commit}" >/dev/null; then
  echo "scripts/next-version.sh: $rev is not a commit here. Run git fetch and re-run." >&2
  exit 1
fi
IFS=. read -r major minor patch <<<"${since#v}"
patch_version="$major.$minor.$((patch + 1))"
minor_version="$major.$((minor + 1)).0"

say() {
  echo "next-version: $*" >&2
}

minor() {
  say "$minor_version is a minor, since $*"
  echo "$minor_version"
  exit 0
}

# show <commit or empty> <path>: the file at that commit, or in the working tree.
show() {
  if [[ -n $1 ]]; then
    git show "$1:$2" 2>/dev/null || true
  else
    cat "$2" 2>/dev/null || true
  fi
}

# files <commit or empty> <path>: the tracked files under path.
files() {
  if [[ -n $1 ]]; then
    git ls-tree -r --name-only "$1" -- "$2"
  else
    git ls-files -- "$2"
  fi
}

pin() {
  show "$1" "$2" | grep -E "$3" || true
}

formats() {
  pin "$1" packages/scene/src/model.rs '^pub const (PART|SCENE)_FORMATS: &\[u32\] = &\['
  pin "$1" packages/engine/src/netlist.rs '^pub const VERSIONS:'
  pin "$1" packages/engine/src/run_folder/mod.rs '^pub const FORMAT_VERSION:'
  pin "$1" packages/registry/src/lib.rs '^pub const FORMAT:'
}

console() {
  local file
  while IFS= read -r file; do
    [[ $file == *.md ]] || continue
    echo "== $file"
    show "$1" "$file" | awk '/^```console/ { on = 1; next } /^```/ { on = 0 } on' |
      sed -E 's/[0-9]+\.[0-9]+\.[0-9]+/X.Y.Z/g'
  done < <(files "$1" apps/orbe/skills)
}

expects() {
  files "$1" packages/scene/tests/bad | grep '/expect$' | sort || true
}

findings() {
  local file
  while IFS= read -r file; do
    [[ -n $file ]] || continue
    echo "== $file"
    show "$1" "$file" | sed 's/ |.*//'
  done
}

exits() {
  pin "$1" packages/session/src/lib.rs '^pub const EXIT_'
}

if ! diff -u <(formats "$since") <(formats "$rev") >&2; then
  minor "a format version changed (the lines above)"
fi
if ! diff -u <(console "$since") <(console "$rev") >&2; then
  minor "the output a CLI skill's console block pins changed (the lines above)"
fi
both=$(comm -12 <(expects "$since") <(expects "$rev"))
if ! diff -u <(findings "$since" <<<"$both") <(findings "$rev" <<<"$both") >&2; then
  minor "a finding an existing packages/scene/tests/bad case pins changed (the lines above)"
fi
if ! diff -u <(exits "$since") <(exits "$rev") >&2; then
  minor "an exit code changed (the lines above)"
fi

built_from=(
  packages apps/orbe Cargo.toml Cargo.lock rust-toolchain.toml
  ':(exclude)packages/viewer' ':(exclude)packages/cad' ':(exclude)packages/brand'
  ':(exclude)packages/asset-step' ':(exclude,glob)**/*.md' ':(exclude,glob)**/tests/**'
)
if git diff --quiet "$since" ${rev:+"$rev"} -- "${built_from[@]}"; then
  say "$patch_version is a patch: no format or pinned CLI output changed, and none of the Rust the binaries are built from changed since $since"
  echo "$patch_version"
  exit 0
fi
if ((no_run)); then
  minor "code changed since $since and --no-run does not compare run results"
fi
if [[ -z $rev ]]; then
  minor "code changed since $since and the working tree cannot run. Pass a commit to compare run results"
fi

say "code changed since $since, so it compares the run results of $since and $rev"
old=$(scripts/main-baseline.sh "$since")
new=$(scripts/main-baseline.sh "$rev")
changed=$(mktemp)
trap 'rm -f "$changed"' EXIT
git diff --name-only --no-renames "$since" "$rev" >"$changed"

set +e
python3 - "$old/run-hashes" "$new/run-hashes" "$changed" "$since" "$rev" <<'PY'
import re
import subprocess
import sys

old_path, new_path, changed_path, since, rev = sys.argv[1:]
TYPE = re.compile(r'"type"\s*:\s*"([a-z0-9][a-z0-9-]*)"')


def manifest(path):
    lines = {}
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            digest, _, name = line.rstrip("\n").partition("  ")
            if name:
                lines[name] = digest
    return lines


old, new = manifest(old_path), manifest(new_path)
with open(changed_path, encoding="utf-8") as handle:
    changed = [line.rstrip("\n") for line in handle if line.strip()]


def changed_under(prefix, skip=lambda rest: False):
    return any(
        path.startswith(prefix) and not skip(path[len(prefix):]) for path in changed
    )


def show(commit, path):
    done = subprocess.run(
        ["git", "show", f"{commit}:{path}"], capture_output=True, text=True
    )
    return done.stdout if done.returncode == 0 else ""


def reached(commit, block):
    """Each part the Block's scene names by "type", and each part those name, at commit."""
    seen, todo = set(), TYPE.findall(show(commit, f"blocks/{block}/scene.jsonc"))
    while todo:
        part = todo.pop()
        if part in seen:
            continue
        text = show(commit, f"parts/{part}/part.jsonc")
        if not text:
            continue
        seen.add(part)
        todo.extend(TYPE.findall(text))
    return seen


def block_skip(rest):
    return rest in ("block.jsonc", "README.md") or rest.startswith("firmware/")


def part_skip(rest):
    name = rest.rsplit("/", 1)[-1]
    return (
        name in ("model.py", "asset.json")
        or name.endswith(".glb")
        or name.startswith(("LICENSE", "NOTICE"))
        or name == "REUSE.toml"
    )


def inputs_same(block):
    if changed_under(f"blocks/{block}/", block_skip):
        return False
    parts = reached(since, block) | reached(rev, block)
    return not any(changed_under(f"parts/{part}/", part_skip) for part in parts)


compared, skipped, differ = 0, set(), []
for name in sorted(set(old) & set(new)):
    if name.endswith("/manifest.json"):
        continue
    top, item = name.split("/")[:2]
    if top == "circuits":
        same = not changed_under(f"packages/engine/tests/circuits/{item}/")
    elif top == "blocks":
        rest = name[len(f"blocks/{item}/"):]
        netlist = f"blocks/{item}/netlist.json"
        same_netlist = old.get(netlist) == new.get(netlist)
        if rest == "netlist.json":
            same = inputs_same(item)
        elif rest == "orbe-test":
            same = same_netlist and not changed_under(f"blocks/{item}/tests/")
        else:
            same = same_netlist
    else:
        same = False
    if not same:
        skipped.add(f"{top}/{item}")
        continue
    compared += 1
    if old[name] != new[name]:
        differ.append(name)

items = {"/".join(name.split("/")[:2]) for name in set(old) & set(new)}
print(
    f"next-version: compared {compared} lines of the {len(items)} circuits and Blocks both "
    f"commits run. {len(skipped)} of them had a line left out, since it reads inputs that changed.",
    file=sys.stderr,
)
if differ:
    for name in differ[:10]:
        print(f"next-version: {name} differs", file=sys.stderr)
    if len(differ) > 10:
        print(f"next-version: and {len(differ) - 10} more", file=sys.stderr)
    sys.exit(1)
if compared == 0:
    print("next-version: no line read the same inputs at both commits", file=sys.stderr)
    sys.exit(1)
PY
code=$?
set -e
case $code in
  0)
    say "$patch_version is a patch: no format, pinned CLI output or run result changed since $since"
    echo "$patch_version"
    ;;
  1) minor "a run result changed (the lines above)" ;;
  *) exit "$code" ;;
esac
