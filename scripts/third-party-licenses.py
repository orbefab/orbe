#!/usr/bin/env python3
"""Write THIRD_PARTY_LICENSES for one shipped orbe binary.

scripts/third-party-licenses.py --target TRIPLE --out PATH [--package NAME] [--js NAME]

cargo tree lists the normal dependencies compiled in. Workspace crates, whose
source is a local path, are left out. --package defaults to orbe-wasm on
wasm32-unknown-unknown and to orbe otherwise. --js appends the production
dependencies of that package and of the workspace packages it depends on.
For orbe, which carries the ESP32 and ESP32-S3 ROMs in packages/scene/rom, and
the label glyphs in packages/render/font, the notices and licences of
those files follow, unchanged. With --js, so do the licences of the two fonts
the viewer page brings. The orbe-wasm package ships the ROMs beside it
instead, and holds no glyphs.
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


def append_notices(
    chunks: list[str],
    seen: dict[str, tuple[str, str]],
    packages: list[tuple[str, str, str, Path]],
) -> None:
    for name, version, spdx, directory in packages:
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


def js_packages(name: str) -> list[tuple[str, str, str, Path]]:
    """Production dependencies of name and of the workspace packages it depends on."""
    cmd = ["pnpm", "--filter", f"{name}...", "licenses", "list", "--prod", "--json"]
    try:
        proc = subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True, check=False)
    except FileNotFoundError:
        die("pnpm is not on PATH")
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        die(f"pnpm licenses list failed for {name}")
    try:
        listed = json.loads(proc.stdout)
    except json.JSONDecodeError:
        die(f"pnpm licenses list for {name} did not print JSON")
    if not isinstance(listed, dict):
        die(f"pnpm licenses list for {name} did not print JSON")
    found: dict[tuple[str, str], tuple[str, Path]] = {}
    for group, items in listed.items():
        if not isinstance(items, list):
            die(f"pnpm licenses list for {name} did not print JSON")
        for item in items:
            pkg = str(item.get("name") or "")
            versions = item.get("versions") or []
            paths = item.get("paths") or []
            if (
                not pkg
                or not isinstance(versions, list)
                or not isinstance(paths, list)
                or not versions
                or len(versions) != len(paths)
            ):
                die(f"could not read pnpm license entry for {name}")
            spdx = str(item.get("license") or group or "")
            for version, path in zip(versions, paths, strict=True):
                directory = Path(str(path))
                if not directory.is_dir():
                    die(f"no package source for {pkg} {version}")
                if "node_modules" not in directory.resolve().parts:
                    continue
                found.setdefault((pkg, str(version)), (spdx, directory))
    if not found:
        die(f"no third-party JavaScript packages for {name}")
    return [(pkg, version, spdx, directory) for (pkg, version), (spdx, directory) in sorted(found.items())]


def main() -> None:
    parser = argparse.ArgumentParser(description="Write THIRD_PARTY_LICENSES for one shipped orbe binary.")
    parser.add_argument("--target", required=True)
    parser.add_argument("--package")
    parser.add_argument("--js")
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
    append_notices(chunks, seen, crates)
    javascript: list[tuple[str, str, str, Path]] = []
    if args.js:
        javascript = js_packages(args.js)
        chunks.append(f"JavaScript packages\nPackage: {args.js}\n{len(javascript)} packages.\n\n")
        append_notices(chunks, seen, javascript)
    if package == "orbe":
        rom = ROOT / "packages/scene/rom"
        font = ROOT / "packages/render/font"
        fonts = "font.bin and font22.bin"
        roms = "esp32_rev300_rom.elf and esp32s3_rev0_rom.elf"
        chunks.append(f"Files orbe carries\n{roms}, Apache-2.0\n{fonts}, Bitstream-Vera\n\n")
        for label, folder, names in (
            (roms, rom, ("NOTICE-esp32", "NOTICE", "LICENSE")),
            (fonts, font, ("NOTICE", "LICENSE")),
        ):
            for name in names:
                chunks.append(f"--- {label} {name}\n")
                chunks.append((folder / name).read_text(encoding="utf-8"))
                chunks.append("\n")
    if args.js:
        faces = ROOT / "packages/brand/public/fonts"
        names = ("SchibstedGrotesk", "JetBrainsMono")
        listed = "".join(f"{face}-latin-wght.woff2, OFL-1.1\n" for face in names)
        chunks.append(f"Fonts in the viewer page\n{listed}\n")
        for face in names:
            chunks.append(f"--- {face} OFL.txt\n")
            chunks.append((faces / f"{face}-OFL.txt").read_text(encoding="utf-8"))
            chunks.append("\n")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text("".join(chunks), encoding="utf-8")
    print(f"scripts/third-party-licenses.py: {len(crates)} crates for {package} on {target}", file=sys.stderr)
    if args.js:
        print(f"scripts/third-party-licenses.py: {len(javascript)} JavaScript packages for {args.js}", file=sys.stderr)


if __name__ == "__main__":
    main()
