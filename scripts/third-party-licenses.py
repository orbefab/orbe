#!/usr/bin/env python3
"""Write THIRD_PARTY_LICENSES for one shipped orbe binary.

scripts/third-party-licenses.py --target TRIPLE --out PATH [--package NAME]

cargo tree lists the normal dependencies compiled in. Workspace crates, whose
source is a local path, are left out. --package defaults to orbe-wasm on
wasm32-unknown-unknown and to orbe otherwise.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIXES = ("license", "licence", "copying", "copyright", "notice", "unlicense")


def die(message: str) -> None:
    print(f"scripts/third-party-licenses.py: {message}", file=sys.stderr)
    raise SystemExit(1)


def cargo(args: list[str]) -> str:
    cmd = ["cargo", *args, "--manifest-path", str(ROOT / "Cargo.toml"), "--color", "never"]
    proc = subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True, check=False)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        die(f"cargo {' '.join(args)} failed")
    return proc.stdout


def main() -> None:
    parser = argparse.ArgumentParser(description="Write THIRD_PARTY_LICENSES for one shipped orbe binary.")
    parser.add_argument("--target", required=True)
    parser.add_argument("--package")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    target = args.target
    package = args.package or ("orbe-wasm" if target == "wasm32-unknown-unknown" else "orbe")
    listed = json.loads(cargo(["metadata", "--locked", "--format-version", "1"]))["packages"]
    chosen = {
        (pkg["name"], pkg["version"]): pkg
        for pkg in listed
        if pkg.get("source") and not str(pkg["source"]).startswith("path+")
    }
    query = f"tree --locked --target {target} -p {package} -e normal --prefix none --format {{p}}"
    names: set[tuple[str, str]] = set()
    for raw in cargo(query.split()).splitlines():
        line = raw.strip().removesuffix(" (*)").removesuffix(" (proc-macro)")
        name, sep, rest = line.partition(" v")
        version, _, extra = rest.partition(" ")
        if not line:
            continue
        if not sep or not name or not version:
            die(f"could not read cargo tree line {raw!r}")
        if not extra or "://" in extra:
            names.add((name, version))
    crates: list[tuple[str, str, str, Path]] = []
    for name, version in sorted(names):
        pkg = chosen.get((name, version))
        if pkg is None:
            die(f"{name} {version} is not in cargo metadata")
        manifest = pkg.get("manifest_path")
        if not manifest:
            die(f"{name} {version} has no manifest path")
        crates.append((name, version, pkg.get("license") or "", Path(manifest).parent))
    if not crates:
        die(f"no third-party crates for {package}")
    if any(not path.is_dir() for *_, path in crates):
        cargo(["fetch", "--locked", "--target", target])
    missing = [f"{name} {version}" for name, version, _, path in crates if not path.is_dir()]
    if missing:
        die("no crate source for " + ", ".join(missing))
    seen: dict[str, tuple[str, str]] = {}
    chunks = [f"Third-party license notices\nTarget: {target}\nPackage: {package}\n{len(crates)} crates.\n\n"]
    for name, version, spdx, directory in crates:
        chunks.append(f"{name} {version} {spdx or 'none'}\n")
        files = [item for item in directory.iterdir() if item.is_file() and item.name.lower().startswith(PREFIXES)]
        files.sort(key=lambda item: item.name.lower())
        if not files:
            chunks.append("no license file\n")
        for path in files:
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                text = path.read_text(encoding="latin-1")
            prior = seen.get(text)
            if prior is not None and prior != (name, version):
                chunks.append(f"{path.name}: same text as {prior[0]} {prior[1]}\n")
                continue
            seen.setdefault(text, (name, version))
            if not text.endswith("\n"):
                text += "\n"
            chunks.append(f"{path.name}\n{text}")
        chunks.append("\n")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text("".join(chunks), encoding="utf-8")
    print(f"scripts/third-party-licenses.py: {len(crates)} crates for {package} on {target}", file=sys.stderr)


if __name__ == "__main__":
    main()
