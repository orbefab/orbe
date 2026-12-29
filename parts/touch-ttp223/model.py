# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue 24 x 24 mm TTP223B touch board with the rings, "Touch Sensor v1.0".

Part frame: the board lies flat, its printed side up and its underside on z = 0, centred on the
origin, with the header toward +X. Seen with the pins up, SIG is on the left, VCC in the middle and
GND on the right, so lead 1 (SIG) is at +Y, lead 2 (VCC) in the middle and lead 3 (GND) at -Y, each
anchored at its pin's tip.

The size is the one in AZ-Delivery's datasheet. The holes, the rings, the print and the parts'
places are read off the photo on its first page (`# verify`). The chip, the LED, its resistor and
C1 are their own models. R1 is only drawn here, since no source gives its value.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, mark, paint
from cad.color import Finish, plastic, srgb
from cad.geom import box, cyl_z

SIDE, TOP = 24.0, 1.6
HOLE_AT, HOLE_R = 10.0, 1.5  # verify
PAD_X = -5.2  # the rings' centre  # verify
RINGS = (6.45, 5.95, 5.35, 4.6, 3.4, 2.05, 0.6)  # verify
HEADER_X, TIP_X = 8.8, 17.0  # verify
R1_AT = (8.0, 7.3)  # verify
FRAMES = ((8.0, 7.3, 1), (5.2, 9.7, 0), (5.0, 7.2, 0), (2.9, -8.3, 1))  # x, y, along Y  # verify
NAMES = (("SIG", 3.1), ("VCC", 0.1), ("GND", -2.9))  # verify
CODES = (("R1", 9.8, 7.2), ("D", 7.4, 9.7), ("R2", 4.4, 5.2), ("U1", 6.4, -10.6), ("C1", 1.4, -8.3), ("J1", 8.6, -5.3))

_PCB = plastic("#1C4FA8", roughness=0.4)
_COPPER = plastic("#143F8C", roughness=0.35)  # copper under the blue paint
_WHITE = plastic("#F0EFEC")
_BLACK = plastic("#1A1A1A")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)


def _board():
    solid = box(0, 0, TOP / 2.0, SIDE, SIDE, TOP)
    for sx in (-1, 1):
        for sy in (-1, 1):
            solid -= cyl_z(sx * HOLE_AT, sy * HOLE_AT, -0.2, TOP + 0.2, HOLE_R)
    ring = board.ring(0.0, -7.1, TOP + 0.02, 0.3, 0.6)
    return [paint(solid, "pcb", _PCB), paint(bd.Compound(ring), "via", _SOLDER)]


def _copper():
    faces = []
    for run in (
        ((8.8, 2.54), (6.8, 4.4), (4.2, 4.4), (4.2, -4.4), (5.0, -6.7)),
        ((8.8, -2.54), (7.0, -4.2), (7.0, -5.6)),
        ((3.6, -8.6), (0.0, -7.1), (-1.6, -4.6)),
        ((9.0, -7.7), (10.2, -7.0), (10.2, -4.0)),
    ):
        faces += mark.track(run, TOP, 0.4)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _print():
    ink = TOP + 0.03
    faces = []
    for r in RINGS:
        faces += board.ring(PAD_X, 0, ink, r - 0.13, r + 0.13, 32 if r > 1.0 else 12)
    for name, y in NAMES:
        faces += mark.lines(5.9, y, ink, name, 1.15, -90, fit=2.1)
    for name, x, y in CODES:
        faces += mark.lines(x, y, ink, name, 0.95, -90)
    faces += mark.lines(2.6, 3.7, ink, "Touch Sensor", 1.75, -90)
    faces += mark.lines(0.4, 9.2, ink, "v1.0", 1.2, -90)
    for x, y, turned in FRAMES:
        a, b = (0.75, 1.45) if turned else (1.45, 0.75)
        faces += mark.track([(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], ink, 0.14)
    return paint(bd.Compound(faces), "print", _WHITE)


def _header():
    return header.angled(3, HEADER_X, TIP_X, TOP)


def touch_ttp223_anchors():
    return _header()[1]


def touch_ttp223_shape():
    children = [*_board(), _copper(), _print(), *_header()[0]]
    x, y = R1_AT
    ends = [box(x, y + s * 0.65, TOP + 0.24, 0.8, 0.32, 0.48) for s in (-1, 1)]
    children.append(paint(box(x, y, TOP + 0.23, 0.8, 1.0, 0.45), "r1", _BLACK))
    children.append(paint(bd.Compound(ends), "r1-ends", _SOLDER))
    return bd.Compound(children=children, label="touch_ttp223")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(touch_ttp223_shape(), "touch-ttp223", touch_ttp223_anchors(), Path(sys.argv[1]))
