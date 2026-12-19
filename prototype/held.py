"""Held-reading deviation between two compare trees (base, branch), prototype for the bar sweep.

    python3 held.py <base-tree> <branch-tree> [--json out.json]

A held reading is an analog column of a scene part's terminal (`#<part>.i|v|p`, no `__` in the
part) or a scene-level net (`#net.<name>` with at most one `__`, which a board's header pin
gives), read at a grid row where the base run's value is steady: within STEADY of its own size
(floor the larger of FLOOR by unit and SPAN_SHARE of the column's span over the base run) of the rows before and after. Edges, ripple and anything inside a board or
module are detail and do not count. The deviation is |branch - base| / max(|base|, that floor).

ADC nets are the nets each ADC Block's sketch reads with analogRead.
"""
import json
import sys
from array import array
from pathlib import Path

STEADY = 1e-3
# A reading near zero is measured against this share of its column's span, or FLOOR.
SPAN_SHARE = 0.01
# Voltage and current only: decisions.md Accuracy holds no power column. A reading is measured
# against at least 10 mV or 10 uA, the last digit a maker reads.
FLOOR = {"V": 0.01, "A": 1e-5}
ADC = {
    "blocks/nano-9v-regulator": ["#net.nano__A0"],
    "blocks/nano-aa-pack": ["#net.nano__A0"],
    "blocks/nano-joystick": ["#net.nano__A0", "#net.nano__A1"],
    "blocks/nano-thermistor": ["#net.nano__A0"],
    "blocks/nano-tmp36": ["#net.nano__A0"],
}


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
    out = {}
    for j, c in enumerate(cols):
        out[c["ref"]] = (c["unit"], data[j * rows:(j + 1) * rows])
    return list(times), out


def compare(base, branch, name):
    tb, cb = load(base)
    tr, cr = load(branch)
    worst = None
    adc_worst = None
    count = 0
    if tb != tr:
        return {"run": name, "error": "grids differ"}
    # The compare tool's own measure: a share of the column's span, floored at RESIDUE of the
    # widest span in its unit.
    widest = {}
    for ref, (unit, a) in cb.items():
        widest[unit] = max(widest.get(unit, 0.0), max(a) - min(a))
    span_worst = None
    span_all = None
    for ref, (unit, a) in cb.items():
        if ref not in cr or unit not in FLOOR:
            continue
        b = cr[ref][1]
        is_adc = ref in ADC.get(name, [])
        if not (held_ref(ref) or is_adc):
            continue
        floor = max(FLOOR[unit], SPAN_SHARE * (max(a) - min(a)))
        span = max(max(a) - min(a), 1e-6 * widest[unit]) or 1.0
        if held_ref(ref):
            k = max(range(len(a)), key=lambda i: abs(b[i] - a[i]))
            d = abs(b[k] - a[k]) / span
            if span_all is None or d > span_all["share"]:
                span_all = {"ref": ref, "t_ps": tb[k], "share": d, "base": a[k], "branch": b[k], "unit": unit}
        for i in range(1, len(a) - 1):
            size = max(abs(a[i]), floor)
            if abs(a[i] - a[i - 1]) > STEADY * size or abs(a[i + 1] - a[i]) > STEADY * size:
                continue
            dev = abs(b[i] - a[i]) / size
            count += 1
            row = {"ref": ref, "t_ps": tb[i], "base": a[i], "branch": b[i], "share": dev, "abs": abs(b[i] - a[i]), "unit": unit}
            if held_ref(ref) and (worst is None or dev > worst["share"]):
                worst = row
            sd = abs(b[i] - a[i]) / span
            if held_ref(ref) and (span_worst is None or sd > span_worst["share"]):
                span_worst = dict(row, share=sd)
            if is_adc and (adc_worst is None or row["abs"] > adc_worst["abs"]):
                adc_worst = row
    return {"run": name, "held_rows": count, "worst": worst, "adc_worst": adc_worst, "span_worst": span_worst, "span_all": span_all}


def main():
    base, branch = Path(sys.argv[1]), Path(sys.argv[2])
    results = []
    for kind in ("blocks", "pack"):
        for run in sorted((base / kind).iterdir()):
            other = branch / kind / run.name
            if (run / "traces" / "index.json").is_file() and (other / "traces" / "index.json").is_file():
                results.append(compare(run, other, f"{kind}/{run.name}"))
    results.sort(key=lambda r: -(r.get("worst") or {}).get("share", 0))
    for r in results:
        w = r.get("worst")
        if w:
            print(f"{r['run']}: worst {w['share']:.3e} {w['ref']} at {w['t_ps']/1e9:.3f} ms base {w['base']:.6g} branch {w['branch']:.6g} {w['unit']}")
        if r.get("span_worst"):
            w = r["span_worst"]
            print(f"  of span, steady rows {w['share']:.3e} {w['ref']} at {w['t_ps']/1e9:.3f} ms")
        if r.get("span_all"):
            w = r["span_all"]
            print(f"  of span, every row {w['share']:.3e} {w['ref']} at {w['t_ps']/1e9:.3f} ms")
        if r.get("adc_worst"):
            a = r["adc_worst"]
            print(f"  adc {a['ref']} moved {a['abs']:.3e} V ({a['abs']/(5/1024):.3e} LSB at 5 V) share {a['share']:.3e}")
    if len(sys.argv) > 4 and sys.argv[3] == "--json":
        Path(sys.argv[4]).write_text(json.dumps(results, indent=1))


main()
