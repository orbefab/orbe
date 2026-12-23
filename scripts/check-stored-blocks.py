#!/usr/bin/env python3
"""Run `orbe check` on each Block a catalog stores, with the parts it was published with.

scripts/check-stored-blocks.py [--since VERSION] ORBE CATALOG

A 1.x release reads every project written with 1.0.0 and later. So each release
takes every Block version an orbe from then on installed, and checks it with its
own binary. That is each Block as orbe 1.0.0 installs it, published before or
with that release, and each version published after it. Each goes through `orbe
add` from CATALOG, a folder scripts/registry.sh wrote, so it lands with the part
versions its record pins. No test is replayed. A row that needs an orbe newer
than ORBE is left out, as a dry run gives the next version to new rows. --since
defaults to 1.0.0.

Exit 0 when every Block checks, and with an ORBE older than --since, which has
nothing to check. Exit 1 with the output of each Block that does not check, when
there is no Block to check, or when a Block's row names no `orbe`.
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


def numbers(version: str) -> tuple[int, ...]:
    return tuple(int(n) for n in version.split("."))


def installed(blocks: list[dict], since: tuple[int, ...], this: tuple[int, ...]) -> list[dict]:
    """The rows of `blocks` that some orbe from `since` to `this` installs."""
    at_since: dict[str, dict] = {}
    for row in blocks:
        best = at_since.get(row["name"])
        if numbers(row["orbe"]) <= since and (best is None or numbers(best["version"]) < numbers(row["version"])):
            at_since[row["name"]] = row
    return [row for row in blocks if row is at_since.get(row["name"]) or since < numbers(row["orbe"]) <= this]


def view(catalog: Path, index: dict, block: dict, out: Path) -> None:
    """`catalog` with `block` as the only version of its name, which `orbe add` then installs."""
    shutil.copytree(catalog, out, copy_function=os.link)
    items = [row for row in index["items"] if row["name"] != block["name"] or row is block]
    # The index is a link to the catalog's own, so it goes before a new one is written.
    (out / "index.json").unlink()
    (out / "index.json").write_text(json.dumps({**index, "items": items}))


def check(orbe: Path, catalog: Path, index: dict, block: dict) -> str | None:
    """What went wrong, or None when the Block installs and checks."""
    # Beside the catalog, so its files can be linked, not copied. orbe reads no symbolic link.
    with tempfile.TemporaryDirectory(dir=catalog.parent) as temp:
        registry = Path(temp, "r")
        project = Path(temp, "project")
        project.mkdir()
        view(catalog, index, block, registry)
        env = {
            **os.environ,
            "ORBE_REGISTRY": f"file://{registry}/{{name}}.json",
            "XDG_CACHE_HOME": str(Path(temp, "cache")),
        }
        for args in (["add", block["name"]], ["check", "scene.jsonc"]):
            done = subprocess.run([orbe, *args], cwd=project, env=env, text=True, capture_output=True, check=False)
            if done.returncode != 0:
                return f"orbe {' '.join(args)}\n{done.stdout}{done.stderr}"
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--since", default="1.0.0", type=numbers)
    parser.add_argument("orbe", type=Path)
    parser.add_argument("catalog", type=Path)
    args = parser.parse_args()
    orbe, catalog = args.orbe.resolve(), args.catalog.resolve()

    said = subprocess.run([orbe, "--version"], text=True, capture_output=True, check=True).stdout
    this = numbers(said.split()[1])
    index = json.loads((catalog / "index.json").read_text())
    since = ".".join(str(n) for n in args.since)
    if this < args.since:
        print(f"orbe {said.split()[1]} is older than {since}, so there is no Block to check yet")
        return 0
    stored = [row for row in index["items"] if row["type"] == "block"]
    unnamed = [f"{row['name']}@{row['version']}" for row in stored if "orbe" not in row]
    if unnamed:
        print(
            f"the index row of {', '.join(unnamed)} names no `orbe`, the oldest orbe that reads it. "
            "scripts/registry.sh writes it, so pass a catalog that script built"
        )
        return 1
    blocks = installed(stored, args.since, this)
    if not blocks:
        print(f"the catalog stores no Block that orbe {since} or newer installs, so nothing was checked")
        return 1

    with ThreadPoolExecutor(max_workers=os.cpu_count() or 1) as pool:
        results = list(pool.map(lambda block: check(orbe, catalog, index, block), blocks))
    failed = 0
    for block, wrong in zip(blocks, results, strict=True):
        name = f"{block['name']}@{block['version']}"
        if wrong is None:
            print(f"{name} checks")
        else:
            failed += 1
            print(f"{name} does not check\n{wrong}")
    print(f"{len(blocks) - failed} of {len(blocks)} Blocks installed since {since} check with orbe {said.split()[1]}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
