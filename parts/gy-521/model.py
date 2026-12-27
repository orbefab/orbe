# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-521 MPU-6050 module: the bare board, its print, copper and solder, and two capacitors.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 21 x 16 mm, from the ProtoSupplies listing, centred on the origin, with
the 8-pin header along the -Y edge (pin 1 VCC at -X to pin 8 INT at +X) and
two mounting holes at the +Y corners. The MPU-6050, regulator, resistors,
capacitors, LED and header are their own models.

No maker publishes files for this board. The version drawn is the common one
marked "ITG/MPU" on top and "GY-521" underneath. Names and places are read off
photos of it: Electrosome's "GY-521-pinout.jpg", which shows both sides, the
Wikimedia Commons photo "GY-521 MPU-6050 Module 3 Axis Gyroscope +
Accelerometer 0487", and Random Nerd Tutorials' module photo. They are placed
from the header's 2.54 mm pitch.

Some batches, such as the one on ProtoSupplies' page, print XCL and XDA the
other way round underneath only. Both sides here follow `pins`.

The resistor codes are what the photos show, 222 on the SCL and SDA pull-ups,
while part.jsonc takes 4.7 kohm from the module's schematic. The two
capacitors drawn here are the schematic's on REGOUT and CPOUT, which
part.jsonc leaves out.

PCB thickness (1.6 mm), hole diameter (3.0 mm) and hole centres are not
dimensioned by the sources and follow the photos.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, mark, paint
from cad.chip import chip
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder

BOARD_W = 21.0  # ProtoSupplies listing, 21 x 16 mm
BOARD_H = 16.0
PCB_T = 1.6  # verify: standard FR-4, not stated
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T
HOLE_D = 3.0  # verify: from the photos
HOLES = ((-8.0, 5.5), (8.0, 5.5))  # verify: from the photos
PIN_Y = -6.73
PIN_XS = tuple((k - 3.5) * PITCH for k in range(8))
NAMES = ("VCC", "GND", "SCL", "SDA", "XDA", "XCL", "AD0", "INT")
NAME_Y = -5.4  # where each name starts, beside its ring
UNDER_NAME_Y = -5.15  # underneath, clear of the header's plastic
NAME_SIZE = 0.95
NAME_FIT = 2.3
RING = (0.9, 0.5)  # radius of a header hole's plating, outer and inner  # verify

_BLUE = plastic("#1A4C96")
_GAP_BLUE = plastic("#123A74")  # bare laminate under the mask, round the copper
_COPPER_BLUE = plastic("#2C66B4")  # copper under the mask
_WHITE = plastic("#F4F1E8")
_TAN = plastic("#C4A574")  # the same as capacitor-0603

# How far each layer of the print lies from the board.
_GAP, _TRACE, _VIA, _PAD, _SILK = 0.015, 0.03, 0.045, 0.06, 0.075

# Everything below is in (x, y) of the part frame.

# Where part.jsonc places a chip part, as (x, y, turned a quarter).
PAD_AT = (
    (-8.36, 2.35, False),
    (-6.38, -1.68, True),
    (-5.05, 1.98, True),
    (-3.8, 1.98, True),
    (3.75, -1.79, True),
    (3.75, 1.82, True),
    (-5.05, -1.71, True),
    (-3.8, -1.73, True),
    (5.18, -1.73, True),
    (5.18, 1.8, True),
    (6.56, -1.76, True),
)
EXTRA_CAPS = ((-3.8, 1.98), (3.75, 1.82))  # turned a quarter
TANTALUM_AT = (0.0, 4.87)
REG_AT = (-8.48, -0.91)
MPU_AT = (0.0, 0.05)

