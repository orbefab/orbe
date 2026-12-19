"""Prototype edge and wiring sweep (measurement 6).

    python3 edges.py <compare-tree> <orbe> > edges.json

For each digital line of each Block's 2 s run: the line's rise (10 to 90%, 2.2 R C) from the
driver's resistance and its load, against a quarter of the shortest gap between edges on it.
R is the driving pin's output resistance, plus a series resistor when the pin drives the line
through one, or a pull-up's resistance when no push-pull pin drives it. C is each pin on the line
(PIN_PF by kind, 10 pF where the kind has no figure) plus each wire's length times pF per cm
times slack, plus each breadboard strip's pF. A wire between two holes has its straight length;
a wire to a module pin is taken as WIRE_TO_PIN_CM long.
"""
import json, re, subprocess, sys, itertools, math
from collections import defaultdict
from pathlib import Path

# Input pin capacitance, pF. hc595: TI SCLS041 CI 3.5 pF typ. The others give no figure, so 10 pF,
# a typical CMOS input with its package, is assumed (inferred).
PIN_PF = {"hc595": 3.5}
DEFAULT_PF = 10.0
WIRE_TO_PIN_CM = 10.0
PITCH_CM = 0.254
PASSIVE = {"resistor", "capacitor", "led", "diode", "voltage_source", "linear_regulator", "switch", "potentiometer"}
# A line a taker pin of these names is on rises through its pull-ups: I2C and 1-Wire. The
# MCU's own pull-up counts, since Wire and OneWire leave it on (inferred).
OPEN_DRAIN = {"SDA", "SCL", "DQ"}
RAIL = re.compile(r"(^|__)(5V|3V3|VCC|VDD|VBAT|VIN|VBUS|IOREF|V5|V3)$", re.I)

def hole_xy(h):
    m = re.fullmatch(r"([a-jWXYZ])(\d+)", h)
    if not m:
        return None
    row, col = m.group(1), int(m.group(2))
    y = {"W": -3, "X": -2, "Y": 14, "Z": 15}.get(row)
    if y is None:
        y = "abcde".index(row) if row in "abcde" else 7 + "fghij".index(row)
    return col * PITCH_CM, y * PITCH_CM

def expand(rng):
    # "bb.a1 to bb.e1" -> holes
    a, _, b = rng.partition(" to ")
    pa = a.split(".", 1)[1]; out = [pa]
    if b:
        pb = b.split(".", 1)[1]
        ra, ca = pa[0], int(pa[1:]); rb, cb = pb[0], int(pb[1:])
        if ra == rb:
            out = [f"{ra}{c}" for c in range(ca, cb + 1)]
        else:
            rows = "abcdefghij"
            out = [f"{r}{ca}" for r in rows[rows.index(ra):rows.index(rb) + 1]]
    return out

def strip_ranges(pins):
    return [p for p in pins if p.startswith("bb.")]

def jsonc(text):
    text = re.sub(r"//[^\n]*", "", text)
    text = re.sub(r",(\s*[}\]])", r"\1", text)
    return json.loads(text)

def vcd_edges(path):
    ids, part = {}, None
    times = defaultdict(list); t = 0; header = True
    for line in open(path):
        line = line.strip()
        if header:
            if line.startswith("$scope"):
                part = line.split()[2]
            elif line.startswith("$var"):
                f = line.split(); ids[f[3]] = (part, f[4])
            elif line.startswith("$enddefinitions"):
                header = False
            continue
        if line.startswith("#"):
            t = int(line[1:]); continue
        if line and line[0] in "01xz" and len(line) > 1 and line[1:] in ids:
            if t > 0:
                times[ids[line[1:]]].append(t)
    return times

