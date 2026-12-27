#!/usr/bin/env python3
"""Tries each soldering fault a hand makes on a hole board, and says which ones the project's test notices.

    faults.py <scene.jsonc> <test> [--orbe <path>] [--jobs 4] [--out <file.json>]

A cold joint: one wire or bridge left out. A bridge: solder between two neighbouring joints. A
mirrored board: every wire below soldered as if the underside were seen from above.
"""
import argparse, json, os, re, subprocess
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

ap = argparse.ArgumentParser()
ap.add_argument("scene"); ap.add_argument("test"); ap.add_argument("--orbe", default="orbe"); ap.add_argument("--jobs", type=int, default=4); ap.add_argument("--out")
a = ap.parse_args()
text, test = open(a.scene).read(), open(a.test).read()

def run(*args):
    r = subprocess.run([a.orbe, *args], capture_output=True, text=True)
    m = re.search(r"are in (\S+)", r.stdout)
    return r.returncode, open(m.group(1)).read() if m and not r.stdout.startswith("{") else r.stdout + r.stderr

facts = json.loads(run("board", "facts", a.scene)[1])
sheet = json.loads(run("sheet", a.scene, "--json")[1])["data"]
net = {}
for p in sheet["build"]["parts"]:
    for u in p["uses"]:
        for l in u["legs"]:
            net[l["hole"].split(".")[1]] = (f"{u['ref']}.{l['pin']}", facts["nets"][u["ref"]].get(l["pin"]))
faults = []
lines = [l for l in text.splitlines() if re.search(r'"kind": "(under|bridge)"', l)]
for l in lines:
    ends = re.findall(r'"(hb\.\w+)"', l)[:2]
    who = l.split("//")[-1].strip() if "//" in l else " to ".join(ends)
    faults.append(("cold", who, text.replace(l + "\n", "")))
at = lambda h: (int(h[1:]), ord(h[0]))
for h in sorted(net, key=at):
    for dc, dr in ((1, 0), (0, 1)):
        n = f"{chr(ord(h[0]) + dr)}{int(h[1:]) + dc}"
        if n in net and (net[h][1] is None or net[h][1] != net[n][1]):
            faults.append(("bridge", f"{net[h][0]} to {net[n][0]}", text.replace('  "wires": [\n', f'  "wires": [\n    ["hb.{h}", "hb.{n}", {{ "kind": "bridge" }}],\n')))
columns = int(re.search(r"perf-(\d+)x", text).group(1))
def mirror(l):
    return re.sub(r'"hb\.([a-z])(\d+)"', lambda m: f'"hb.{m.group(1)}{columns + 1 - int(m.group(2))}"', l)
flipped = text
for l in lines:
    flipped = flipped.replace(l, mirror(l))
faults.append(("mirrored", "every wire below", flipped))

def tell(k):
    kind, who, scene = faults[k]
    s, t = f"fault{k}.jsonc", f"tests/fault{k}.test"
    open(s, "w").write(scene); open(t, "w").write(re.sub(r"^open.*", f"open {s}", test, flags=re.M))
    try:
        code, said = run("check", s)
        if code: return kind, who, "refused", re.search(r"error\[.*", said).group(0)[:140]
        warned = re.search(r"warning\[.*", said)
        same = run("board", "same", a.scene, s)[0] == 0
        code, said = run("test", t)
        if code:
            m = re.search(r"^FAIL [^\n]*?: (.*)", said, re.M)
            w = re.search(r"(?:problem|actual:)\s+(warning\[.*)", said)
            return kind, who, "test fails", (w.group(1) if w else m.group(1) if m else "")[:140]
        return kind, who, "warned" if warned else "silent", "" if same else "`same` tells"
    finally:
        os.remove(s); os.remove(t)

with ThreadPoolExecutor(a.jobs) as pool:
    out = list(pool.map(tell, range(len(faults))))
if a.out: json.dump(out, open(a.out, "w"), indent=0)
for kind in ("cold", "bridge", "mirrored"):
    some = [o for o in out if o[0] == kind]
    print(kind, len(some), dict(Counter(o[2] for o in some)))
for o in out:
    if o[2] in ("silent", "warned") or o[0] == "mirrored": print("  ", *o, sep=" | ")
