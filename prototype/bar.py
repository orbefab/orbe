"""Held-reading deviation as a meter would state it: a share of the reading, for readings at or
over the floor (10 mV, 10 uA), and an absolute move for readings under it. Steady rows of held
refs only, as held.py picks them.

    python3 bar.py <base-tree> <branch-tree>
"""
import json, sys
from pathlib import Path
sys.argv, args = sys.argv[:1], sys.argv[1:]
import importlib.util
spec = importlib.util.spec_from_file_location("held", Path(__file__).with_name("held.py"))
src = Path(__file__).with_name("held.py").read_text().replace("\nmain()\n", "\n")
held = {}
exec(compile(src, "held.py", "exec"), held)
base, branch = Path(args[0]), Path(args[1])
rel, absol = [], []
for kind in ("blocks", "pack"):
    for run in sorted((base / kind).iterdir()):
        other = branch / kind / run.name
        if not (run / "traces/index.json").is_file():
            continue
        tb, cb = held["load"](run)
        tr, cr = held["load"](other)
        if tb != tr:
            print("grids differ", run); continue
        wr = (0, None); wa = {"V": (0, None), "A": (0, None)}
        for ref, (unit, a) in cb.items():
            if unit not in held["FLOOR"] or not held["held_ref"](ref) or ref not in cr:
                continue
            b = cr[ref][1]; floor = held["FLOOR"][unit]
            for i in range(1, len(a) - 1):
                size = max(abs(a[i]), floor)
                if abs(a[i] - a[i - 1]) > held["STEADY"] * size or abs(a[i + 1] - a[i]) > held["STEADY"] * size:
                    continue
                d = abs(b[i] - a[i])
                if abs(a[i]) >= floor:
                    if d / abs(a[i]) > wr[0]:
                        wr = (d / abs(a[i]), (ref, tb[i], a[i], b[i]))
                elif d > wa[unit][0]:
                    wa[unit] = (d, (ref, tb[i], a[i], b[i]))
        name = f"{kind}/{run.name}"
        rel.append((wr[0], name, wr[1]))
        for u in ("V", "A"):
            absol.append((wa[u][0], u, name, wa[u][1]))
rel.sort(key=lambda x: -x[0]); absol.sort(key=lambda x: -x[0])
print("share of reading, readings at or over 10 mV or 10 uA:")
for r in rel[:6]:
    print(f"  {r[0]:.3e} {r[1]} {r[2]}")
print("  Blocks:", [f"{r[0]:.3e} {r[1]} {r[2][0] if r[2] else ''}" for r in rel if r[1].startswith('blocks')][:3])
for u in ("V", "A"):
    rows = [r for r in absol if r[1] == u]
    print(f"absolute, readings under the floor, {u}:")
    for r in rows[:4]:
        print(f"  {r[0]:.3e} {u} {r[2]} {r[3]}")
    print("  Blocks:", [f"{r[0]:.3e} {r[2]}" for r in rows if r[2].startswith('blocks')][:3])
