"""Logic-threshold margins: each pin of a part with an input threshold, at steady rows, against
the nearer threshold, as a share of the part's supply. Base runs of a compare tree.

    python3 logic_near.py <compare-tree> > logic-near.json
"""
import json, sys, glob
from array import array
from pathlib import Path
SUPPLY = ("VCC", "VDD", "VDDIO", "AVCC", "VIN", "V+", "5V")
GROUND = ("GND", "GND_8", "GND_22", "VSS")
STEADY = 1e-3
FROM_ROW = 100
def load(run):
    index = json.loads((run / "traces/index.json").read_text())
    rows = index["rows"]; cols = index["analog"]["columns"]
    data = array("d"); data.frombytes((run / "traces/analog.f64").read_bytes())
    return {c["ref"]: data[j * rows:(j + 1) * rows] for j, c in enumerate(cols)}, rows
tree = Path(sys.argv[1]); out = []
for f in sorted(glob.glob(str(tree / "netlists/branch/*.json"))):
    if f.endswith(".full.json"):
        continue
    name = Path(f).stem
    netlist = json.load(open(f))
    cols, rows = load(tree / "branch/blocks" / name)
    def col(net):
        return None if net == "GND" else cols.get(f"#net.{net}")
    users = {}
    for q in netlist["parts"]:
        for net in q.get("pins", {}).values():
            users.setdefault(net, set()).add(q["name"])
    for p in netlist["parts"]:
        th = p.get("input_threshold")
        if not th:
            continue
        pins = p.get("pins", {})
        vcc = next((pins[k] for k in SUPPLY if k in pins), None)
        gnd = next((pins[k] for k in GROUND if k in pins), "GND")
        cv = col(vcc) if vcc else None
        if cv is None:
            continue
        cg = col(gnd)
        for pin, net in pins.items():
            if pin in SUPPLY or pin in GROUND or net in (vcc, gnd, "GND"):
                continue
            c = col(net)
            # A pin on a net no other part reaches is unused, and floats.
            if c is None or len(users.get(net, ())) < 2:
                continue
            best = None
            # From 100 ms, once the firmware has set its pins.
            for i in range(max(1, FROM_ROW), rows - 1):
                g = cg[i] if cg is not None else 0.0
                s = cv[i] - g
                if s < 1.0:
                    continue
                v = c[i] - g
                size = max(abs(v), 0.01)
                if abs(c[i] - c[i - 1]) > STEADY * size or abs(c[i + 1] - c[i]) > STEADY * size:
                    continue
                lo = th["low"]["value"] * (s if th["low"]["unit"] == "1" else 1)
                hi = th["high"]["value"] * (s if th["high"]["unit"] == "1" else 1)
                if v >= hi:
                    m = (v - hi) / s
                elif v <= lo:
                    m = (lo - v) / s
                else:
                    m = -min(v - lo, hi - v) / s
                if best is None or m < best[0]:
                    best = (m, i, v, s)
            if best:
                out.append({"run": name, "part": p["name"], "kind": p["kind"], "pin": pin, "net": net,
                            "share_of_supply": best[0], "v": best[2], "supply": best[3], "row": best[1]})
json.dump(out, sys.stdout, indent=1)
