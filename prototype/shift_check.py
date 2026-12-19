"""Prototype check for shift-register records: held readings against docs/engine/bars.md, and
the bits of the base run (decoded from logic.vcd at each record's head target, CLK rise samples
DIN) against the branch run's records in link.csv, by hash.

    python3 shift_check.py <base-tree> <branch-tree> [names...]

Held reading (bars.md): a V or A column of `#net.X` with at most one `__`, or of a terminal of a
part with no `__`. Steady at a row when it moves by less than 0.1% of its size (its value, at
least 10 mV or 10 uA) from the row before and after, in the base run. Bar: 1% of a reading of
10 mV / 10 uA or more, else 0.1 mV / 1 uA. Bus refs are the lines of each shift target's clock
and data pins (nets joined through resistors, stopping at rails), and the terminals of parts
with a pin on them; they are reported apart.
"""
import hashlib
import json
import sys
from array import array
from pathlib import Path

FLOOR = {"V": 0.01, "A": 1e-5}
UNDER = {"V": 1e-4, "A": 1e-6}
KINDS = {"max7219": ("CLK", "DIN", "DOUT"), "hc595": ("SRCLK", "SER", "QHp")}


def held_ref(ref):
    if ref.startswith("#net."):
        return ref[5:].count("__") <= 1
    part = ref[1:].rsplit(".", 1)[0]
    return "__" not in part


def load(run):
    index = json.loads((run / "traces" / "index.json").read_text())
    rows = index["rows"]
    cols = index["analog"]["columns"]
    data = array("d")
    data.frombytes((run / "traces" / "analog.f64").read_bytes())
    times = array("Q")
    times.frombytes((run / "traces" / "time.u64").read_bytes())
    return list(times), {c["ref"]: (c["unit"], data[j * rows:(j + 1) * rows]) for j, c in enumerate(cols)}


def bus(run):
    doc = json.loads((run / "netlist.json").read_text())
    parts = doc["parts"]
    rails = {doc.get("ground", "GND"), "GND"}
    for p in parts:
        if p["kind"] == "voltage_source":
            rails.update(p["pins"].values())
        if p["kind"] == "linear_regulator":
            rails.add(p["pins"]["out"])
    targets, nets = [], set()
    for p in parts:
        pins = KINDS.get(p.get("kind"))
        if pins and p.get("pins"):
            targets.append((p["name"], p["kind"], pins, p["pins"]))
            nets.update(p["pins"][pin] for pin in pins)
    grew = True
    while grew:
        grew = False
        for p in parts:
            if p["kind"] != "resistor":
                continue
            a, b = p["pins"]["a"], p["pins"]["b"]
            for x, y in ((a, b), (b, a)):
                if x in nets and y not in nets and y not in rails:
                    nets.add(y)
                    grew = True
    on = {p["name"] for p in parts if any(n in nets for n in (p.get("pins") or {}).values())}
    return targets, nets, on


def is_bus(ref, nets, parts):
    if ref.startswith("#net."):
        return ref[5:] in nets
    return ref[1:].split(".", 1)[0] in parts


def held(base, branch, nets, parts):
    tb, cb = load(base)
    tr, cr = load(branch)
    if tb != tr:
        return {"error": "grids differ"}
    out = {"rows": 0, "fail": 0, "worst": {}, "bus_worst": None}
    for ref, (unit, a) in cb.items():
        if unit not in FLOOR or not held_ref(ref) or ref not in cr:
            continue
        b = cr[ref][1]
        busy = is_bus(ref, nets, parts)
        for i in range(1, len(a) - 1):
            size = max(abs(a[i]), FLOOR[unit])
            if abs(a[i] - a[i - 1]) >= 1e-3 * size or abs(a[i + 1] - a[i]) >= 1e-3 * size:
                continue
            d = abs(b[i] - a[i])
            big = abs(a[i]) >= FLOOR[unit]
            allowed = 0.01 * abs(a[i]) if big else UNDER[unit]
            ratio = d / allowed
            row = {"ref": ref, "t_ms": tb[i] / 1e9, "base": a[i], "branch": b[i], "unit": unit,
                   "share": d / abs(a[i]) if big else None, "abs": d, "of_bar": ratio}
            if busy:
                if out["bus_worst"] is None or ratio > out["bus_worst"]["of_bar"]:
                    out["bus_worst"] = row
                continue
            out["rows"] += 1
            out["fail"] += ratio > 1
            key = ("big" if big else "small") + unit
            if key not in out["worst"] or ratio > out["worst"][key]["of_bar"]:
                out["worst"][key] = row
    return out


