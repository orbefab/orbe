#!/usr/bin/env python3
"""Puts an orbe project into this folder's page, or puts it there again after a change.

usage: python3 add-project.py <project folder, or a scene file in it> [title]

The project is what `orbe open` runs: its scene, the parts/ that `orbe add` wrote and the built
program, with the things.jsonc beside the scene when it has one. With `orbe` on the PATH, `orbe check` runs first."""
import hashlib, json, re, shutil, subprocess, sys
from pathlib import Path

if len(sys.argv) < 2:
    sys.exit(__doc__)
pack = Path(__file__).resolve().parent
scene = Path(sys.argv[1]).resolve()
if scene.is_dir():
    scene /= "scene.jsonc"
if not scene.is_file():
    sys.exit(f"there is no {scene}")
project = scene.parent
if shutil.which("orbe") and subprocess.run(["orbe", "check", scene.name], cwd=project).returncode:
    sys.exit("orbe check found a mistake, so nothing changed")

called = project.name if scene.name == "scene.jsonc" else f"{project.name} {scene.stem}"
name = f"my-{re.sub('[^a-z0-9]+', '-', called.lower()).strip('-')}"[:64].rstrip("-")
title = sys.argv[2] if len(sys.argv) > 2 else called
sha = lambda data: hashlib.sha256(data).hexdigest()
registry = pack / "registry"
# What the page needs: the scene, the sketch, the parts, and what the scene names, such as its program.
named = [project / each for each in re.findall(r'"([^"\n]*[./][^"\n]*)"', scene.read_text())]
named = [each for each in named if each.exists() and project in each.resolve().parents]
found = {"scene.jsonc": scene}
for top in named:
    for path in [top] if top.is_file() else top.rglob("*"):
        if path.is_file() and not path.name.startswith("."):
            found[path.resolve().relative_to(project).as_posix()] = path
found.update({path.relative_to(project).as_posix(): path for path in project.glob("firmware/**/*.ino")})
if (things := project / "things.jsonc").is_file():
    found["things.jsonc"] = things
# `orbe add` keeps the parts of a board inside its folder. The page wants every part side by side.
for about in sorted(project.glob("parts/**/part.jsonc"), key=lambda path: len(path.parts)):
    part = about.parent
    if (kept := found.get(f"parts/{part.name}/part.jsonc")) and kept.read_bytes() != about.read_bytes():
        print(f"two versions of {part.name}: the page runs the one in {kept.parent.relative_to(project)}")
    for path in part.rglob("*"):
        at = path.relative_to(part)
        if path.is_file() and at.parts[0] != "parts" and not path.name.startswith("."):
            found.setdefault(f"parts/{part.name}/{at.as_posix()}", path)
files = []
# With a block.jsonc beside its scene, a build reads those parts.
found = {at: path.read_bytes() for at, path in found.items()} | {"block.jsonc": json.dumps({"format": 1, "block": name}).encode()}
for at, data in sorted(found.items()):
    (registry / "files" / sha(data)).write_bytes(data)
    files.append({"path": at, "url": f"files/{sha(data)}", "sha256": sha(data), "bytes": len(data), "license": "none"})
about = {"title": title, "description": "", "categories": []}
lines = "".join(f"{file['sha256']}  {file['path']}\n" for file in files)
record = {"type": "block", "format": 1, "name": name, "version": "0.1.0", **about, "license": "none", "registryDependencies": [], "files": files, "hash": f"sha256:{sha(lines.encode())}"}
body = json.dumps(record).encode()
url = f"{name}@0.1.0.json"
(registry / url).write_bytes(body)

def renew(file, change):
    file.write_text(json.dumps(change(json.loads(file.read_text())), indent=2))

row = {"name": name, "type": "block", "version": "0.1.0", **about, "url": url, "sha256": sha(body), "bytes": len(body)}
renew(registry / "index.json", lambda index: {**index, "items": [each for each in index["items"] if each["name"] != name] + [row]})
renew(pack / "projects.json", lambda all: [each for each in all if each["id"] != name] + [{"id": name, "title": title, "says": "", "guide": False}])
print(f"{title}: {len(files)} files, {sum(file['bytes'] for file in files) // 1024} KB. Open viewer.html?project={name}")
