# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BMP280-3.3 pressure sensor breakout: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 15.0 x 11.5 mm, centred on the origin, 6-pin header along the -Y edge
(pin 1 VCC at -X to pin 6 SDO at +X). The BMP280, resistors, capacitors
and header are their own models.

The top carries no print. The board prints its pin names and its own name
on the underside, so they read from below, where VCC is on the right.
Names, places and the two white squares are from two sellers' photos of
this board:
ampere-electronics.com/product/gy-bmp280-3-3-pressure-module/ and
components101.com/sensors/gy-bmp280-module. Hole centres and the top's
layout are measured on the top view at
startingelectronics.org/pinout/GY-BMP280-pressure-sensor-module/.

domoticx.net/docs/bmp280-information/ listed the module size as 11.5 x
15 mm with 2.54 mm pin pitch. PCB thickness (1.6 mm) and hole and pad
diameters are not dimensioned and follow the photos.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, mark, paint
from cad.color import gold, plastic
from cad.geom import box, cyl_z, fuse
from cad.header import PITCH, PLASTIC, SOLDER, solder

BOARD_W = 15.0  # domoticx.net/docs/bmp280-information/ ("Module size: 11.5mm*15mm")
BOARD_H = 11.5  # domoticx.net/docs/bmp280-information/
PCB_T = 1.6  # standard FR-4; not stated in the module notes
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T
HOLE_D = 3.0  # verify
RING_OD = 3.7  # verify
RING_T = 0.04
HOLES = ((-5.0, 3.25), (5.0, 3.25))  # verify
PINS = ("VCC", "GND", "SCL", "SDA", "CSB", "SDO")  # from -X, seen from the top
HEADER_Y = -4.48  # the header's place in part.jsonc's layout
PAD_D = 1.75  # verify, the plated ring round each header pin

NAME_SIZE = 1.3  # verify, the pin names' capitals
NAME_LONG = 2.85  # verify, the length of one name
NAME_END = -3.05  # verify, the end of each name toward its pin, clear of the header
MARK_SIZE = 1.0  # verify, the board's own name
BOX = 0.75  # verify, each white square beside E/P
BOX_X, BOX_Y = 1.9, 2.45  # verify

_PURPLE = plastic("#5A1E61")
_GOLD = gold()
_WHITE = plastic("#F4F1E8")


def _x(lead):
    return (lead - 1 - (len(PINS) - 1) / 2.0) * PITCH


def _board():
    # The underside stops the print's height short, so the print on it is the lowest thing drawn.
    z0 = BOARD_Z + mark.PRINT_T
    pcb = box(0, 0, (z0 + TOP) / 2.0, BOARD_W, BOARD_H, TOP - z0)
    plated = []
    for x, y in HOLES:
        pcb -= cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0)
        ring = cyl_z(x, y, TOP, TOP + RING_T, RING_OD / 2.0)
        ring -= cyl_z(x, y, TOP - 0.1, TOP + RING_T + 0.1, HOLE_D / 2.0)
        plated.append(ring)
    joints = []
    for lead in range(1, len(PINS) + 1):
        plated.append(cyl_z(_x(lead), HEADER_Y, TOP, TOP + RING_T / 2.0, PAD_D / 2.0))
        joints += solder(_x(lead), HEADER_Y, TOP)
    return [
        paint(pcb, "pcb", _PURPLE),
        paint(fuse(plated), "plating", _GOLD),
        paint(bd.Compound(joints), "solder", SOLDER),
    ]


def _square(x, y):
    half = BOX / 2.0
    corners = [(x - half, y - half), (x + half, y - half), (x + half, y + half), (x - half, y + half)]
    return bd.Face(bd.Wire.make_polygon([bd.Vector(u, v, mark.PRINT_T) for u, v in corners], close=True))


def _print():
    """The white print on the underside. It is laid out as seen from below, x to the right, then
    turned over about Y, which puts it under the board and reading the right way."""
    faces = []
    for lead, name in enumerate(PINS, 1):
        faces += mark.lines(-_x(lead), NAME_END, 0.0, name, NAME_SIZE, rotation=-90.0, fit=NAME_LONG, start=1.0)
    # "GY-BM", "E/P" and "280" stand upside down against the pin names, with GY-BM nearest the pins.
    faces += mark.lines(0.0, 1.05, 0.0, "GY-BM", MARK_SIZE, rotation=180.0, fit=4.4)
    faces += mark.strokes(1.05, BOX_Y, 0.0, "E", MARK_SIZE, rotation=180.0)
    faces += mark.strokes(-1.05, BOX_Y, 0.0, "P", MARK_SIZE, rotation=180.0)
    faces += mark.track([(-0.25, BOX_Y - 0.5), (0.25, BOX_Y + 0.5)], 0.0, 0.15 * MARK_SIZE)
    faces += [_square(-BOX_X, BOX_Y), _square(BOX_X, BOX_Y)]
    faces += mark.lines(0.0, 4.15, 0.0, "280", MARK_SIZE, rotation=180.0, fit=2.65)
    under = bd.Pos(0, 0, BOARD_Z + mark.PRINT_T) * bd.Rot(0, 180, 0)
    return paint(bd.Compound([under * face for face in faces]), "print", _WHITE)


def gy_bmp280_shape():
    return bd.Compound(children=[*_board(), _print()], label="gy_bmp280")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bmp280_shape(), "gy-bmp280", None, Path(sys.argv[1]))
