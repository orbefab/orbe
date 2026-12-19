"""Distance of each ADC Block's read net from the nearest ATmega328P code edge, on the base run.

code = floor(V * 1024 / AVCC). The distance is to the nearer edge of that code, in volts and
in LSB, at every row after 100 ms (the sketch is running by then)."""
import json, sys, math
from array import array
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
ADC = {
    "nano-9v-regulator": ["#net.nano__A0"],
    "nano-aa-pack": ["#net.nano__A0"],
    "nano-joystick": ["#net.nano__A0", "#net.nano__A1"],
    "nano-thermistor": ["#net.nano__A0"],
    "nano-tmp36": ["#net.nano__A0"],
}
def load(run):
    index = json.loads((run / "traces/index.json").read_text())
    rows = index["rows"]; cols = index["analog"]["columns"]
    data = array("d"); data.frombytes((run / "traces/analog.f64").read_bytes())
    times = array("Q"); times.frombytes((run / "traces/time.u64").read_bytes())
    return list(times), {c["ref"]: data[j * rows:(j + 1) * rows] for j, c in enumerate(cols)}
tree = Path(sys.argv[1])
for b, nets in ADC.items():
    t, cols = load(tree / "blocks" / b)
    avcc = cols.get("#net.nano__5V")
    for n in nets:
        v = cols[n]
        best = (math.inf, None)
        values = set()
        for i, ti in enumerate(t):
            if ti < 100_000_000_000:
                continue
            ref = avcc[i]
            x = v[i] * 1024 / ref
            code = math.floor(x)
            d = min(x - code, code + 1 - x)
            values.add(code)
            best = min(best, (d, ti, v[i], ref, code))
        d, ti, vi, ref, code = best
        print(f"{b:20s} {n:15s} codes {sorted(values)[:4]}{'...' if len(values) > 4 else ''} nearest edge {d:.4f} LSB = {d * ref / 1024 * 1e3:.3f} mV, at {ti / 1e9:.0f} ms, {vi:.5f} V of AVCC {ref:.4f} V")