def block(tree, name, orbe, root):
    netlist = json.load(open(tree / "netlists/branch" / f"{name}.json"))
    run = tree / "branch/blocks" / name
    scene_dir = root / "blocks" / name
    nets_json = json.loads(subprocess.run([orbe, "nets", "--json"], cwd=scene_dir, capture_output=True, text=True).stdout)
    scene = jsonc((scene_dir / "scene.jsonc").read_text())
    hole_net, pin_net, strips = {}, {}, defaultdict(int)
    for n in nets_json["data"]["nets"]:
        for p in n["pins"]:
            if p.startswith("bb."):
                for r in p.split(", "):
                    strips[n["name"]] += 1
                    for h in expand(r):
                        hole_net[h] = n["name"]
            else:
                pin_net[p] = n["name"]
    wires = defaultdict(list)  # net -> [(kind, cm)]
    for w in scene.get("wires", []):
        a, b = w[0], w[1]
        def where(e):
            if e.startswith("bb."):
                return hole_net.get(e[3:]), hole_xy(e[3:])
            return pin_net.get(e), None
        na, xa = where(a); nb, xb = where(b)
        net = na or nb
        if not net:
            continue
        if xa and xb:
            wires[net].append(("hole", math.dist(xa, xb)))
        else:
            wires[net].append(("pin", WIRE_TO_PIN_CM))
    on = defaultdict(list)  # net -> [(part, pin, kind)]
    parts = {p["name"]: p for p in netlist["parts"]}
    for p in netlist["parts"]:
        for pin, net in p.get("pins", {}).items():
            on[net].append((p["name"], pin, p["kind"]))
    rails = {n for n in netlist["nets"] if RAIL.search(n)}
    for p in netlist["parts"]:
        if p["kind"] == "linear_regulator":
            rails.update(v for k, v in p["pins"].items() if k.lower() in ("out", "vout", "output"))
    edges = vcd_edges(run / "traces/logic.vcd")
    # The shortest gap on a line is the shortest between two edges of one pin on it, so a taker
    # that reads an edge a few ps after its driver adds no gap.
    net_gap, net_count = {}, defaultdict(int)
    for (part, pin), ts in edges.items():
        net = parts.get(part, {}).get("pins", {}).get(pin)
        if net and len(ts) >= 2:
            ts = sorted(ts)
            g = min(b - a for a, b in zip(ts, ts[1:]))
            net_gap[net] = min(net_gap.get(net, g), g)
            net_count[net] = max(net_count[net], len(ts))
    lines = []
    for net, gap in net_gap.items():
        ts = range(net_count[net])
        if net in rails or net == "GND":
            continue
        drive = [parts[p]["output"]["high_resistance"]["value"] for p, _, k in on[net] if "output" in parts[p]]
        open_drain = any((pin.upper() in OPEN_DRAIN or (k in ("bme280", "bmp280") and pin in ("SCK", "SDI")))
                         and "output" not in parts[p] for p, pin, k in on[net])
        r, how = None, None
        if open_drain:
            ups = [parts[p]["resistance"]["value"] for p, pin, k in on[net] if k == "resistor"
                   and [v for q, v in parts[p]["pins"].items() if q != pin][0] in rails]
            ups += [parts[p]["pull_up_resistance"]["value"] for p, _, k in on[net] if "pull_up_resistance" in parts[p]]
            if ups:
                r, how = 1 / sum(1 / u for u in ups), "open-drain"
        elif drive:
            r, how = min(drive), "pin"
        else:
            for p, pin, k in on[net]:
                if k != "resistor":
                    continue
                other = [v for q, v in parts[p]["pins"].items() if q != pin][0]
                ohm = parts[p]["resistance"]["value"]
                if other in rails:
                    if r is None or ohm < r:
                        r, how = ohm, "pull-up"
                else:
                    od = [parts[q]["output"]["high_resistance"]["value"] for q, _, _ in on[other] if "output" in parts[q]]
                    if od and (r is None or min(od) + ohm < r):
                        r, how = min(od) + ohm, "series"
        if r is None:
            continue
        pins_pf = sum(PIN_PF.get(k, DEFAULT_PF) for p, _, k in on[net] if k not in PASSIVE)
        lines.append({"net": net, "gap_ps": gap, "edges": len(ts), "r": r, "how": how, "pins_pf": pins_pf,
                      "hole_cm": sum(c for k, c in wires[net] if k == "hole"),
                      "pin_cm": sum(c for k, c in wires[net] if k == "pin"),
                      "strips": strips.get(net, 0)})
    return lines

def main():
    tree, orbe = Path(sys.argv[1]), sys.argv[2]
    root = Path(__file__).resolve().parent.parent
    out = {}
    for f in sorted((tree / "netlists/branch").glob("*.json")):
        if f.name.endswith(".full.json"):
            continue
        out[f.stem] = block(tree, f.stem, orbe, root)
    json.dump(out, sys.stdout, indent=1)

main()
