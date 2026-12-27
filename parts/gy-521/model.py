# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-521 MPU-6050 module: the board, its print and what is soldered to it
that the circuit does not hold.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 21 x 16 mm, from the ProtoSupplies listing, centred on the origin, with
the 8-pin header along the -Y edge (pin 1 VCC at -X to pin 8 INT at +X) and
two mounting holes by the +Y corners. The MPU-6050, regulator, resistors,
capacitors, LED and header are their own models. This model adds the two
capacitors on REGOUT and CPOUT and the marks printed on the chips.

The names, "ITG/MPU", the two axis arrows, the plain mounting holes and the
places of the parts follow the ProtoSupplies photos of the board, top and
bottom. Its bottom print swaps XCL and XDA. The names here keep the order of
the top print and of the pins. PCB thickness (1.6 mm), hole sizes and every
place measured off a photo are not dimensioned by any source.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, header, ic, mark, paint
from cad.chip import chip
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC

BOARD_W = 21.0  # ProtoSupplies listing, 21 x 16 mm
BOARD_H = 16.0
PCB_T = 1.6  # verify: standard FR-4, not stated
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T

HOLE_D = 3.0  # verify: from the photos
HOLES = ((-7.75, 5.3), (7.75, 5.3))  # verify: from the photos
HEADER_Y = -6.73  # the board's layout places the header here
PIN_HOLE_D = 1.0  # verify
PAD_OD = 1.75  # verify: from the photos

NAMES = ("VCC", "GND", "SCL", "SDA", "XDA", "XCL", "AD0", "INT")
NAME_SIZE = 1.15
NAME_Y = -5.35  # just clear of the header's plastic, on both faces
NAME_FIT = 2.75

# The small vias that show on the top face.  # verify: from the photos
VIAS = (
    (-7.5, -4.6), (-7.5, -4.0), (-8.7, 1.5), (-6.6, 1.5), (-6.2, 2.6), (-5.9, 0.6), (-4.7, 4.3),
    (-5.0, -3.3), (-2.7, 3.6), (-2.7, 4.5), (1.3, 3.8), (2.7, 2.6), (3.1, 4.1), (3.7, 4.1),
    (3.2, -1.2), (3.6, -3.0), (5.2, -3.3), (5.2, 0.4), (7.5, 0.6),
)  # fmt: skip
# The tracks that leave the header's pads, between the names.  # verify: from the photos
TRACES = (
    ((-3.81, HEADER_Y), (-5.1, -5.2), (-5.1, -2.4)),
    ((-1.27, HEADER_Y), (-2.6, -5.1), (-2.6, -1.7), (-2.0, -0.7)),
    ((1.27, HEADER_Y), (0.0, -5.1), (0.0, -1.5)),
    ((3.81, HEADER_Y), (2.55, -5.1), (2.55, -2.3), (1.5, -1.4)),
    ((6.35, HEADER_Y), (5.05, -5.1), (5.05, -2.4)),
    ((8.89, HEADER_Y), (7.75, -5.1), (7.75, 2.6), (5.5, 5.0), (2.3, 5.0)),
)
# The capacitors on REGOUT and CPOUT, pins the circuit does not model.
UNWIRED_CAPS = ((3.71, 2.37), (-3.77, 2.37))  # verify: from the photos

_BLUE = plastic("#1F4E9A")
_TRACK = plastic("#2C68B5")
_HOLE = plastic("#0E2547")
_WHITE = plastic("#F1F2EE")
_CERAMIC = plastic("#C4A574")
_TIN = tin()


def _pad(x, y, z):
    """A flat plated ring, as polygons, which cost far fewer triangles than round ones."""
    turns = [2.0 * math.pi * k / 12 for k in range(12)]
    outer, inner = (
        [bd.Vector(x + d / 2.0 * math.cos(t), y + d / 2.0 * math.sin(t), z) for t in turns]
        for d in (PAD_OD, PIN_HOLE_D)
    )
    quads = ([outer[k - 1], outer[k], inner[k], inner[k - 1]] for k in range(12))
    return [bd.Face(bd.Wire.make_polygon(quad, close=True)) for quad in quads]


def _pin_x(lead):
    return (lead - 4.5) * PITCH


def _board():
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    pcb = pcb.cut(*[cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0) for x, y in HOLES])
    # The header's plastic hides the pads underneath, so only the top ones are drawn.
    pads = [f for n in range(1, 9) for f in _pad(_pin_x(n), HEADER_Y, TOP + 0.02)]
    return [paint(pcb, "pcb", _BLUE), paint(bd.Compound(pads), "pads", _TIN)]


def _solder():
    faces = [f for n in range(1, 9) for f in header.solder(_pin_x(n), HEADER_Y, TOP)]
    return [paint(bd.Compound(faces), "solder", header.SOLDER)]


