"""Near counts from near-out: each rating's closest held approach to its limit."""
import json, glob, collections, os, math
BAR = 0.01
rows = []
for f in sorted(glob.glob("near-out/*.jsonl")):
    run = os.path.basename(f)[:-6]
    for line in open(f):
        d = json.loads(line)
        kind = d["key"].split(" ")[0]
        if not d["held"]:
            continue
        scale, margin, supply = d["scale"], d["margin"], d["supply"]
        # A limit near 0 V, such as a pin's floor a rail margin under ground, takes the share of
        # the part's supply.
        zero = kind == "window-low" or abs(scale) < 0.6
        if zero and supply is not None and supply == supply and supply > 0:
            share, by = margin / supply, "supply"
        else:
            share, by = margin / abs(scale), "limit"
        rows.append({"run": run, "kind": kind, "key": d["key"], "share": share, "by": by, "margin": margin, "scale": scale, "supply": supply})
print(len(rows), "held ratings in", len({r['run'] for r in rows}), "runs")
th = [("1%", .01), ("2%", .02), ("5%", .05), ("10% (10x bar)", .10), ("100% (100x bar)", 1.0)]
for name, sel in (("all", lambda r: True), ("Blocks", lambda r: not r["run"].startswith("pack-")), ("pack", lambda r: r["run"].startswith("pack-"))):
    sub = [r for r in rows if sel(r)]
    print(name, len(sub), {n: sum(0 <= r["share"] < t for r in sub) for n, t in th}, "past:", sum(r["share"] < 0 for r in sub))
by = collections.Counter((r["kind"], r["by"]) for r in rows); print(by)
print("within 10%:")
for r in sorted([r for r in rows if r["share"] < 0.10], key=lambda r: r["share"]):
    print(f"  {r['share']:+.4f} of {r['by']:6s} {r['run']:28s} {r['key']} margin {r['margin']:.4g} scale {r['scale']:.4g}")
json.dump(rows, open("near-counts.json", "w"), indent=1)
