#!/usr/bin/env python3
"""Moves a breadboard scene onto a perfboard by itself: a trial of `orbe board move`.

    place.py <scene.jsonc> --board 30x20 --type ./boards/perf-30x20 --out <new.jsonc> [--keep] [--orbe <path>]

`--keep` leaves every part where it is on the breadboard. Without it the parts are placed anew, so
the wires below are short. Each net becomes bridges between neighbours and insulated wires.
"""
import argparse, json, math, random, re, subprocess, sys
from collections import defaultdict

ROWS = {**{c: 4 + i for i, c in enumerate("abcde")}, **{c: 11 + i for i, c in enumerate("fghij")}, "W": 0, "X": 1, "Y": 18, "Z": 19}
COLOURS = ["#2563eb", "#2e8b57", "#e0c020", "#8b5cf6", "#e07b24", "#2b7bd1", "#c2478a", "#0aa294"]

def orbe(path, *args):
    out = subprocess.run([path, *args], capture_output=True, text=True)
    m = re.search(r"are in (\S+)", out.stdout)
    if m and not out.stdout.startswith("{"):
        return open(m.group(1)).read()
    if out.returncode and not out.stdout.startswith("{"):
        sys.exit(out.stdout + out.stderr)
    return out.stdout

def grid(hole):
    m = re.fullmatch(r"([A-Za-z])(\d+)", hole)
    return (int(m.group(2)), ROWS[m.group(1)])

def turned(p, k):
    x, y = p
    return [(x, y), (-y, x), (-x, -y), (y, -x)][k % 4]

class Part:
    def __init__(self, name, legs, box, pin, turn):
        self.name, self.legs, self.box, self.pin, self.turn = name, legs, box, pin, turn
        self.shapes = []
        for k in range(4):
            legs_k = [(net, turned(p, k), label) for net, p, label in self.legs]
            xs, ys = zip(*[turned(c, k) for c in [(box[0], box[1]), (box[2], box[3])]])
            self.shapes.append((legs_k, (min(xs), min(ys), max(xs), max(ys))))

