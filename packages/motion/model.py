# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Trial. The printed pieces of the three builds that move, each beside its part.jsonc.

    uv run --project packages/cad python packages/motion/model.py

An axis is a mount's Z. A piece that turns has its origin on that axis, so its own Z is the axis.
Each piece is one fused solid, because orbe weighs what its mesh encloses.
"""

import json
from pathlib import Path

import build123d as bd

HERE = Path(__file__).parents[2] / "blocks"
LOW = (bd.Align.CENTER, bd.Align.CENTER, bd.Align.MIN)


def box(x0, y0, z0, x1, y1, z1):
    corner = (bd.Align.MIN, bd.Align.MIN, bd.Align.MIN)
    return bd.Pos(x0, y0, z0) * bd.Box(x1 - x0, y1 - y0, z1 - z0, align=corner)


def rod(x, y, z0, z1, radius):
    return bd.Pos(x, y, z0) * bd.Cylinder(radius, z1 - z0, align=LOW)


def bar(length, width, thick, hole=1.5):
    """A flat link from the origin along +X, with a round end and a hole at each end."""
    flat = box(0, -width / 2, 0, length, width / 2, thick)
    flat += rod(0, 0, 0, thick, width / 2) + rod(length, 0, 0, thick, width / 2)
    return flat - rod(0, 0, -1, thick + 1, hole) - rod(length, 0, -1, thick + 1, hole)


def write(build, name, title, shape, weight, mounts, color, wheel=None):
    folder = HERE / f"motion-{build}" / name
    folder.mkdir(parents=True, exist_ok=True)
    shape = bd.Solid(shape.solids()[0].wrapped) if len(shape.solids()) == 1 else shape
    assert len(shape.solids()) == 1, f"{name} is {len(shape.solids())} solids"
    shape.label, shape.color = "body", bd.Color(*color)
    whole = bd.Compound(children=[shape], label=name)
    assert bd.export_gltf(whole, str(folder / f"{name}.glb"), binary=True)
    part = {
        "format": 13,
        "part": name,
        "version": "0.1.0",
        "title": title,
        "license": "MIT OR Apache-2.0",
        "weight": weight,
        "mounts": mounts,
    }
    if wheel:
        part["wheel"] = wheel
    (folder / "part.jsonc").write_text(json.dumps(part, indent=2) + "\n")
    print(f"{name:10} {shape.volume / 1000:7.2f} cm3")


PRINT = {"material": "pla", "fill": 0.5}
STEEL = {"material": "steel"}
UPRIGHT = [90, 0, 0]  # the axis along -Y, +Y up
WHITE, BLUE, ORANGE, GREY, DARK = (
    (0.86, 0.87, 0.89),
    (0.18, 0.44, 0.82),
    (0.95, 0.55, 0.11),
    (0.55, 0.58, 0.62),
    (0.16, 0.17, 0.2),
)

# The arm: a post holds the servo with its shaft level, and a load hangs from the arm's tip.
post = box(-14, 0, 0, 14, 8, 150) + box(-45, -30, 0, 45, 38, 5)
write("arm", "post", "Servo post", post, PRINT, {"servo": {"at": [0, 0, 130], "rotate": UPRIGHT}}, WHITE)
write("arm", "arm", "100 mm arm", bar(100, 12, 4), PRINT, {"tip": {"at": [100, 0, 4]}}, BLUE)
for name, radius, height in (("load-100", 12, 26.6), ("load-200", 15, 34.8)):
    hook = box(-3, -34, 0, 3, 4, 2) - rod(0, 0, -1, 3, 1.5)
    hook += box(-3, -34, 0, 3, -31, 4 + radius)
    can = bd.Pos(0, -33, 4 + radius) * bd.Rot(90, 0, 0) * bd.Cylinder(radius, height, align=LOW)
    write("arm", name, f"{name[5:]} g steel load", hook + can, STEEL, {}, DARK)

# The lid: the servo's crank and a rod lift it. With the hinge they close a loop of four bars.
walls = box(0, 0, 0, 120, 84, 60) - box(3, 3, 3, 117, 81, 61)
walls += box(18, 58, 3, 52, 82, 31)
write(
    "lid",
    "box",
    "Box",
    walls,
    PRINT,
    {"hinge": {"at": [0, 42, 60], "rotate": UPRIGHT}, "servo": {"at": [30, 58, 25], "rotate": UPRIGHT}},
    WHITE,
)
flap = box(0, 0, -42, 120, 3, 42) + box(31, -8, 15, 39, 0, 18)
flap -= rod(35, -4, 14, 19, 1.5)
write("lid", "lid", "Lid", flap, PRINT, {"lug": {"at": [35, -4, 18]}}, BLUE)
write("lid", "crank", "30 mm crank", bar(30, 8, 3), PRINT, {"tip": {"at": [30, 0, 3]}}, ORANGE)
write("lid", "rod", "Rod", bar(50.56, 6, 3), PRINT, {"far": {"at": [50.56, 0, 0]}}, GREY)

# The cart: a plate on two axles, with the motor geared to the rear one.
AXLE = [-90, 0, 0]  # the axis along +Y, so a forward turn drives toward +X
plate = box(-75, -40, 0, 75, 40, 4)
for x in (-55, 55):
    for y in (-37, 37):
        plate += box(x - 6, y - 3, -14, x + 6, y + 3, 0)
for x in (-55, 55):
    plate -= bd.Pos(x, 45, -8) * bd.Rot(90, 0, 0) * bd.Cylinder(2.6, 90, align=LOW)
write(
    "cart",
    "chassis",
    "Cart plate",
    plate,
    PRINT,
    {
        "rear": {"at": [-55, 0, -8], "rotate": AXLE},
        "front": {"at": [55, 0, -8], "rotate": AXLE},
        "board": {"at": [32, 0, 4], "rotate": [0, 0, 90]},
        "motor": {"at": [-38, 0, -26], "rotate": [0, 0, 90]},
        "pack": {"at": [-32, 0, 4], "rotate": [0, 0, 90]},
    },
    WHITE,
)
write(
    "cart",
    "axle",
    "4 mm steel axle",
    rod(0, 0, -52, 52, 2),
    STEEL,
    {"left": {"at": [0, 0, 42]}, "right": {"at": [0, 0, -50]}},
    GREY,
)
wheel = rod(0, 0, 0, 8, 25)
for k in range(5):
    x, y, _ = (bd.Rot(0, 0, 72 * k) * bd.Pos(14, 0, 0)).position
    wheel -= rod(x, y, -1, 9, 5)
write(
    "cart", "wheel", "50 mm wheel", wheel - rod(0, 0, -1, 9, 2), PRINT, {}, DARK, wheel={"radius": 25, "at": [0, 0, 4]}
)
