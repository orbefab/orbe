# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The red 36 x 15 mm Keyes board that carries one sensor beside an LM393, as the KY-026, the
KY-037 and the KY-038 do: the board, its print, its bare pads and its header.

Part frame: the board lies flat, its parts up and its underside on z = 0, centred on the origin.
The header is on +X and the sensor sits in the notch at -X. Seen with the pins up, D0 is on the
left, then +, G and A0, so lead 1 (A0) is at -Y and lead 4 (D0) at +Y. Sizes and places are read
off a photo of the bare side of one such board that holds a magnet switch (`# verify`).
"""

import build123d as bd

from cad import board, header, mark, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, TOP = 36.0, 15.0, 1.6
NOTCH = (4.9, 8.9, 0.2)  # deep, wide, its middle's y  # verify
HOLE = (8.9, 0.1, 1.75, 3.0)  # x, y, radius, the ring's radius  # verify
HEADER_X, TIP_X, HEADER_Y = 15.3, 22.6, 0.4  # verify
SENSOR_X, SENSOR_Y = -11.3, 0.2  # the two pads of the sensor, 2.54 apart  # verify
# Bare pads for the other sensors this board is made for: x, y, long, wide.
SPARE = (
    (-11.5, -3.6, 2.4, 1.4),
    (-11.5, 4.2, 2.4, 1.4),
    (-15.8, -5.9, 2.0, 1.4),
    (-15.8, 6.3, 2.0, 1.4),
    (-9.2, 0.1, 1.6, 1.6),
    (-10.9, -6.2, 1.6, 1.6),
)  # verify
VIAS = ((12.8, -5.0), (3.1, -0.7), (0.5, 0.55), (-5.4, 2.1), (-5.3, 7.0), (-7.0, 0.55))  # verify
# The eight small parts: x, y.
SMALL = ((12.2, -6.3), (6.9, -6.3), (-7.9, -6.3), (-7.6, -3.5), (-7.8, 4.2), (-7.8, 6.5), (6.9, 6.5), (12.2, 6.5))
NAMES = (("A0", 11.8, -3.5), ("G", 12.9, -1.0), ("+", 12.9, 1.7), ("D0", 11.8, 4.3))
CODES = (
    ("R6", 15.4, -6.2, 180),
    ("L2", 9.75, -5.7, 90),
    ("VR1", 6.2, -3.2, 90),
    ("R3", -7.7, -1.5, 180),
    ("R2", -7.8, 2.5, 180),
    ("R1", -10.2, 6.4, 90),
    ("L1", 9.75, 6.3, 90),
    ("R5", 15.4, 6.5, 180),
    ("S", -13.4, -5.8, 90),
    ("G", -13.2, 6.4, 90),
)

_PCB = plastic("#CE2222", roughness=0.4)
_COPPER = plastic("#AE1616", roughness=0.35)  # copper under the red paint
_WHITE = plastic("#F2F0EC")


def pcb():
    """The board with its notch and its hole."""
    deep, wide, mid = NOTCH
    solid = box(0, 0, TOP / 2.0, LONG, WIDE, TOP)
    solid -= box(-LONG / 2.0 + deep / 2.0 - 0.1, mid, TOP / 2.0, deep + 0.2, wide, TOP + 0.4)
    x, y, inner, _ = HOLE
    solid -= cyl_z(x, y, -0.2, TOP + 0.2, inner)
    return paint(solid, "pcb", _PCB)


def pads():
    """The hole's ring, the bare pads and the drill dots, tinned."""
    x, y, inner, outer = HOLE
    faces = [*board.ring(x, y, TOP + 0.02, inner, outer, 16)]
    for px, py, long, wide in SPARE:
        faces.append(board.rect(px, py, TOP + 0.02, long, wide))
    for vx, vy in VIAS:
        faces.append(board.disc(vx, vy, TOP + 0.02, 0.3))
    for side in (-1, 1):
        faces += header.solder(SENSOR_X, SENSOR_Y + side * header.PITCH / 2.0, TOP)
    return paint(bd.Compound(faces), "pads", SOLDER)


def copper():
    faces = []
    for run in (
        ((13.2, -3.4), (10.6, -4.6), (8.4, -4.6), (6.4, -3.0), (4.2, -1.6), (3.1, -0.7)),
        ((13.2, 4.2), (10.0, 4.8), (4.6, 4.8), (3.2, 5.9)),
        ((-2.9, 2.3), (-5.4, 2.1), (-6.4, 4.2)),
        ((-6.4, -3.5), (-5.6, -2.0), (-5.6, 0.6), (-7.0, 0.55)),
        ((-6.4, 6.5), (-5.3, 7.0), (4.0, 7.0), (5.6, 6.5)),
    ):
        faces += mark.track(run, TOP, 0.4)
    return paint(bd.Compound(faces), "copper", _COPPER)


def silk():
    ink = TOP + 0.03
    faces = []
    for word, x, y in NAMES:
        faces += mark.lines(x, y, ink, word, 1.3, 180)
    for word, x, y, turn in CODES:
        faces += mark.lines(x, y, ink, word, 1.0, turn)
    faces += mark.lines(4.7, 3.6, ink, "Keyes", 1.3, 90)
    for x, y in SMALL:
        faces += mark.track([(x - 1.5, y - 0.7), (x + 1.5, y - 0.7)], ink, 0.14)
        faces += mark.track([(x - 1.5, y + 0.7), (x + 1.5, y + 0.7)], ink, 0.14)
    x0, x1, y0, y1 = -5.4, 5.3, -7.1, -0.95
    faces += mark.track([(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)], ink, 0.16)
    return paint(bd.Compound(faces), "print", _WHITE)


def pins():
    """The header: (children, anchors)."""
    return header.angled(4, HEADER_X, TIP_X, TOP, y=HEADER_Y, first=-1)


def shape(label):
    return bd.Compound(children=[pcb(), copper(), pads(), silk(), *pins()[0]], label=label)