def tree(points, own=()):
    """Kruskal over the holes of a net, by the length of the wire. `own` is who holds each hole: two
    legs of one pin, such as a Nano's two GND, are joined inside the part."""
    n = len(points)
    pairs = sorted((math.dist(points[a], points[b]), a, b) for a in range(n) for b in range(a))
    up = list(range(n))
    def top(a):
        while up[a] != a:
            a = up[a]
        return a
    out = []
    for a in range(len(own)):
        for b in range(a):
            if own[a] == own[b]: up[top(a)] = top(b)
    for d, a, b in pairs:
        ta, tb = top(a), top(b)
        if ta != tb:
            up[ta] = tb
            out.append((d, a, b))
    return out

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("scene"); ap.add_argument("--board", required=True); ap.add_argument("--type", required=True)
    ap.add_argument("--out", required=True); ap.add_argument("--keep", action="store_true"); ap.add_argument("--orbe", default="orbe")
    ap.add_argument("--circuit", action="store_true", help="the parts start anywhere on a perfboard, wired pin to pin")
    ap.add_argument("--steps", type=int, default=30000); ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    columns, rows = map(int, a.board.split("x"))
    facts = json.loads(orbe(a.orbe, "board", "facts", a.scene))
    sheet = json.loads(orbe(a.orbe, "sheet", a.scene, "--json"))["data"]
    top = [i for i in facts["instances"] if "." not in i["path"]]
    boxes = {i["path"]: b for i, b in zip(top, facts["boxes"])}
    boards = {b["ref"] for b in sheet["build"]["boards"]} or {"bb"}
    where = {p["refs"][0]: p for p in sheet["wiring"]["placed"]}
    # The board's own middle, to read a box in holes.
    board = next(iter(boards))
    cx = {30: 15.5, 63: 32.0}[max(int(re.sub(r"\D", "", l["hole"])) for p in sheet["build"]["parts"] for u in p["uses"] for l in u["legs"]) > 30 and 63 or 30]
    cy = 9.5
    if a.circuit:  # the start is a 60 by 20 perfboard, with the rows a to t one after another
        ROWS.update({chr(97 + k): k for k in range(20)}); cx = 30.5
    hole = lambda x, z: (x / 2.54 + cx, -z / 2.54 + cy)
    parts, loose, keepers = [], [], {}
    used = defaultdict(int)
    for part, pins in facts["nets"].items():
        for net in {n for n in pins.values() if n}:
            used[net] += part not in boards
    # A net joins something only when two places need it.
    count = defaultdict(int)
    for p in sheet["build"]["parts"]:
        for use in p["uses"]:
            name = use["ref"]
            if name in boards: continue
            nets = facts["nets"][name]
            if not use["legs"]:
                if use["sits"]["how"] != "plugs_into" and any(used[n] > 1 for n in nets.values() if n):
                    loose.append((name, [(pin, n) for pin, n in nets.items() if n and used[n] > 1]))
                continue
            at = where[name]
            ox, oy = grid(at["hole"].split(".")[1])
            legs = []
            for l in use["legs"]:
                x, y = grid(l["hole"].split(".")[1])
                legs.append((nets.get(l["pin"]), (x - ox, y - oy), l["pin"]))
            b = boxes[name]
            x0, y1 = hole(b["min"][0], b["min"][2]); x1, y0 = hole(b["max"][0], b["max"][2])
            parts.append(Part(name, legs, (x0 - ox, y0 - oy, x1 - ox, y1 - oy), at["pin"], round(at["turn"])))
            keepers[name] = (ox, oy, 0)
    for name, pins in loose:  # a cable's wires, side by side at one place
        parts.append(Part(name + "~", [(net, (k, 0), pin) for k, (pin, net) in enumerate(pins)], (-0.4, -0.4, len(pins) - 0.6, 0.4), None, 0))
    for p in parts:
        for net, _, _ in p.legs:
            count[net] += 1
    live = {n for n, c in count.items() if n and c > 1 and used[n] > 1}

    def cost(place):
        nets, bad, taken = defaultdict(list), 0.0, set()
        rects = []
        for p in parts:
            x, y, k = place[p.name]
            legs, (x0, y0, x1, y1) = p.shapes[k]
            for net, (dx, dy), _ in legs:
                h = (x + dx, y + dy)
                if not (1 <= h[0] <= columns and 0 <= h[1] < rows): bad += 5
                if h in taken: bad += 5
                taken.add(h)
                if net in live: nets[net].append(h)
            rects.append((x + x0, y + y0, x + x1, y + y1))
            over = max(0, 0.2 - (y + y0) - 0.8) + max(0, (y + y1) - rows) + max(0, 0.2 - (x + x0)) + max(0, (x + x1) - columns - 0.8)
            bad += 0.3 * over
        for i in range(len(rects)):
            for j in range(i):
                r, s = rects[i], rects[j]
                w, h = min(r[2], s[2]) - max(r[0], s[0]), min(r[3], s[3]) - max(r[1], s[1])
                if w > 0.05 and h > 0.05: bad += 2 + w * h
        return sum(sum(d for d, _, _ in tree(list(set(hs)))) for hs in nets.values()) + 12 * bad, bad

    rnd = random.Random(a.seed)
    anchor = max((p for p in parts if p.pin), key=lambda p: len(p.legs))
    place = dict(keepers)
    if not a.keep:  # the biggest part stays put, moved onto a small board
        x, y, _ = keepers[anchor.name]
        ys = [dy for _, (_, dy), _ in anchor.legs]
        place[anchor.name] = (x, y - max(0, y + max(ys) - rows + 2), 0)
    for p in parts:
        if p.name not in place:
            spots = [(x, y, 0) for y in (0, 1, 2, 9, 10, rows - 2) for x in range(1, columns - len(p.legs) + 2)]
            place[p.name] = min(spots, key=lambda s: cost({**{q.name: (99, 99, 0) for q in parts}, **place, p.name: s})[0])
    start = cost(place)
    if not a.keep:
        best, now = dict(place), start[0]
        low = now
        movers = [p for p in parts if p is not anchor]
        for step in range(a.steps):
            heat = 8.0 * (1 - step / a.steps) ** 2 + 0.05
            p = rnd.choice(movers); old = place[p.name]
            if rnd.random() < 0.15 and len(movers) > 1:
                q = rnd.choice(movers); keep = (place[p.name], place[q.name])
                place[p.name], place[q.name] = keep[1], keep[0]
                new = cost(place)[0]
                if new <= now or rnd.random() < math.exp((now - new) / heat): now = new
                else: place[p.name], place[q.name] = keep
            else:
                reach = max(1, int(8 * (1 - step / a.steps)))
                place[p.name] = (old[0] + rnd.randint(-reach, reach), old[1] + rnd.randint(-reach, reach), rnd.randrange(4) if rnd.random() < 0.25 else old[2])
                new = cost(place)[0]
                if new <= now or rnd.random() < math.exp((now - new) / heat): now = new
                else: place[p.name] = old
            if now < low - 1e-9: low, best = now, dict(place)
        place = best
    end = cost(place)

    # The wires, by net.
    wires, total, bridges, unders = [], 0.0, 0, 0
    ground, power = None, set()
    label = lambda h: f"hb.{chr(97 + h[1])}{h[0]}"
    at_net, name_of, landing = defaultdict(list), {}, {}
    for p in parts:
        x, y, k = place[p.name]
        for net, (dx, dy), pin in p.shapes[k][0]:
            h = (x + dx, y + dy)
            name_of[h] = f"{p.name}.{pin}" if p.pin else f"to {p.name[:-1]}.{pin}"
            if not p.pin: landing[(p.name[:-1], pin)] = h
            if net in live: at_net[net].append(h)
    tint = {}
    for net, holes in sorted(at_net.items()):
        colour = "#161616" if net == "GND" else "#d12b2b" if re.search(r"5V|3V3|VIN|VCC", net) else COLOURS[len(tint) % len(COLOURS)]
        if colour not in ("#161616", "#d12b2b"): tint[net] = colour
        holes = sorted(set(holes))
        for d, i, j in tree(holes, [name_of[h] for h in holes]):
            p, q = holes[i], holes[j]
            say = f"// {name_of[p]} to {name_of[q]}"
            if d <= 1.01:
                wires.append(f'    ["{label(p)}", "{label(q)}", {{ "kind": "bridge" }}], {say}'); bridges += 1
            else:
                wires.append(f'    ["{label(p)}", "{label(q)}", {{ "kind": "under", "color": "{colour}" }}], {say}'); unders += 1; total += d * 2.54
    for (name, pin), h in landing.items():
        wires.append(f'    ["{label(h)}", "{name}.{pin}"],')

    # The scene again, with its own words for the parts.
    text = open(a.scene).read()
    text = re.sub(rf'^\s*"{board}": \{{ "type".*\n', f'    "hb": {{ "type": "{a.type}" }},\n', text, count=1, flags=re.M)
    text = re.sub(rf'^\s*"{board}": \{{ "at".*\n', '    "hb": { "at": [0, 0, 5] },\n', text, count=1, flags=re.M)
    for p in parts:
        if not p.pin: continue
        x, y, k = place[p.name]
        turn = (p.turn + 90 * k) % 360
        spin = f', "rotate": [0, 0, {turn}]' if turn else ""
        text = re.sub(rf'^\s*"{p.name}": \{{ "on".*\n', f'    "{p.name}": {{ "on": {{ "{p.pin}": "{label((x, y))}" }}{spin} }},\n', text, count=1, flags=re.M)
    text = re.sub(r'  "wires": \[.*?\n  \],', lambda _: '  "wires": [\n' + "\n".join(wires) + "\n  ],", text, flags=re.S)
    head = f"// Moved from {a.scene} by place.py: {bridges} bridges and {unders} wires below, {total / 10:.0f} cm.\n"
    open(a.out, "w").write(head + text)
    print(f"{a.out}: {bridges} bridges, {unders} wires below, {total / 10:.0f} cm, trouble {end[1]:.1f}")
    if end[1] >= 5: sys.exit("it does not fit: two parts share a place, or a leg is off the board")

main()
