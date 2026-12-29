# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The red water level sensor marked HW-038: 62 x 20 mm, a comb of ten traces and a 3-pin header.

Part frame: the board lies flat, its parts up and its underside on z = 0, centred on the origin
with the traces toward -X. The right-angle header is on +X. Seen with the pins up, S is on the
left, + in the middle and - on the right, so lead 1 (S) is at +Y, lead 2 (VCC, printed +) in the
middle and lead 3 (GND, printed -) at -Y, each anchored at its pin's tip.

The outline, the holes, the print and the parts' places are read off Circuit Digest's photos of
the board (`# verify`). The size is the one sellers state. The traces, the transistor, the LED and
the three resistors are their own models.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, mark, paint
from cad.color import Finish, plastic, srgb
from cad.geom import cyl_z

LONG, WIDE, TOP = 62.0, 20.0, 1.6
HOLES = ((28.1, 7.2), (28.1, -7.2))  # verify
HOLE_R = 1.75  # verify
# The narrow neck between the header and the traces: x, half width.  # verify
NECK = ((25.2, 10.0), (22.8, 7.1), (16.8, 7.1), (13.0, 10.0))
HEADER_X, TIP_X = 29.7, 37.5  # verify
VIAS = ((22.3, 3.5), (20.6, -0.6), (16.1, 5.7), (15.9, 0.2))  # verify
NAMES = (("S", 2.54), ("+", 0.0), ("-", -2.54))
NAME_X, CELL = 25.6, (2.2, 2.54)  # verify

_PCB = plastic("#C9231F", roughness=0.4)
_COPPER = plastic("#A81713", roughness=0.35)  # copper under the red paint
_WHITE = plastic("#F0EFEC")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)


def _board():
    x0, x1, y = -LONG / 2.0, LONG / 2.0, WIDE / 2.0
    side = [(x1, y), *NECK, (x0, y)]
    points = [*side, *((px, -py) for px, py in reversed(side))]
    solid = bd.extrude(board.face(points, 0.0), amount=TOP, dir=(0, 0, 1))
    for hx, hy in HOLES:
        solid -= cyl_z(hx, hy, -0.2, TOP + 0.2, HOLE_R)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((27.7, 2.54), (24.0, 2.54), (22.3, 3.5), (19.4, 3.5)),
        ((24.6, 0.0), (22.0, 0.0), (20.6, -0.6)),
        ((24.6, -2.54), (22.6, -2.54), (21.8, -1.8), (19.5, -1.8)),
        ((17.4, 5.6), (16.1, 5.7), (12.4, 6.6)),
        ((17.4, 1.0), (15.9, 0.2), (12.4, -0.9)),
    ):
        faces += mark.track(run, TOP, 0.4)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _print():
    ink = TOP + 0.02
    faces = []
    for name, y in NAMES:
        faces += mark.lines(NAME_X, y, ink, name, 1.5, -90)
    long, wide = CELL
    x0, x1, y1 = NAME_X - long / 2.0, NAME_X + long / 2.0, 1.5 * wide
    faces += mark.track([(x0, y1), (x1, y1), (x1, -y1), (x0, -y1), (x0, y1)], ink, 0.16)
    for y in (wide / 2.0, -wide / 2.0):
        faces += mark.track([(x0, y), (x1, y)], ink, 0.16)
    faces += mark.lines(23.6, 4.6, ink, "HW-038", 0.95, -90)
    faces += mark.lines(21.1, -4.4, ink, "Power", 1.0, -90)
    return paint(bd.Compound(faces), "print", _WHITE)


def _pads():
    faces = []
    for x, y in VIAS:
        faces += [*board.ring(x, y, TOP + 0.03, 0.3, 0.65)]
    return paint(bd.Compound(faces), "vias", _SOLDER)


def _header():
    return header.angled(3, HEADER_X, TIP_X, TOP, behind=1.9)


def water_level_sensor_anchors():
    return _header()[1]


def water_level_sensor_shape():
    children = [_board(), _copper(), _print(), _pads(), *_header()[0]]
    return bd.Compound(children=children, label="water_level_sensor")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(water_level_sensor_shape(), "water-level-sensor", water_level_sensor_anchors(), Path(sys.argv[1]))