def vcd(run, signals):
    ids, scope, out = {}, None, {s: [] for s in signals}
    t = 0
    with open(run / "traces" / "logic.vcd") as f:
        for line in f:
            if line.startswith("$scope"):
                scope = line.split()[2]
            elif line.startswith("$var"):
                w = line.split()
                name = f"{scope}.{w[4]}"
                if name in out:
                    ids.setdefault(w[3], []).append(name)
            elif line.startswith("#"):
                t = int(line[1:])
            elif line[:1] in "01" and line[1:].strip() in ids:
                for name in ids[line[1:].strip()]:
                    out[name].append((t, line[0] == "1"))
    return out


def records(run):
    rows = []
    link = run / "traces" / "link.csv"
    if not link.exists():
        return rows
    for line in link.read_text().splitlines()[1:]:
        c = line.split(",")
        if c[4] == "spi":
            rows.append((int(c[1]), int(c[0]), int(c[7]), c[8]))
    return rows


def bits_between(clk, din, start, end):
    """Base bits: DIN's level before each CLK rise in [start, end]."""
    out = []
    k = 0
    level = False
    prev_clk = False
    for t, v in clk:
        while k < len(din) and din[k][0] < t:
            level = din[k][1]
            k += 1
        if v and not prev_clk and start <= t <= end:
            out.append(level)
        prev_clk = v
    return out


def main():
    base, branch = Path(sys.argv[1]), Path(sys.argv[2])
    names = sys.argv[3:]
    total = {"held_rows": 0, "fail": 0}
    for kind in ("blocks", "pack"):
        if not (base / kind).is_dir():
            continue
        for run in sorted((base / kind).iterdir()):
            name = f"{kind}/{run.name}"
            if names and run.name not in names:
                continue
            other = branch / kind / run.name
            if not (run / "netlist.json").exists() or not other.exists():
                continue
            targets, nets, parts = bus(run)
            if not targets:
                continue
            h = held(run, other, nets, parts)
            line = f"{name}: "
            if "error" in h:
                print(line + h["error"])
                continue
            total["held_rows"] += h["rows"]
            total["fail"] += h["fail"]
            print(line + f"held rows {h['rows']}, past the bar {h['fail']}")
            for key, w in sorted(h["worst"].items()):
                share = f"{w['share']*100:.4f}%" if w["share"] is not None else f"{w['abs']:.3g} {w['unit']}"
                print(f"  worst {key}: {w['ref']} at {w['t_ms']:.3f} ms {w['base']:.6g} -> {w['branch']:.6g} ({share}, {w['of_bar']:.3f} of the bar)")
            if h["bus_worst"]:
                w = h["bus_worst"]
                print(f"  bus line (record's own): {w['ref']} at {w['t_ms']:.3f} ms {w['base']:.4g} -> {w['branch']:.4g} {w['unit']}")
            recs = records(other)
            if not recs:
                print("  no records")
                continue
            # The head: the target whose data pin is not another target's serial out.
            outs = {pins[o] for _, _, (_, _, o), pins in targets}
            head = next(t for t in targets if t[3][t[2][1]] not in outs)
            hname, _, (c, d, _), _ = head
            edges = vcd(run, [f"{hname}.{c}", f"{hname}.{d}"])
            clk, din = edges[f"{hname}.{c}"], edges[f"{hname}.{d}"]
            same = 0
            first_bad = None
            prev_end = 0
            for start, end, n, hsh in recs:
                bits = bits_between(clk, din, prev_end + 1, end)
                prev_end = end
                data = bytes(int("".join("1" if b else "0" for b in bits[i:i + 8]), 2) for i in range(0, len(bits) // 8 * 8, 8))
                ok = len(data) == n and len(bits) % 8 == 0 and hashlib.sha256(data).hexdigest()[:16] == hsh
                same += ok
                if not ok and first_bad is None:
                    first_bad = (start, end, n, len(bits))
            rises = sum(1 for i, (t, v) in enumerate(clk) if v and (i == 0 or not clk[i - 1][1]))
            print(f"  bus {hname}: {len(recs)} records, {same} equal the base bits by hash, base clock rises {rises}, record bits {8 * sum(r[2] for r in recs)}" + (f", first apart {first_bad}" if first_bad else ""))
    print(f"total held rows {total['held_rows']}, past the bar {total['fail']}")


main()
