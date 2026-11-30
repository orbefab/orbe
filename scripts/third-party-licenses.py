#!/usr/bin/env python3
"""Write THIRD_PARTY_LICENSES for one shipped orbe binary.

Usage:
  scripts/third-party-licenses.py --target TRIPLE --out PATH [--package NAME]

The file lists the third-party crates in that package's normal dependency
graph for TRIPLE. cargo metadata --locked --filter-platform supplies the
graph. Workspace crates are omitted. A dependency cargo marks dev or build,
and not normal, is omitted. An edge whose cfg does not match the target is
omitted. An unset cfg name is false: cargo selects these dependencies from
rustc's target cfg, before a build script adds its own.

--package defaults to orbe-wasm for wasm32-unknown-unknown and to orbe
otherwise. Those are the two binaries this repo ships.

License files are LICENSE*, LICENCE*, COPYING*, COPYRIGHT*, NOTICE* and
UNLICENSE* in the crate's package root. Identical license texts are printed
once. Copyright lines from the top of each crate's own files stay with that
crate. A crate with no license file is listed with its SPDX license field.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FILE_PREFIXES = ("license", "licence", "copying", "copyright", "notice", "unlicense")
TITLES = frozenset(
    {
        "mit license",
        "the mit license",
        "the mit license (mit)",
        "mit no attribution",
        "apache license",
        "the apache license",
        "unicode license v3",
        "copyright and permission notice",
        "isc license",
        "zlib license",
        "bsd license",
        "the bsd license",
        "creative commons legal code",
        "cc0 1.0 universal",
    }
)
COPYRIGHT_RE = re.compile(r"copyright|\(c\)|©", re.IGNORECASE)
RESERVED_RE = re.compile(r"^all rights reserved\.?$", re.IGNORECASE)
SPACE_RE = re.compile(r"\s+")


def die(message: str) -> None:
    print(f"scripts/third-party-licenses.py: {message}", file=sys.stderr)
    raise SystemExit(1)


class CfgSet:
    def __init__(self, flags: set[str], values: dict[str, set[str]]) -> None:
        self.flags = flags
        self.values = values

    def with_features(self, features: list[str]) -> "CfgSet":
        values = {key: set(items) for key, items in self.values.items()}
        names = values.setdefault("feature", set())
        for feature in features:
            names.add(feature)
            names.add(feature.replace("-", "_"))
        return CfgSet(set(self.flags), values)

    def matches(self, expr: str) -> bool:
        try:
            node = CfgParser(tokenize_cfg(expr)).parse()
            return eval_cfg(self, node)
        except ValueError as err:
            die(f"could not read cfg {expr}: {err}")


def tokenize_cfg(text: str) -> list[str]:
    tokens: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        if c.isspace():
            i += 1
            continue
        if c in "(),=":
            tokens.append(c)
            i += 1
            continue
        if c == '"':
            j = i + 1
            chars: list[str] = []
            while j < n and text[j] != '"':
                if text[j] == "\\" and j + 1 < n:
                    chars.append(text[j + 1])
                    j += 2
                    continue
                chars.append(text[j])
                j += 1
            if j >= n or text[j] != '"':
                raise ValueError("unterminated string")
            tokens.append('"' + "".join(chars) + '"')
            i = j + 1
            continue
        if c.isalnum() or c == "_":
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            tokens.append(text[i:j])
            i = j
            continue
        raise ValueError(f"unexpected {c!r}")
    return tokens


class CfgParser:
    def __init__(self, tokens: list[str]) -> None:
        self.tokens = tokens
        self.i = 0

    def peek(self) -> str | None:
        if self.i >= len(self.tokens):
            return None
        return self.tokens[self.i]

    def take(self) -> str:
        tok = self.peek()
        if tok is None:
            raise ValueError("unexpected end")
        self.i += 1
        return tok

    def parse(self) -> tuple:
        node = self.parse_expr()
        if self.peek() is not None:
            raise ValueError("trailing tokens")
        return node

    def parse_expr(self) -> tuple:
        tok = self.take()
        if tok.startswith('"') or tok in "(),=":
            raise ValueError(f"unexpected {tok}")
        if self.peek() == "(":
            self.take()
            args: list[tuple] = []
            if self.peek() != ")":
                args.append(self.parse_expr())
                while self.peek() == ",":
                    self.take()
                    args.append(self.parse_expr())
            if self.take() != ")":
                raise ValueError("expected )")
            return ("call", tok, args)
        if self.peek() == "=":
            self.take()
            value = self.take()
            if not value.startswith('"'):
                raise ValueError("expected a string")
            return ("eq", tok, value[1:-1])
        return ("flag", tok)


def eval_cfg(cfg: CfgSet, node: tuple) -> bool:
    kind = node[0]
    if kind == "flag":
        return node[1] in cfg.flags
    if kind == "eq":
        return node[2] in cfg.values.get(node[1], ())
    if kind != "call":
        raise ValueError("bad cfg node")
    name, args = node[1], node[2]
    if name == "cfg":
        if len(args) != 1:
            raise ValueError("cfg() takes one expression")
        return eval_cfg(cfg, args[0])
    if name == "not":
        if len(args) != 1:
            raise ValueError("not() takes one expression")
        return not eval_cfg(cfg, args[0])
    if name == "all":
        return all(eval_cfg(cfg, arg) for arg in args)
    if name == "any":
        return any(eval_cfg(cfg, arg) for arg in args)
    raise ValueError(f"unknown cfg operator {name}")


def rustc_cfg(target: str) -> CfgSet:
    proc = subprocess.run(
        ["rustc", "--print", "cfg", "--target", target],
        text=True,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        die(f"rustc --print cfg failed for {target}")
    flags: set[str] = set()
    values: dict[str, set[str]] = {}
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        if "=" in line:
            key, raw = line.split("=", 1)
            values.setdefault(key, set()).add(raw.strip().strip('"'))
        else:
            flags.add(line)
    return CfgSet(flags, values)


def edge_applies(dep: dict, cfg: CfgSet, triple: str) -> bool:
    """A normal edge applies when its target is unset, this triple, or a matching cfg.

    cargo metadata stores either ``cfg(...)`` or a target triple in ``dep_kinds[].target``.
    """
    kinds = dep.get("dep_kinds") or []
    if not kinds:
        return True
    for kind in kinds:
        if kind.get("kind") not in (None, "normal"):
            continue
        target = kind.get("target")
        if target is None or target == triple:
            return True
        if target.startswith("cfg(") and cfg.matches(target):
            return True
    return False


def cargo_metadata(target: str) -> dict:
    proc = subprocess.run(
        [
            "cargo",
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
            "--manifest-path",
            str(ROOT / "Cargo.toml"),
            "--color",
            "never",
        ],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        die(f"cargo metadata failed for {target}")
    return json.loads(proc.stdout)


def cargo_fetch(target: str) -> None:
    proc = subprocess.run(
        [
            "cargo",
            "fetch",
            "--locked",
            "--target",
            target,
            "--manifest-path",
            str(ROOT / "Cargo.toml"),
            "--color",
            "never",
        ],
        cwd=ROOT,
        check=False,
    )
    if proc.returncode != 0:
        die(f"cargo fetch failed for {target}")


class Crate:
    def __init__(self, name: str, version: str, license_expr: str, directory: Path) -> None:
        self.name = name
        self.version = version
        self.license = license_expr
        self.directory = directory


def select_crates(meta: dict, package: str, cfg: CfgSet, triple: str) -> list[Crate]:
    members = set(meta["workspace_members"])
    by_id = {item["id"]: item for item in meta["packages"]}
    nodes = {node["id"]: node for node in meta["resolve"]["nodes"]}
    roots = [item["id"] for item in meta["packages"] if item["name"] == package and item["id"] in members]
    if len(roots) != 1:
        die(f"expected one workspace package named {package}, found {len(roots)}")
    seen: set[str] = set()
    stack = [roots[0]]
    while stack:
        pkg_id = stack.pop()
        if pkg_id in seen:
            continue
        if pkg_id not in nodes:
            die(f"the resolve has no node for {pkg_id}")
        seen.add(pkg_id)
        node = nodes[pkg_id]
        edge_cfg = cfg.with_features(node.get("features") or [])
        for dep in node["deps"]:
            if edge_applies(dep, edge_cfg, triple):
                stack.append(dep["pkg"])
    crates: list[Crate] = []
    for pkg_id in seen:
        item = by_id[pkg_id]
        if pkg_id in members or item.get("source") is None:
            continue
        manifest = item.get("manifest_path")
        if not manifest:
            die(f"{item['name']} {item['version']} has no manifest path")
        crates.append(
            Crate(
                item["name"],
                item["version"],
                item.get("license") or "",
                Path(manifest).parent,
            )
        )
    crates.sort(key=lambda crate: (crate.name, crate.version))
    if not crates:
        die(f"no third-party crates for {package}")
    return crates


def ensure_sources(crates: list[Crate], target: str) -> None:
    if any(not crate.directory.is_dir() for crate in crates):
        cargo_fetch(target)
    missing = [f"{crate.name} {crate.version}" for crate in crates if not crate.directory.is_dir()]
    if missing:
        die("no crate source for " + ", ".join(missing))


def read_text(path: Path) -> str:
    data = path.read_bytes()
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return data.decode("latin-1")


def normalize_newlines(text: str) -> str:
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip()


def is_spdx_stub(text: str, field: str) -> bool:
    """A one-line file that only repeats the SPDX field is not the license text."""
    body = text.strip()
    return bool(body) and "\n" not in body and body == field.strip()


def license_paths(directory: Path) -> list[Path]:
    found = [path for path in directory.iterdir() if path.is_file() and path.name.lower().startswith(FILE_PREFIXES)]
    return sorted(found, key=lambda path: path.name.lower())


def peel(text: str) -> tuple[list[str], str]:
    lines = text.split("\n")
    index = 0
    copyrights: list[str] = []
    while index < len(lines):
        stripped = lines[index].strip()
        if stripped == "":
            index += 1
            continue
        if stripped.casefold() in TITLES or stripped.casefold().startswith("spdx-license-identifier:"):
            index += 1
            continue
        if RESERVED_RE.match(stripped):
            index += 1
            continue
        if len(stripped) <= 240 and COPYRIGHT_RE.search(stripped):
            copyrights.append(stripped)
            index += 1
            continue
        break
    body = "\n".join(lines[index:]).strip()
    return copyrights, body


def dedupe(items: list[str]) -> list[str]:
    seen: list[str] = []
    for item in items:
        if item not in seen:
            seen.append(item)
    return seen


def representative(bodies: list[str]) -> str:
    counts: dict[str, int] = {}
    for body in bodies:
        counts[body] = counts.get(body, 0) + 1
    return sorted(counts, key=lambda body: (-counts[body], body))[0]


def render(target: str, package: str, crates: list[Crate]) -> str:
    groups: dict[str, list[tuple[Crate, list[str], str]]] = {}
    order: list[str] = []
    fallback: list[Crate] = []
    for crate in crates:
        used = False
        for path in license_paths(crate.directory):
            text = normalize_newlines(read_text(path))
            if is_spdx_stub(text, crate.license):
                continue
            copyrights, body = peel(text)
            if not body:
                body = "\n".join(copyrights)
            if not body:
                continue
            key = SPACE_RE.sub(" ", body).strip()
            if key not in groups:
                groups[key] = []
                order.append(key)
            groups[key].append((crate, copyrights, body))
            used = True
        if not used:
            fallback.append(crate)

    lines = [
        "Third-party license notices",
        "",
        f"Target: {target}",
        f"Package: {package}",
        "",
        "The crates below are the third-party Rust crates compiled into this binary.",
        "Crates from this workspace are not listed. Dev-only and build-only dependencies",
        "are not listed. Where the license text is the same, it is printed once. Each crate",
        "keeps its own copyright lines from its license files.",
        "",
        f"{len(crates)} crates.",
        "",
    ]
    ranked = sorted(
        order,
        key=lambda key: (
            min((item[0].name, item[0].version) for item in groups[key]),
            key,
        ),
    )
    for key in ranked:
        entries = groups[key]
        lines.append("-" * 80)
        by_crate: dict[tuple[str, str], tuple[Crate, list[str]]] = {}
        bodies: list[str] = []
        for crate, copyrights, body in entries:
            bodies.append(body)
            slot = by_crate.get((crate.name, crate.version))
            if slot is None:
                by_crate[(crate.name, crate.version)] = (crate, list(copyrights))
            else:
                slot[1].extend(copyrights)
        for name, version in sorted(by_crate):
            crate, copyrights = by_crate[(name, version)]
            lines.append(f"{crate.name} {crate.version}")
            for notice in dedupe(copyrights):
                lines.append(f"  {notice}")
        lines.append("")
        lines.append(representative(bodies))
        lines.append("")
    if fallback:
        lines.append("-" * 80)
        lines.append("These crates have no license file in the package. The SPDX license field")
        lines.append("from the package metadata is given instead.")
        lines.append("")
        for crate in fallback:
            lines.append(f"{crate.name} {crate.version}")
            lines.append(f"  SPDX: {crate.license}")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def write_notices(target: str, package: str, out: Path) -> int:
    meta = cargo_metadata(target)
    crates = select_crates(meta, package, rustc_cfg(target), target)
    ensure_sources(crates, target)
    text = render(target, package, crates)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text, encoding="utf-8")
    return len(crates)


def main() -> None:
    parser = argparse.ArgumentParser(description="Write THIRD_PARTY_LICENSES for one shipped orbe binary.")
    parser.add_argument("--target", required=True, help="rustc target triple of the shipped binary")
    parser.add_argument("--package", help="workspace package that builds the binary")
    parser.add_argument("--out", type=Path, required=True, help="path of the notice file")
    args = parser.parse_args()
    package = args.package
    if package is None:
        package = "orbe-wasm" if args.target == "wasm32-unknown-unknown" else "orbe"
    count = write_notices(args.target, package, args.out)
    print(
        f"scripts/third-party-licenses.py: {count} crates for {package} on {args.target}",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
