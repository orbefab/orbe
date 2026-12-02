#!/usr/bin/env bash
# Bumps the workspace version in Cargo.toml and docs/engine/run-folder.md, updates
# Cargo.lock offline, and fails unless Cargo.lock changes only workspace crate
# version lines.
# Usage: scripts/bump-version.sh X.Y.Z
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -ne 1 || ! $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "usage: scripts/bump-version.sh X.Y.Z" >&2
  exit 2
fi
new=$1

for tool in cargo git python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "scripts/bump-version.sh: $tool is not installed" >&2
    exit 1
  fi
done

if ! git diff --quiet -- Cargo.toml Cargo.lock docs/engine/run-folder.md || \
   ! git diff --cached --quiet -- Cargo.toml Cargo.lock docs/engine/run-folder.md; then
  echo "scripts/bump-version.sh: Cargo.toml, Cargo.lock, or docs/engine/run-folder.md has uncommitted changes" >&2
  exit 1
fi

old=$(awk '
  $0 == "[workspace.package]" { section = 1; next }
  section && /^\[/ { exit }
  section && /^version[[:space:]]*=/ {
    sub(/^version[[:space:]]*=[[:space:]]*"/, "")
    sub(/".*$/, "")
    print
    exit
  }
' Cargo.toml)

if [[ ! $old =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "scripts/bump-version.sh: could not read [workspace.package] version from Cargo.toml" >&2
  exit 1
fi
if [[ $new == "$old" ]]; then
  echo "scripts/bump-version.sh: workspace version is already $new" >&2
  exit 1
fi

python3 - "$old" "$new" <<'PY'
from pathlib import Path
import sys

old, new = sys.argv[1], sys.argv[2]

cargo_path = Path("Cargo.toml")
lines = cargo_path.read_text(encoding="utf-8").splitlines(keepends=True)
in_workspace_pkg = False
replaced = 0
for i, line in enumerate(lines):
    stripped = line.strip()
    if stripped == "[workspace.package]":
        in_workspace_pkg = True
    elif in_workspace_pkg and stripped.startswith("["):
        in_workspace_pkg = False
    elif in_workspace_pkg and stripped == f'version = "{old}"':
        lines[i] = line.replace(f'version = "{old}"', f'version = "{new}"', 1)
        replaced += 1
if replaced != 1:
    sys.exit(f"scripts/bump-version.sh: expected 1 [workspace.package] version line in Cargo.toml, found {replaced}")
cargo_path.write_text("".join(lines), encoding="utf-8")

doc_path = Path("docs/engine/run-folder.md")
doc = doc_path.read_text(encoding="utf-8")
for before, after in (
    (f'"engine_version": "{old}"', f'"engine_version": "{new}"'),
    (f"The current values are 0 and `{old}`.", f"The current values are 0 and `{new}`."),
):
    count = doc.count(before)
    if count != 1:
        sys.exit(f"scripts/bump-version.sh: expected 1 occurrence of {before!r} in docs/engine/run-folder.md, found {count}")
    doc = doc.replace(before, after, 1)
doc_path.write_text(doc, encoding="utf-8")
PY

cargo update --workspace --offline

python3 - "$old" "$new" <<'PY'
import json
import subprocess
import sys

old, new = sys.argv[1], sys.argv[2]

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--offline"],
        text=True,
    )
)
workspace_crates = {pkg["name"] for pkg in meta["packages"]}
if not workspace_crates:
    sys.exit("scripts/bump-version.sh: cargo metadata reported no workspace crates")

diff = subprocess.check_output(
    ["git", "diff", "-U2", "--no-color", "--", "Cargo.lock"],
    text=True,
)
if not diff.strip():
    sys.exit("scripts/bump-version.sh: Cargo.lock did not change")

lines = diff.splitlines()
start = 0
for i, line in enumerate(lines):
    if line.startswith("+++ "):
        start = i + 1
        break

updated = set()
current_pkg = None
i = start
while i < len(lines):
    line = lines[i]
    if line.startswith("@@ "):
        current_pkg = None
        i += 1
        continue
    if line.startswith(" "):
        if line.startswith(' name = "') and line.endswith('"'):
            current_pkg = line[len(' name = "') : -1]
        else:
            current_pkg = None
        i += 1
        continue
    if line == f'-version = "{old}"':
        if current_pkg not in workspace_crates:
            sys.exit(f"scripts/bump-version.sh: Cargo.lock changed non-workspace crate {current_pkg!r}")
        if i + 1 >= len(lines) or lines[i + 1] != f'+version = "{new}"':
            nxt = lines[i + 1] if i + 1 < len(lines) else "<eof>"
            sys.exit(f"scripts/bump-version.sh: unexpected Cargo.lock replacement for {current_pkg}: {nxt}")
        if i + 2 < len(lines) and lines[i + 2].startswith(" source = "):
            sys.exit(f"scripts/bump-version.sh: Cargo.lock entry for {current_pkg} has a source line")
        if current_pkg in updated:
            sys.exit(f"scripts/bump-version.sh: Cargo.lock updated {current_pkg} more than once")
        updated.add(current_pkg)
        current_pkg = None
        i += 2
        continue
    sys.exit(f"scripts/bump-version.sh: unexpected Cargo.lock diff line: {line}")

missing = sorted(workspace_crates - updated)
if missing:
    sys.exit(f"scripts/bump-version.sh: Cargo.lock did not update workspace crates: {', '.join(missing)}")

print(f"scripts/bump-version.sh: bumped {old} -> {new} ({len(updated)} workspace crates in Cargo.lock)")
PY
