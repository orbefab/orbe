# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BMP280-3.3 pressure sensor breakout: the board, its print, copper and solder.

Part frame: the header plastic's underside is z = 0, so the board's underside is at
z = PLASTIC and its top at PLASTIC + PCB_T. The outline is 15.0 x 11.5 mm, centred on
the origin, 6-pin header along the -Y edge (pin 1 VCC at -X to pin 6 SDO at +X), chips
on top. The BMP280, resistors, capacitors and header are their own models, and the
board draws what lies under them and the resistors' "103".

The pin names are printed on the underside only, with "GY-BM E/P 280" between the
mounting holes. Seen from below with the header still at the bottom, VCC is at the right.

The domoticx.net notes list the module size as 11.5 x 15 mm with 2.54 mm pin pitch.
No maker's file is published, so hole, via, print and copper places are read off two
sellers' photos of this board, within about 0.3 mm:
ampere-electronics.com/product/gy-bmp280-3-3-pressure-module/ (both sides) and
docs.sunfounder.com/projects/umsk/en/latest/01_components_basic/20-component_bmp280.html
(top). The latter's batch prints R1, C1 and so on on top, which the former's does not,
so they are left out.
"""

import math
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

# The two mounting holes by the +Y corners, and the six header holes.
HOLES = ((-5.14, 3.1), (5.14, 3.1))  # verify
HOLE_D = 2.9  # verify
RING_OD = 3.8  # verify
PIN_Y = -4.48  # part.jsonc places the header here
PINS = tuple(((k - 2.5) * PITCH, PIN_Y) for k in range(6))
PIN_HOLE_D = 1.0  # verify
PIN_PAD_D = 1.8  # verify
PAD_T = 0.03

# Heights of what lies flat on a face, each over the one before.
BARE_Z = 0.008
COPPER_Z = 0.016
DRILL_Z = 0.024

# Drill dots, the same from both sides.
VIAS = (
    (-2.1, 4.5),
    (2.05, 4.45),
    (-1.95, 3.05),
    (1.7, 3.1),
    (-6.45, 0.55),
    (-3.85, 0.5),
    (-1.35, 0.0),
    (-0.32, 0.0),
    (1.7, 0.55),
    (3.8, 0.45),
    (6.45, 0.5),
    (-5.1, -3.05),
    (5.1, -3.2),
)  # verify

# Copper routes on top, (x, y).
TOP_ROUTES = (
    ((-6.79, -3.9), (-6.79, -1.78), (-5.88, -0.93), (-4.17, -0.93)),
    ((-6.16, -3.75), (-6.16, -2.33), (-5.51, -1.55), (-4.31, -1.55)),
    ((-3.75, -0.69), (-3.15, -0.11), (-3.15, 1.37), (-2.45, 1.97), (-1.34, 1.97)),
    ((-3.47, -0.9), (-2.55, -2.29), (-2.04, -2.52), (3.29, -2.52)),
    ((0.88, 3.27), (0.88, 4.15)),
    ((0.19, 3.27), (0.19, 3.55), (-0.46, 4.06), (-0.69, 4.29)),
    ((1.16, 2.76), (1.99, 2.76), (2.62, 1.97), (2.62, 0.03), (3.19, -0.57), (3.47, -0.76)),
    ((0.19, 0.54), (0.19, 0.31), (0.69, -0.2), (1.34, -0.2), (1.67, -0.65)),
    ((0.88, 0.54), (1.2, 0.26), (1.99, 0.19), (2.82, -0.85), (3.47, -0.85)),
    ((-0.46, 0.54), (-0.32, 0.0)),
    ((-1.16, 0.54), (-1.35, 0.0)),
    ((3.25, -3.91), (2.69, -3.35), (2.69, -1.87), (1.99, -1.13), (1.69, -0.76)),
    ((6.36, -3.65), (6.36, -1.87)),
    ((5.79, -4.05), (5.79, -2.8), (5.32, -2.33), (3.84, -2.33)),
)  # verify
# The part of the top with no copper pour, between the sensor and the header.
TOP_BARE = (
    (-4.4, -3.0),
    (4.1, -3.0),
    (4.1, -0.9),
    (2.3, 0.2),
    (2.2, 1.3),
    (1.4, 1.9),
    (-2.3, 1.9),
    (-3.0, 1.3),
    (-3.0, -0.4),
    (-4.4, -1.8),
)  # verify

# The underside, as (u, v) seen from below with the header at the bottom, so u is -x.
UNDER_ROUTES = (
    ((-1.1, -3.7), (0.32, -2.38), (0.32, 0.0)),
    ((1.42, -3.65), (1.35, 0.0)),
    ((-1.7, 3.05), (1.95, 3.05)),
)  # verify
NAMES = ("SDO", "CSB", "SDA", "SCL", "GND", "VCC")  # from u = -6.35 to 6.35
NAME_V = -1.8  # verify
NAME_SIZE = 1.0  # verify

# Where part.jsonc places the chips, for the solder under them and the resistors' print.
SENSOR = (-0.1, 1.95)
CAP_TOP = (-0.2, 4.55)
CAP_LEFT = (-3.8, -1.75)
RESISTORS = ((-2.0, -90.0), (-0.2, -90.0), (1.7, 90.0), (3.5, -90.0))  # x, how its code reads
RESISTOR_Y = -1.75
RESISTOR_TOP = 0.45  # resistor-0603's height

_POUR = plastic("#6F1F6C")  # mask over copper
_BARE = plastic("#41154F")  # mask over bare board
_WHITE = plastic("#ECECEC")
_DRILL = plastic("#1E0A28")
_GOLD = gold()


def _face(points, z):
    """A flat face facing +Z. `points` go counter-clockwise."""
    return bd.Face(bd.Wire.make_polygon([bd.Vector(x, y, z) for x, y in points], close=True))


def _disc(x, y, z, radius, sides=16):
    turns = [2.0 * math.pi * k / sides for k in range(sides)]
    return _face([(x + radius * math.cos(t), y + radius * math.sin(t)) for t in turns], z)


def _ring(x, y, z, outer, inner):
    """A flat ring facing +Z, so that a gap in the pour leaves its hole open."""
    turns = [2.0 * math.pi * k / 24 for k in range(24)]
    rims = [
        bd.Wire.make_polygon([bd.Vector(x + r * math.cos(t), y + r * math.sin(t), z) for t in turns], close=True)
        for r in (outer, inner)
    ]
    return bd.Face(rims[0], [rims[1]])


def _route(points, z, wide):
    """`mark.track` lies `mark.PRINT_T` above what it is given."""
    return mark.track(points, z - mark.PRINT_T, wide)


def _under(faces):
    """Faces drawn facing +Z at (u, v, height), turned to lie that far under the board."""
    turn = bd.Pos(0, 0, BOARD_Z) * bd.Rot(0, 180, 0)
    return [turn * face for face in faces]


def _copper(routes):
    """(bare, copper): each route's line, and the gap round it in the pour."""
    bare, copper = [], []
    for route in routes:
        bare += _route(route, BARE_Z, 0.65)
        copper += _route(route, COPPER_Z, 0.3)
    return bare, copper