TOP_TRACES = (
    ((-8.89, -5.9), (-9.7, -4.6), (-9.7, -3.0), (-8.9, -2.3)),
    ((-7.5, -2.3), (-7.5, -3.3), (-6.4, -3.3), (-6.4, -2.7)),
    ((-6.5, 0.5), (-6.5, 1.1), (-6.0, 1.6)),
    ((-1.27, -6.0), (-1.27, -4.6), (-2.4, -3.4), (-2.4, -0.8), (-1.6, -0.2)),
    ((-3.81, -6.0), (-2.9, -5.1), (-2.9, -3.2), (-3.4, -2.7)),
    ((1.27, -6.73), (1.27, -2.3)),
    ((3.81, -6.73), (2.6, -5.5), (2.6, -4.0), (1.9, -3.3), (1.9, -0.8)),
    ((6.35, -6.73), (4.8, -5.4), (4.8, -4.2), (2.5, -1.9)),
    ((8.89, -6.0), (8.1, -5.2), (8.1, -3.6), (7.2, -2.7), (5.8, -0.6), (2.4, 0.9)),
    ((-6.4, 0.0), (-7.6, 1.2), (-7.6, 3.6), (-6.2, 3.6), (-5.0, 4.9), (-1.9, 4.9)),
    ((1.9, 4.9), (2.7, 4.9), (3.9, 3.7), (5.4, 3.7), (6.0, 3.1), (6.0, 1.9)),
    ((-2.4, 1.0), (-3.2, 2.9), (-4.4, 3.5), (-5.6, 3.5)),
)
BOTTOM_TRACES = (
    ((-8.5, 1.15), (-6.8, 1.15), (-4.3, 3.45), (1.2, 3.45), (1.8, 3.0)),
    ((1.2, 3.45), (1.2, 1.5), (1.7, 0.9), (2.4, 0.2), (2.9, -0.8), (2.9, -3.6)),
    ((2.2, 2.6), (5.6, 2.6), (7.4, 0.8), (7.4, 0.5)),
    ((-3.9, 1.6), (-3.9, -0.2), (-5.0, -1.0), (-5.0, -3.7)),
    ((4.5, -0.0), (5.0, -0.6), (5.0, -3.7)),
)
# fmt: off
TOP_VIAS = (
    (-9.0, -5.2), (-10.0, 1.2), (-6.9, -3.6), (-7.4, 0.3), (-6.4, 1.5), (-4.6, 0.1),
    (-4.6, 4.9), (-4.6, 6.4), (-2.9, 4.9), (-2.1, -2.3), (-0.2, -5.6), (1.0, 4.9),
    (3.0, 3.9), (2.9, -3.4), (2.0, 4.5), (3.8, 3.9), (4.0, 0.2), (4.9, -5.3),
    (5.1, -3.6), (5.1, 6.4), (6.6, -1.9), (7.0, 1.3), (8.9, 2.9),
)
BOTTOM_VIAS = (
    (-8.5, 1.2), (-8.5, -0.9), (-7.6, -5.2), (-6.3, 1.7), (-6.3, 0.0), (-4.5, -3.7),
    (-6.1, 4.2), (-5.9, 4.9), (0.7, -2.3), (-2.5, -0.1), (-2.5, -1.0), (-1.6, -0.1),
    (-1.6, -1.0), (2.9, -2.9), (0.0, -3.0), (1.2, 3.45), (2.3, 2.6), (2.9, -3.7),
    (4.5, -0.0), (5.0, -3.7), (3.0, 4.1), (3.8, 4.1), (5.0, -0.7), (7.0, 3.0),
    (7.4, 0.5), (9.1, 2.8),
)
# fmt: on
# The X and Y axis arrows, each a shaft, its head, an arc round it and the arc's head.
AXES = (
    ((8.47, -2.43), (8.47, 0.38)),
    ((8.0, -0.2), (8.47, 0.38), (8.95, -0.2)),
    ((7.55, -0.65), (8.0, -1.1), (8.47, -1.27), (9.0, -1.2), (9.35, -0.95)),
    ((8.9, -0.95), (9.35, -0.95), (9.35, -1.4)),
    ((9.53, 2.14), (6.66, 2.14)),
    ((7.25, 1.65), (6.66, 2.14), (7.25, 2.6)),
    ((7.95, 1.35), (8.35, 1.55), (8.5, 2.14), (8.35, 2.7), (7.95, 3.1)),
    ((7.95, 2.65), (7.95, 3.1), (8.4, 3.1)),
)


def _ngon(x, y, z, radius, sides, hole=0.0):
    """A flat round of `sides`, facing +Z, with a hole of `hole` radius."""

    def ring(r):
        turns = [math.radians(360.0 * (k + 0.5) / sides) for k in range(sides)]
        return [bd.Vector(x + r * math.cos(t), y + r * math.sin(t), z) for t in turns]

    if not hole:
        return [bd.Face(bd.Wire.make_polygon(ring(radius), close=True))]
    out, inner = ring(radius), ring(hole)
    return [
        bd.Face(bd.Wire.make_polygon([inner[k - 1], out[k - 1], out[k], inner[k]], close=True)) for k in range(sides)
    ]


def _rect(x, y, z, sx, sy):
    corners = ((-1, -1), (1, -1), (1, 1), (-1, 1))
    points = [bd.Vector(x + i * sx / 2.0, y + j * sy / 2.0, z) for i, j in corners]
    return bd.Face(bd.Wire.make_polygon(points, close=True))


def _copper(traces, vias, z):
    """(gaps, copper, holes) of one side, drawn facing +Z on a board face at `z`."""
    gaps, copper, holes = [], [], []
    for points in traces:
        gaps += mark.track(points, z + _GAP - mark.PRINT_T, 0.55)
        copper += mark.track(points, z + _TRACE - mark.PRINT_T, 0.26)
    for x, y in vias:
        copper += _ngon(x, y, z + _VIA, 0.3, 8, hole=0.12)
        holes += _ngon(x, y, z + _VIA, 0.12, 8)
    return gaps, copper, holes