def _disc(x, y, z, radius, sides=10):
    turns = [2.0 * math.pi * k / sides for k in range(sides)]
    rim = [bd.Vector(x + radius * math.cos(t), y + radius * math.sin(t), z) for t in turns]
    return bd.Face(bd.Wire.make_polygon(rim, close=True))


def _copper():
    """The tracks and the vias' rings, a shade lighter than the mask, under the print."""
    faces = [f for path in TRACES for f in mark.track(path, TOP - mark.PRINT_T / 2.0, 0.22)]
    faces += [_disc(x, y, TOP + 0.012, 0.3) for x, y in VIAS]
    return [
        paint(bd.Compound(faces), "tracks", _TRACK),
        paint(bd.Compound([_disc(x, y, TOP + 0.016, 0.15) for x, y in VIAS]), "vias", _HOLE),
    ]


def _top_names():
    """Each pin's name beside its pad, reading away from the header."""
    faces = []
    for lead, name in enumerate(NAMES, 1):
        faces += mark.lines(_pin_x(lead), NAME_Y, TOP, name, NAME_SIZE, 90.0, fit=NAME_FIT, start=0.0)
    faces += mark.lines(0.0, 7.0, TOP, "ITG/MPU", 1.1, 180.0, fit=6.1)
    return faces


def _bottom_names():
    """The same names under the board, read from below and ending by their pads."""
    faces = []
    for lead, name in enumerate(NAMES, 1):
        # Drawn mirrored in Y and at -BOARD_Z, then turned over about X onto the underside.
        drawn = mark.lines(_pin_x(lead), -NAME_Y, -BOARD_Z, name, NAME_SIZE, 90.0, fit=NAME_FIT, start=1.0)
        faces += [bd.Rot(180, 0, 0) * face for face in drawn]
    return faces


def _curl(x, y, along):
    """The turn drawn round an axis arrow: most of an ellipse, narrow along the arrow."""
    points = []
    for k in range(11):
        t = math.radians(40.0 + 28.0 * k)
        u, v = 0.38 * math.cos(t), 0.7 * math.sin(t)
        points.append((x + u * along[0] - v * along[1], y + u * along[1] + v * along[0]))
    return mark.track(points, TOP, 0.16)


def _axis(tail, along, name, name_at):
    """An arrow along `along`, the turn round it and the axis's letter."""
    (x, y), (ax, ay) = tail, along

    def at(u, v):
        return (x + u * ax - v * ay, y + u * ay + v * ax)

    faces = mark.track((at(0.0, 0.0), at(2.3, 0.0)), TOP, 0.2)
    faces += mark.track((at(1.75, 0.4), at(2.3, 0.0), at(1.75, -0.4)), TOP, 0.2)
    faces += _curl(*at(0.9, 0.0), along)
    return faces + mark.lines(*name_at, TOP, name, 0.9, 90.0)


def _dots():
    """The printed dots by the tantalum's plus end and by the LED."""
    return [_disc(x, y, TOP + mark.PRINT_T, 0.22) for x, y in ((2.7, 5.1), (7.4, -2.0))]


def _print():
    # X points along the header's names, toward +Y, and Y toward VCC's end, as the chip's axes do.
    faces = _top_names() + _bottom_names() + _dots()
    faces += _axis((8.5, -1.6), (0.0, 1.0), "X", (8.9, 1.4))
    faces += _axis((8.3, 2.4), (-1.0, 0.0), "Y", (6.3, 3.4))
    return [paint(bd.Compound(faces), "silk", _WHITE)]


def _unwired_caps():
    children = []
    for k, (x, y) in enumerate(UNWIRED_CAPS):
        for solid in chip(1.6, 0.8, 0.8, _CERAMIC):
            label = f"unwired-cap-{k}-{solid.label}"
            placed = bd.Pos(x, y, TOP) * bd.Rot(0, 0, 90) * solid
            placed.label, placed.color = label, solid.color
            children.append(placed)
    return children


def _chip_marks():
    """What is printed on the MPU-6050 (0.9 tall), the 10 uF tantalum (1.6) and the AD0 and
    LED resistors (0.45), where the board's layout puts them."""
    return [
        ic.label(("INVENSENSE", "MPU-6050"), 0.0, 0.45, TOP + 0.9, 3.3, 1.5, rotation=90.0),
        ic.label(("106",), -0.1, 5.04, TOP + 1.6, 1.6, 0.9, rotation=180.0),
        ic.label(("472",), 5.24, -1.34, TOP + 0.45, 0.9, 0.5, rotation=90.0),
        ic.label(("102",), 5.24, 2.3, TOP + 0.45, 0.9, 0.5, rotation=90.0),
    ]


def gy_521_shape():
    children = [*_board(), *_solder(), *_copper(), *_print(), *_unwired_caps(), *_chip_marks()]
    return bd.Compound(children=children, label="gy_521")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_521_shape(), "gy-521", None, Path(sys.argv[1]))