def _flat():
    """Everything flat on the two faces: the gaps in the pour, the copper, the dots, the print."""
    bare, copper = _copper(TOP_ROUTES)
    bare.append(_face(TOP_BARE, BARE_Z))
    drills = []
    for x, y in HOLES:
        bare.append(_ring(x, y, BARE_Z, 2.15, RING_OD / 2.0))
    for x, y in PINS:
        bare.append(_ring(x, y, BARE_Z, 1.15, PIN_PAD_D / 2.0))
    for x, y in VIAS:
        bare.append(_disc(x, y, BARE_Z, 0.42, 10))
        copper.append(_disc(x, y, COPPER_Z, 0.28, 10))
        drills.append(_disc(x, y, DRILL_Z, 0.15, 8))
    bare = [bd.Pos(0, 0, TOP) * f for f in bare]
    copper = [bd.Pos(0, 0, TOP) * f for f in copper]
    drills = [bd.Pos(0, 0, TOP) * f for f in drills]

    under_bare, under_copper = _copper(UNDER_ROUTES)
    under_drills = []
    for x, y in HOLES:
        under_bare.append(_ring(-x, y, BARE_Z, 2.15, RING_OD / 2.0))
    for x, y in PINS:
        under_bare.append(_ring(-x, y, BARE_Z, 1.15, PIN_PAD_D / 2.0))
    for x, y in VIAS:
        under_bare.append(_disc(-x, y, BARE_Z, 0.42, 10))
        under_copper.append(_disc(-x, y, COPPER_Z, 0.28, 10))
        under_drills.append(_disc(-x, y, DRILL_Z, 0.15, 8))
    bare += _under(under_bare)
    copper += _under(under_copper)
    drills += _under(under_drills)

    return [
        paint(bd.Compound(bare), "bare", _BARE),
        paint(bd.Compound(copper), "copper", _POUR),
        paint(bd.Compound(drills), "drills", _DRILL),
        paint(bd.Compound(_print()), "print", _WHITE),
    ]