def _pads(z):
    """The solder that shows round the small parts, the regulator and the MPU-6050."""
    pads = []
    for x, y, turned in PAD_AT:
        for end in (-0.78, 0.78):
            dx, dy = (0.0, end) if turned else (end, 0.0)
            sx, sy = (0.95, 0.55) if turned else (0.55, 0.95)
            pads.append(_rect(x + dx, y + dy, z, sx, sy))
    x, y = TANTALUM_AT
    pads += [_rect(x + end, y, z, 0.9, 1.45) for end in (-1.6, 1.6)]
    x, y = REG_AT
    for dx, dy in ((-0.95, -1), (0.0, -1), (0.95, -1), (0.95, 1), (-0.95, 1)):
        pads.append(_rect(x + dx, y + dy * 1.4, z, 0.55, 0.7))
    x, y = MPU_AT
    for k in range(6):
        along = (k - 2.5) * 0.5
        for side in (-2.2, 2.2):
            pads += [_rect(x + along, y + side, z, 0.26, 0.45), _rect(x + side, y + along, z, 0.45, 0.26)]
    return pads


def _top_print():
    z = TOP + _SILK - mark.PRINT_T
    words = []
    for x, name in zip(PIN_XS, NAMES, strict=True):
        words += mark.lines(x, NAME_Y, z, name, NAME_SIZE, 90.0, fit=NAME_FIT, start=0.0)
    words += mark.lines(0.64, 6.9, z, "ITG/MPU", 1.15, 180.0, fit=6.6)
    words += mark.lines(9.6, 0.8, z, "X", 0.9, 90.0)
    words += mark.lines(6.9, 3.3, z, "Y", 0.9, 90.0)
    for points in AXES:
        words += mark.track(points, z, 0.18)
    return words


def _codes():
    """The numbers on the resistors and the tantalum, at the top of each."""
    faces = []
    z = TOP + 0.48
    for x, y, code in ((-5.05, -1.71, "222"), (-3.8, -1.73, "222"), (5.18, -1.73, "472"), (5.18, 1.8, "102")):
        faces += mark.strokes(x, y, z, code, 0.48, 90.0, fit=0.9)
    x, y = TANTALUM_AT
    faces += mark.strokes(x - 0.2, y, TOP + 1.63, "106", 0.7, 180.0)
    return faces


def _underside():
    """The print and copper under the board, drawn facing +Z and turned over about Y."""
    z = -BOARD_Z
    traces = [[(-x, y) for x, y in points] for points in BOTTOM_TRACES]
    gaps, copper, holes = _copper(traces, [(-x, y) for x, y in BOTTOM_VIAS], z)
    words = []
    for x, name in zip(PIN_XS, NAMES, strict=True):
        words += mark.lines(-x, UNDER_NAME_Y, z + _SILK - mark.PRINT_T, name, NAME_SIZE, 270.0, fit=NAME_FIT, start=1.0)
    words += mark.lines(0.0, 6.9, z + _SILK - mark.PRINT_T, "GY-521", 1.2, 180.0)
    turn = bd.Rot(0, 180, 0)
    return tuple([turn * face for face in faces] for faces in (gaps, copper, holes, words))


def _board():
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0)
    gaps, copper, holes = _copper(TOP_TRACES, TOP_VIAS, TOP)
    under_gaps, under_copper, under_holes, under_words = _underside()
    joints, pads = [], _pads(TOP + _PAD)
    for x in PIN_XS:
        pads += _ngon(x, PIN_Y, TOP + _PAD, RING[0], 12, hole=RING[1])
        joints += solder(x, PIN_Y, TOP)
    return [
        paint(pcb, "pcb", _BLUE),
        paint(bd.Compound(gaps + holes + under_gaps + under_holes), "gaps", _GAP_BLUE),
        paint(bd.Compound(copper + under_copper), "copper", _COPPER_BLUE),
        paint(bd.Compound(joints + pads), "solder", SOLDER),
        paint(bd.Compound(_top_print() + under_words + _codes()), "print", _WHITE),
    ]


def _extra_caps():
    children = []
    for k, (x, y) in enumerate(EXTRA_CAPS, start=1):
        at = bd.Pos(x, y, TOP) * bd.Rot(0, 0, 90)
        for piece in chip(1.6, 0.8, 0.8, _TAN):
            surface = _TAN if piece.label == "body" else tin()
            children.append(paint(at * piece, f"extra-cap-{k}-{piece.label}", surface))
    return children


def gy_521_shape():
    return bd.Compound(children=_board() + _extra_caps(), label="gy_521")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_521_shape(), "gy-521", None, Path(sys.argv[1]))
