# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue 32 x 14 mm FC-51 obstacle board, printed MH-B.

Part frame: the board lies flat, its parts up and its underside on z = 0, centred on the origin,
with the header toward +X and the eyes past its end at -X. VCC is at +Y, GND in the middle and OUT
at -Y, leads 1 to 3, each anchored at its pin's tip.

The size is SunFounder's. The holes, the print and the parts' places are read off SunFounder's
photo of the MH-B board (`# verify`). The eyes, the chip, the trimmer, the LEDs, the resistors and
the capacitors are their own models.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, header, mark, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, TOP = 32.0, 14.0, 1.6
HOLE = (8.6, 0.3, 1.5)  # x, y, radius  # verify
HEADER_X, TIP_X, HEADER_Y = 14.5, 22.2, 1.5  # verify
PADS_X, PADS = -13.5, (-4.17, -1.63, 2.33, 4.87)  # the eyes' pads  # verify
EYES = ((-2.9, 5.2), (3.6, 5.2))  # the frames round them: middle y, tall  # verify
NAMES = (("VCC", 3.75), ("GND", 0.7), ("OUT", -2.4))  # verify
# Frames round the small parts: x, y, half long, half wide.
FRAMES = (
    (-7.2, 5.4, 1.4, 0.75),
    (-7.2, 2.95, 1.4, 0.75),
    (-7.2, 0.4, 1.4, 0.75),
    (-7.2, -2.2, 1.4, 0.75),
    (-7.2, -4.8, 1.4, 0.75),
    (4.7, 3.5, 0.75, 1.4),
    (4.9, -2.75, 0.75, 1.4),
)  # verify
LEDS = ((8.6, 4.0, 1), (8.6, -3.5, -1))  # x, y, which side its plus is on  # verify

_PCB = plastic("#1857A4", roughness=0.4)
_COPPER = plastic("#114585", roughness=0.35)  # copper under the blue paint
_WHITE = plastic("#F0EFEC")


def _board():
    x, y, r = HOLE
    solid = box(0, 0, TOP / 2.0, LONG, WIDE, TOP) - cyl_z(x, y, -0.2, TOP + 0.2, r)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((-12.4, 4.87), (-9.6, 5.4), (-8.3, 5.4)),
        ((-12.4, 2.33), (-10.6, 2.6), (-9.8, 1.4), (-8.3, 0.4)),
        ((-12.4, -1.63), (-10.4, -1.9), (-8.8, -4.8), (-8.3, -4.8)),
        ((-6.1, 2.95), (-4.4, 0.6), (-3.2, -1.2)),
        ((3.0, -5.1), (6.4, -5.6), (11.0, -5.6), (13.0, -2.4)),
        ((13.2, 1.5), (11.4, 0.4), (10.6, 0.4)),
        ((5.7, 3.5), (6.8, 4.0)),
        ((5.9, -2.75), (6.9, -3.5)),
    ):
        faces += mark.track(run, TOP, 0.4)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _pads():
    faces = []
    for y in PADS:
        faces += header.solder(PADS_X, y, TOP)
    return paint(bd.Compound(faces), "pads", SOLDER)


def _print():
    ink = TOP + 0.03
    faces = []
    for name, y in NAMES:
        faces += mark.lines(12.0, y, ink, name, 1.2, 90, fit=2.3)
    faces += mark.lines(13.4, 6.2, ink, "MH-B", 1.05)
    for y, tall in EYES:
        x0, x1, half = PADS_X - 1.35, PADS_X + 1.35, tall / 2.0
        faces += mark.track([(x0, y - half), (x1, y - half), (x1, y + half), (x0, y + half), (x0, y - half)], ink, 0.18)
        faces += mark.track([(x0, y), (x1, y)], ink, 0.18)
    for x, y, a, b in FRAMES:
        faces += mark.track([(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], ink, 0.14)
    for x, y, side in LEDS:
        a, b = 1.75, 0.95
        faces += mark.track([(x - 0.5, y + b), (x - a, y + b), (x - a, y - b), (x - 0.5, y - b)], ink, 0.16)
        faces += mark.track([(x + 0.5, y + b), (x + a, y + b), (x + a, y - b), (x + 0.5, y - b)], ink, 0.16)
        faces += mark.lines(x + 2.0, y + side * 2.2, ink, "+", 0.9)
    return paint(bd.Compound(faces), "print", _WHITE)


def _header():
    return header.angled(3, HEADER_X, TIP_X, TOP, y=HEADER_Y)


def ir_obstacle_fc51_anchors():
    return _header()[1]


def ir_obstacle_fc51_shape():
    children = [_board(), _copper(), _pads(), _print(), *_header()[0]]
    return bd.Compound(children=children, label="ir_obstacle_fc51")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ir_obstacle_fc51_shape(), "ir-obstacle-fc51", ir_obstacle_fc51_anchors(), Path(sys.argv[1]))
