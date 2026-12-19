import json, itertools
d = json.load(open("edges.json"))
lines = [(b, l) for b, v in d.items() for l in v]
def rise(l, cm, slack, strip):
    c = l["pins_pf"] + (l["hole_cm"] + l["pin_cm"]) * cm * slack + l["strips"] * strip
    return 2.2 * l["r"] * c * 1e-12 * 1e12, c  # ps
print(f"{len(lines)} lines in {len(d)} Blocks; {sum(l['how']!='pin' for _, l in lines)} rise through a resistor")
print("pF/cm slack pF/strip | lines past gap/4 | worst rise/(gap/4) | Blocks")
grid = []
for cm, slack, strip in itertools.product([0.5, 1.0, 1.5], [1, 1.5, 2], [2, 3.5, 5]):
    past, worst = [], (0, None)
    for b, l in lines:
        r, c = rise(l, cm, slack, strip)
        ratio = r / (l["gap_ps"] / 4)
        if ratio > worst[0]: worst = (ratio, f"{b} {l['net']}")
        if ratio > 1: past.append(f"{b}:{l['net']}")
    grid.append({"pf_cm": cm, "slack": slack, "pf_strip": strip, "past": past, "worst": worst})
    print(f"{cm:4} {slack:4} {strip:4} | {len(past):3} | {worst[0]:.3f} {worst[1]} | {sorted(set(p.split(':')[0] for p in past))}")
# Today's bound: 25 pF on every line.
past = [f"{b}:{l['net']}" for b, l in lines if 2.2 * l['r'] * 25 > l['gap_ps'] / 4]
print("flat 25 pF:", len(past), past)
print("per line at 1 pF/cm, slack 1.5, 3.5 pF/strip:")
for b, l in sorted(lines, key=lambda x: -rise(x[1], 1, 1.5, 3.5)[0] / x[1]["gap_ps"]):
    r, c = rise(l, 1, 1.5, 3.5)
    if l["how"] != "pin":
        print(f"  {b:24s} {l['net']:16s} {l['how']:10s} R {l['r']:7.0f} C {c:5.1f} pF rise {r/1e3:8.1f} ns gap/4 {l['gap_ps']/4e3:8.1f} ns ratio {r/(l['gap_ps']/4):.3f}")
json.dump(grid, open("edge-sweep.json", "w"), indent=1)

# Variants: the time to reach 0.7 of the supply (1.2 RC, I2C's VIH) instead of 10 to 90%, and a
# data line held to its bus clock's gap (SDA to SCL), since SDA only has to settle before SCL rises.
CLOCK = {}
for b, v in d.items():
    nets = {l["net"]: l for l in v}
    for l in v:
        if l["how"] == "open-drain":
            CLOCK.setdefault(b, {})
pairs = {"nano__A4": "nano__A5", "board__GPIO8": "board__GPIO9", "imu__SDA": "imu__SCL", "lcd__SDA": "lcd__SCL"}
def gap_of(b, l, clocked):
    if clocked and l["net"] in pairs:
        other = [m for m in d[b] if m["net"] == pairs[l["net"]]]
        if other:
            return other[0]["gap_ps"]
    return l["gap_ps"]
print("variant | grid point | lines past | Blocks")
for name, k, clocked in (("10-90%, own gap", 2.2, False), ("to 0.7 VDD, own gap", 1.2, False), ("10-90%, clock gap", 2.2, True), ("to 0.7 VDD, clock gap", 1.2, True)):
    for cm, slack, strip in ((0.5, 1, 2), (1.0, 1.5, 3.5), (1.5, 2, 5)):
        past = []
        for b, l in lines:
            c = l["pins_pf"] + (l["hole_cm"] + l["pin_cm"]) * cm * slack + l["strips"] * strip
            if k * l["r"] * c > gap_of(b, l, clocked) / 4:
                past.append(f"{b}:{l['net']}")
        print(f"{name:22s} | {cm} pF/cm x{slack}, {strip} pF/strip | {len(past)} | {past}")

def worst(k, clocked, cm, slack, strip, how=None):
    best = (0, "")
    for b, l in lines:
        if how and (l["how"] == "pin") != (how == "pin"):
            continue
        c = l["pins_pf"] + (l["hole_cm"] + l["pin_cm"]) * cm * slack + l["strips"] * strip
        ratio = k * l["r"] * c / (gap_of(b, l, clocked) / 4)
        best = max(best, (ratio, f"{b} {l['net']}"))
    return best
print("worst push-pull line, 10-90%, own gap, 1.5 pF/cm x2, 5 pF/strip:", worst(2.2, False, 1.5, 2, 5, "pin"))
print("worst line, to 0.7 VDD, clock gap, 1.5 pF/cm x2, 5 pF/strip:", worst(1.2, True, 1.5, 2, 5))
print("worst line, to 0.7 VDD, clock gap, 0.5 pF/cm x1, 2 pF/strip:", worst(1.2, True, 0.5, 1, 2))