def _print():
    # The underside: a name by each pin, reading toward it, and the board's own name.
    under = []
    for k, name in enumerate(NAMES):
        under += mark.lines((k - 2.5) * PITCH, NAME_V, COPPER_Z, name, NAME_SIZE, -90.0, fit=2.7)
    for word, u, v in (("GY-BM", 0.0, 1.0), ("E", 0.62, 2.2), ("P", -0.62, 2.2), ("280", 0.0, 3.7)):
        under += mark.strokes(u, v, COPPER_Z, word, 0.9, 180.0)
    under += _route(((-0.17, 1.8), (0.17, 2.6)), COPPER_Z + mark.PRINT_T, 0.135)  # the "/"
    for u in (-1.55, 1.55):  # the printed boxes on both sides of E/P
        under.append(_face(((u - 0.35, 1.85), (u + 0.35, 1.85), (u + 0.35, 2.55), (u - 0.35, 2.55)), COPPER_Z + 0.02))
    faces = _under(under)
    # The top: the value on each resistor, which is a model of its own below this print.
    for x, turn in RESISTORS:
        faces += mark.strokes(x, RESISTOR_Y, TOP + RESISTOR_TOP, "103", 0.42, turn, fit=0.88)
    return faces


def _solder():
    """The joints on the header pins, and the tin that shows round each chip."""
    faces = []
    for x, y in PINS:
        faces += solder(x, y, TOP)
    tin = []

    def pad(x, y, long, wide):
        tin.append(box(x, y, TOP + 0.03, long, wide, 0.06))

    for x, _ in RESISTORS:
        for side in (-1.0, 1.0):
            pad(x, RESISTOR_Y + side * 0.9, 0.9, 0.45)
    for side in (-1.0, 1.0):
        pad(CAP_LEFT[0], CAP_LEFT[1] + side * 0.9, 0.9, 0.45)
        pad(CAP_TOP[0] + side * 0.9, CAP_TOP[1], 0.45, 0.9)
        for k in range(4):
            pad(SENSOR[0] + (k - 1.5) * 0.65, SENSOR[1] + side * 1.15, 0.3, 0.4)
    return paint(bd.Compound(faces + tin), "solder", SOLDER)


def _board():
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    pads = []
    for centres, pad_d, hole_d in ((HOLES, RING_OD, HOLE_D), (PINS, PIN_PAD_D, PIN_HOLE_D)):
        for x, y in centres:
            pcb -= cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, pad_d / 2.0)
            # One gold sleeve through the board is the ring on both faces and the hole's lining.
            sleeve = cyl_z(x, y, BOARD_Z - PAD_T, TOP + PAD_T, pad_d / 2.0)
            pads.append(sleeve - cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, hole_d / 2.0))
    return [paint(pcb, "pcb", _POUR), paint(fuse(pads), "pads", _GOLD)]


def gy_bmp280_shape():
    return bd.Compound(children=[*_board(), *_flat(), _solder()], label="gy_bmp280")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bmp280_shape(), "gy-bmp280", None, Path(sys.argv[1]))
