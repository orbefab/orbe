"""Trial. Runs the builds on both engines and prints one table of the same measurements.

python3 packages/motion/table.py <folder of examples/motion> <folder of netlists>
"""

import copy
import json
import math
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

BIN, NETS = sys.argv[1] + "/motion", sys.argv[2]
G = 9.80665


def net(build, engine="own", tick=500, steps=2, presses=(500,)):
    doc = json.load(open(f"{NETS}/{build}.json"))
    if engine is None:
        del doc["motion"]
    elif "motion" in doc:
        doc["motion"].update(engine=engine, tick_us=tick, steps=steps)
    for part in doc["parts"]:
        if part["name"] == "btn":
            part["events"] = [
                e
                for ms in presses
                for e in ({"t_ps": ms * 10**9, "state": "closed"}, {"t_ps": (ms + 50) * 10**9, "state": "open"})
            ]
    return doc


def run(doc, times, chunk=0):
    start = time.time()
    out = subprocess.run(
        [BIN, "run", str(chunk), ",".join(map(str, times))], input=json.dumps(doc), capture_output=True, text=True
    )
    assert out.returncode == 0, out.stderr[-600:]
    return json.loads(out.stdout) | {"wall": time.time() - start}


def ticks(doc, count=20000):
    out = subprocess.run([BIN, "ticks", str(count)], input=json.dumps(doc), capture_output=True, text=True)
    assert out.returncode == 0, out.stderr[-600:]
    return float(out.stdout) / 1000


def four_bar(crank_deg):
    """The lid's angle by plane geometry alone, for the crank at `crank_deg`."""
    a = math.radians(-30 + crank_deg)
    cx, cz = 30 + 30 * math.cos(a), 25 + 30 * math.sin(a)
    reach, start = math.hypot(35, 4), math.atan2(-4, 35)
    lo, hi = 0.0, math.radians(75)

    def far(q):
        return math.hypot(reach * math.cos(start + q) - cx, 60 + reach * math.sin(start + q) - cz) - 50.56

    for _ in range(80):
        mid = (lo + hi) / 2
        lo, hi = (mid, hi) if far(mid) < 0 else (lo, mid)
    return math.degrees(lo)


def measure(engine, tick=500, steps=2):
    def make(build, **more):
        return net(build, engine, tick, steps, **more)

    out = {}
    arm = run(make("arm"), [490, 2500])["rows"]
    out["arm lifted to, deg"] = math.degrees(arm[1]["arm"]["joint"][0])
    heavy = copy.deepcopy(make("arm"))
    for body in heavy["motion"]["bodies"]:
        if body["name"] == "load":
            body["mass"] *= 2
            body["inertia"] = [[2 * v for v in row] for row in body["inertia"]]
    late = run(heavy, [4000])["rows"][0]
    out["twice the load, arm at, deg"] = math.degrees(late["arm"]["joint"][0])
    lid = run(make("lid"), [490, 900, 2500])["rows"]
    gaps = [math.degrees(r["lid"]["joint"][0]) - four_bar(math.degrees(r["crank"]["joint"][0])) for r in lid]
    out["lid open, deg"] = math.degrees(lid[2]["lid"]["joint"][0])
    out["lid off plane geometry, worst deg"] = max(gaps, key=abs)
    doc = make("cart")
    mass = sum(b["mass"] for b in doc["motion"]["bodies"])
    flat = copy.deepcopy(doc)
    flat["motion"]["ground"] = flat["motion"]["ground"][:1]
    rows = run(flat, [2800, 2810])["rows"] + run(doc, [2800, 2810])["rows"]
    K, F, N, r = 0.007723, 0.0001699, 20, 0.025
    for name, (a, b), slope in (("floor", rows[:2], 0), ("ramp", rows[2:], 10)):
        step = [q - p for p, q in zip(a["chassis"]["at"], b["chassis"]["at"], strict=False)]
        speed = math.hypot(*step) / 0.01
        turning = b["rear"]["joint"][1]
        out[f"cart on the {name}, m/s"] = speed
        out[f"  {name}, wheels faster than the ground by, %"] = 100 * (turning * r / speed - 1)
        load = mass * G * math.sin(math.radians(slope)) * r + 2 * 0.0005
        out[f"  {name}, current off the formula, %"] = 100 * (b["#motor.i"] / ((load / N + F) / K) - 1)
        out[f"  on the {name}, mA"] = 1000 * b["#motor.i"]
    return out


def cost(build, engine, tick=500, steps=2):
    times = [3000]
    still = min(run(net(build, None), times)["wall"] for _ in range(3))
    whole = min(run(net(build, engine, tick, steps), times)["wall"] for _ in range(3))
    return still, whole, ticks(net(build, engine, tick, steps))


if __name__ == "__main__":
    engines = [("own", 500, 2), ("rapier", 500, 2), ("own", 1000, 2), ("own", 100, 1), ("rapier", 100, 1)]
    with ThreadPoolExecutor(5) as pool:
        tables = list(pool.map(lambda e: measure(*e), engines))
        same = list(
            pool.map(
                lambda job: (
                    job,
                    run(net(job[1], job[0]), [700, 1500])["hash"]
                    == run(net(job[1], job[0]), [700, 1500], chunk=1370)["hash"],
                ),
                [(e, b) for e in ("own", "rapier") for b in ("arm", "lid", "cart")],
            )
        )
    print(f"{'':46}" + "".join(f"{e + ' ' + str(t) + 'us/' + str(s):>16}" for e, t, s in engines))
    for key in tables[0]:
        print(f"{key:46}" + "".join(f"{t[key]:16.3f}" for t in tables))
    print("one call and calls of 1.37 ms agree to the bit:", {f"{e} {b}": ok for (e, b), ok in same})
    for build in ("arm", "lid", "cart"):
        for engine in ("own", "rapier"):
            still, whole, tick = cost(build, engine)
            print(
                f"{build:5} {engine:7} 3 s of circuit alone {still:.2f} s, with pieces {whole:.2f} s"
                f", a tick {tick:6.2f} us = {tick * 2000 / 1e6 * 100:5.2f}% of real time"
            )
