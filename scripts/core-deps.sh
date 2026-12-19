#!/usr/bin/env bash
# Fails when a crate depends on one its layer must not reach: a packages/cores
# crate on a packages/socs crate, packages/mcu on anything but packages/model,
# a packages/socs crate on packages/engine, or any crate but apps/orbe on
# packages/render. It also fails when `cargo tree -p orbe-wasm` holds the
# renderer, which the site's WASM must never carry.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v python3 >/dev/null 2>&1; then
  echo "scripts/core-deps.sh: python3 is not installed. Install it (apt install python3) and re-run." >&2
  exit 1
fi

exec python3 - "$@" <<'PY'
import json
import subprocess
import sys
from pathlib import Path

# (crate folder prefix, whether a dependency is refused). A dependency is its folder from the
# workspace root, or None when it is not a folder in the workspace, such as a crates.io crate.
RULES = [
    ("packages/cores/", lambda dep: dep is not None and dep.startswith("packages/socs/")),
    ("packages/mcu", lambda dep: dep != "packages/model"),
    ("packages/socs/", lambda dep: dep is not None and dep.startswith("packages/engine")),
    ("packages/", lambda dep: dep == "packages/render"),
]

meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"]
    )
)
root = Path(meta["workspace_root"])
failed = False
for pkg in meta["packages"]:
    manifest = Path(pkg["manifest_path"])
    try:
        rel = manifest.parent.relative_to(root).as_posix()
    except ValueError:
        continue
    refused = [why for prefix, why in RULES if rel.startswith(prefix)]
    if not refused:
        continue
    for dep in pkg["dependencies"]:
        path = dep.get("path")
        dep_rel = None
        if path:
            try:
                dep_rel = Path(path).relative_to(root).as_posix()
            except ValueError:
                pass
        if any(why(dep_rel) for why in refused):
            kind = dep.get("kind") or "normal"
            where = f"at {dep_rel or path}" if path else f"from {dep.get('source')}"
            print(
                f"scripts/core-deps.sh: {pkg['name']} ({kind}) depends on {dep['name']} {where}",
                file=sys.stderr,
            )
            failed = True
tree = subprocess.check_output(
    ["cargo", "tree", "-p", "orbe-wasm", "--locked", "--target", "all", "-e", "all", "--prefix", "none"],
    text=True,
)
if any(line.split(" ")[0] == "orbe-render" for line in tree.splitlines()):
    print("scripts/core-deps.sh: cargo tree -p orbe-wasm holds orbe-render", file=sys.stderr)
    failed = True
if failed:
    sys.exit(1)
PY
