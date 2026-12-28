# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The YL-69 soil fork: two tinned prongs on a black head with a 2-pin header.

Part frame: the fork lies flat, its printed side up and its underside on z = 0, centred on the
origin with the prongs toward -X and the header on +X. It is 60 x 20 mm, as sellers state. The
prongs, the pads along them, the two holes and the header follow the photo on the Components101
page (`# verify`). Lead 1 (SIG) is the header pin at +Y and lead 2 (LOW) the one at -Y, each
anchored at its tip. Lead 3 (FEED) has no pin on the real fork: its anchor is a point
inside the head, and the board's 10 kohm resistor feeds it.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import Finish, plastic, srgb, tin
from cad.geom import box, cyl_z, fuse

LONG, WIDE, THICK = 60.0, 20.0, 1.6
HEAD = 15.0  # verify
PRONG = 7.0  # wide  # verify
POINT = 5.5  # verify
LINE = 1.6  # the tinned strip along a prong  # verify
PADS = 7
HOLES = ((25.5, 7.6), (25.5, -7.6))  # verify
FEED = (17.0, 0.0, 1.0)  # inside the head, out of sight
PITCH = 2.54
PIN_W = 0.64
PIN_Z = THICK + PITCH / 2.0
HOUSING_X = LONG / 2.0 - 1.6
TIP_X = LONG / 2.0 + 6.5

_BOARD = plastic("#9A9E4E")  # bare glass fibre
_MASK = plastic("#17181A", roughness=0.4)
_SOLDER = srgb("#C6C9CC", finish=Finish.METAL, roughness=0.45)
_HOUSING = plastic("#D9A62A")
_TIN = tin()


def _y(lead):
    return PITCH / 2.0 if lead == 1 else -PITCH / 2.0


def _prong(side):
    x0, x1 = -LONG / 2.0, LONG / 2.0 - HEAD + 0.5
    y = side * (WIDE - PRONG) / 2.0
    half = PRONG / 2.0
    points = [(x0, y), (x0 + POINT, y + half), (x1, y + half), (x1, y - half), (x0 + POINT, y - half)]
    face = bd.Face(bd.Wire.make_polygon([bd.Vector(px, py, 0) for px, py in points], close=True))
    return bd.extrude(face, amount=THICK, dir=(0, 0, 1))


def _strips():
    solids = []
    x0, x1 = -LONG / 2.0 + 4.0, LONG / 2.0 - HEAD
    for side in (-1, 1):
        y = side * (WIDE - PRONG) / 2.0
        solids.append(box((x0 + x1) / 2.0, y, THICK + 0.03, x1 - x0, LINE, 0.06))
        for k in range(PADS):
            x = x0 + 1.2 + k * (x1 - x0 - 3.0) / (PADS - 1)
            solids.append(box(x, y, THICK + 0.04, 1.3, 4.6, 0.08))
    return paint(fuse(solids), "strips", _SOLDER)


def _head():
    x = LONG / 2.0 - HEAD / 2.0
    head = box(x, 0, THICK / 2.0, HEAD, WIDE, THICK + 0.02)
    for hx, hy in HOLES:
        head -= cyl_z(hx, hy, -0.2, THICK + 0.2, 1.1)
    return paint(head, "head", _MASK)


def soil_moisture_resistive_probe_anchors():
    pins = [glb.Anchor(lead, f"pin-{lead}", (TIP_X, _y(lead), PIN_Z), axis=(1.0, 0.0, 0.0)) for lead in (1, 2)]
    return [*pins, glb.Anchor(3, "feed", FEED, axis=(0.0, 0.0, 1.0), kind="pad")]


def soil_moisture_resistive_probe_shape():
    children = [paint(fuse([_prong(1), _prong(-1)]), "prongs", _BOARD), _strips(), _head()]
    children.append(paint(box(FEED[0], FEED[1], FEED[2] - 0.1, 0.4, 0.4, 0.2), "feed", _TIN))
    children.append(paint(box(HOUSING_X, 0, PIN_Z, PITCH, 2 * PITCH, PITCH), "housing", _HOUSING))
    for lead in (1, 2):
        run = box((HOUSING_X + TIP_X) / 2.0, _y(lead), PIN_Z, TIP_X - HOUSING_X, PIN_W, PIN_W)
        children.append(paint(run, f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label="soil_moisture_resistive_probe")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        soil_moisture_resistive_probe_shape(),
        "soil-moisture-resistive-probe",
        soil_moisture_resistive_probe_anchors(),
        Path(sys.argv[1]),
    )
