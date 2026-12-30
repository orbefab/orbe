# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue 38 x 22 mm DS3231 clock module, sold as ZS-042, with its coin cell underneath.

Part frame: z = 0 is where the cell's holder ends, the board above it, the parts facing +Z, the
header toward -X. 32K is at +Y, then SQW, SCL, SDA, VCC and GND at -Y, leads 1 to 6, each anchored
at its pin's tip. The four holes at the far end repeat SCL, SDA, VCC and GND and have no lead.

The size is ProtoSupplies'. The holes, the print and the parts' places are read off photos of both
sides (`# verify`). The clock chip, the LED, the resistors and the capacitors are their own models.
The EEPROM and the glass diode are drawn here.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, ic, mark, paint
from cad.color import gold, nickel, plastic, tin
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, THICK = 38.0, 22.0, 1.6
UNDER = 5.4  # the board's underside, over the cell's holder  # verify
TOP = UNDER + THICK
CORNER = 1.0  # verify
HOLES = ((-10.7, 8.9), (14.6, 8.9), (-10.3, -9.0))  # verify
HOLE_R = 1.4  # verify
HEADER_X, TIP_X = -17.3, -26.0  # verify
NAMES = ("32K", "SQW", "SCL", "SDA", "VCC", "GND")
FAR_X = 17.4  # verify
FAR = (("SCL", 3.81), ("SDA", 1.27), ("VCC", -1.27), ("GND", -3.81))
PADS = (("A0", 9.6), ("A1", 11.6), ("A2", 13.6))  # verify
PADS_Y = (-6.5, -8.0)  # verify
COLUMN_X = -6.1  # the small parts beside the header  # verify
COLUMN = ((7.4, 0.95), (4.95, 0.95), (2.5, 0.95), (0.05, 0.95), (-3.2, 1.75), (-7.3, 1.75))  # y, half wide
EEPROM = (0.5, -6.1)  # verify
DIODE = (9.4, 4.6)  # verify
CELL_X, CELL_R, HOLDER_R = 2.6, 10.0, 10.9  # verify

_PCB = plastic("#1767A8", roughness=0.4)
_COPPER = plastic("#12548C", roughness=0.35)  # copper under the blue paint
_WHITE = plastic("#F0EFEC")
_BLACK = plastic("#1A1A1A")
_TIN = tin()
_GOLD = gold()
_STEEL = nickel("#C9CBCD")
_GLASS = plastic("#A8402E", roughness=0.25)
_MARK = plastic("#7C7E80")


def _y(lead):
    return (3.5 - lead) * header.PITCH


def _frame(x, y, a, b, wide=0.16):
    return mark.track(
        [(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], TOP + 0.03, wide
    )


def _board():
    a, b, c = LONG / 2.0, WIDE / 2.0, CORNER
    outline = [(-a + c, -b), (a - c, -b), (a, -b + c), (a, b - c), (a - c, b), (-a + c, b), (-a, b - c), (-a, -b + c)]
    solid = bd.extrude(board.face(outline, UNDER), amount=THICK, dir=(0, 0, 1))
    for x, y in HOLES:
        solid -= cyl_z(x, y, UNDER - 0.2, TOP + 0.2, HOLE_R)
    for _, y in FAR:
        solid -= cyl_z(FAR_X, y, UNDER - 0.2, TOP + 0.2, 0.5)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((-15.9, 6.35), (-12.8, 6.35), (-11.6, 5.2), (-8.6, 5.2), (-8.2, -1.0), (-7.6, -1.9)),
        ((-15.9, 3.81), (-12.2, 3.81), (-8.9, 0.8), (-8.9, -1.8), (-7.6, -2.8)),
        ((-15.9, 1.27), (-12.9, 1.27), (-12.1, 0.3), (-12.1, -1.8), (-10.2, -3.7), (-7.6, -3.7)),
        ((-15.9, -1.27), (-13.4, -1.27), (-10.4, -4.6), (-7.6, -4.6)),
        ((-4.4, -2.4), (-3.2, -1.6), (-1.9, -1.4)),
        ((4.8, -4.9), (6.2, -5.6), (9.0, -5.6)),
        ((7.4, -0.8), (8.3, -2.4), (11.4, -3.0), (12.0, -5.4)),
        ((8.4, 8.2), (10.6, 8.6), (12.2, 7.4)),
    ):  # verify
        faces += mark.track(run, TOP, 0.35)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _solder():
    faces = []
    for x, y in HOLES:
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.4, 16)
    for lead in range(1, 7):
        faces += header.solder(HEADER_X, _y(lead), TOP)
    for _, x in PADS:
        faces += [board.rect(x, y, TOP + 0.02, 1.0, 1.0) for y in PADS_Y]
    faces.append(board.rect(-10.4, 0.1, TOP + 0.02, 1.8, 1.8))
    faces += header.solder(9.6, 0.1, TOP)
    under = [face for lead in range(1, 7) for face in header.solder(-HEADER_X, _y(lead), 0.0)]
    faces += board.under(under, UNDER).faces()
    return paint(bd.Compound(faces), "solder", SOLDER)


def _far_rings():
    faces = [face for _, y in FAR for face in board.ring(FAR_X, y, TOP + 0.02, 0.5, 0.9)]
    under = [face for _, y in FAR for face in board.ring(-FAR_X, y, 0.02, 0.5, 0.9)]
    return paint(bd.Compound(faces + list(board.under(under, UNDER).faces())), "far-pads", _GOLD)


def _print():
    ink = TOP + 0.03
    faces = []
    for lead, name in enumerate(NAMES, 1):
        faces += mark.lines(-13.8, _y(lead) - 0.5, ink, name, 1.25)
    for name, y in FAR:
        faces += mark.lines(14.0, y, ink, name, 1.25)
    for name, x in PADS:
        faces += mark.lines(x, -9.7, ink, name, 0.95)
    faces += mark.lines(-5.7, 9.5, ink, "POWER", 1.1)
    faces += mark.lines(7.0, -3.4, ink, "DS3231", 1.3)
    for y, b in COLUMN:
        faces += _frame(COLUMN_X, y, 1.75, b)
    faces += _frame(DIODE[0], DIODE[1], 0.95, 2.9)
    faces += _frame(13.3, 6.45, 1.75, 0.85)
    faces += _frame(FAR_X, 0.0, 1.15, 5.1)
    return paint(bd.Compound(faces), "print", _WHITE)


def _eeprom():
    children, _ = ic.gullwing((4.9, 3.9, 1.5), 0.1, 6.0, ic.dual_row(8, 1.27), (0.42, 0.2), dot=False)
    at = bd.Pos(EEPROM[0], EEPROM[1], TOP)
    body, *feet = [at * child for child in children]
    x, y = EEPROM
    return [
        paint(body, "eeprom", _BLACK),
        paint(bd.Compound(feet), "eeprom-leads", _TIN),
        ic.label(("24C32",), x, y + 0.4, TOP + 1.6, 3.6, 1.1),
        ic.dimple(x - 1.8, y - 1.3, TOP + 1.6, 0.3),
    ]


def _diode():
    x, y = DIODE
    axis = TOP + 0.85
    glass = bd.Pos(x, y, axis) * bd.Rot(90, 0, 0) * bd.Cylinder(0.7, 3.0)
    band = bd.Pos(x, y + 0.9, axis) * bd.Rot(90, 0, 0) * bd.Cylinder(0.73, 0.5)
    ends = [bd.Pos(x, y + side * 1.9, axis) * bd.Rot(90, 0, 0) * bd.Cylinder(0.8, 0.8) for side in (-1, 1)]
    return [
        paint(glass, "diode-glass", _GLASS),
        paint(band, "diode-band", _BLACK),
        paint(bd.Compound(ends), "diode-ends", _TIN),
    ]


def _cell():
    """The holder under the board, open below, and the cell in it, its printed + side down."""
    ring = cyl_z(CELL_X, 0, 0.6, UNDER, HOLDER_R) - cyl_z(CELL_X, 0, 0.4, UNDER - 0.8, CELL_R + 0.15)
    clip = box(-9.6, 0, (1.0 + UNDER) / 2.0, 3.8, 7.4, UNDER - 1.0)
    hooks = [box(CELL_X + 8.4, side * 6.0, 0.5, 2.2, 1.8, 0.4) for side in (-1, 1)]
    spring = box(-8.1, 0, 0.5, 4.2, 2.6, 0.3)
    face = 0.75
    words = [*mark.lines(-CELL_X, 2.6, 0.0, "CR2032", 2.0), *mark.lines(-CELL_X, -0.6, 0.0, "3V", 1.8)]
    words += mark.lines(-CELL_X, 6.0, 0.0, "+", 2.4)
    return [
        paint((ring + clip).clean(), "holder", _BLACK),
        paint(bd.Compound(hooks), "hooks", _BLACK),
        paint(spring, "spring", _TIN),
        paint(cyl_z(CELL_X, 0, face, face + 3.2, CELL_R), "cell", _STEEL),
        paint(board.under(words, face), "cell-print", _MARK),
    ]


def _header():
    """The row on the board's top, its plastic at the edge and its legs down through the board."""
    children, anchors = [], []
    axis = TOP + header.PITCH / 2.0
    for lead in range(1, 7):
        y = _y(lead)
        plastic_box = box(-18.9, y, axis, header.PITCH, header.PITCH, header.PITCH)
        run = box((HEADER_X + TIP_X) / 2.0, y, axis, HEADER_X - TIP_X + header.PIN, header.PIN, header.PIN)
        leg = box(HEADER_X, y, (axis + TOP) / 2.0, header.PIN, header.PIN, axis - TOP)
        children.append(paint(plastic_box, f"housing-{lead}", _BLACK))
        children.append(paint((run + leg).clean(), f"pin-{lead}", _TIN))
        end = (TIP_X - header.PIN / 2.0, y, axis)
        anchors.append(glb.Anchor(lead, f"pin-{lead}", end, axis=(-1.0, 0.0, 0.0), also=(f"housing-{lead}",)))
    return children, anchors


def ds3231_module_anchors():
    return _header()[1]


def ds3231_module_shape():
    children = [_board(), _copper(), _solder(), _far_rings(), _print(), *_eeprom(), *_diode(), *_cell(), *_header()[0]]
    return bd.Compound(children=children, label="ds3231_module")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ds3231_module_shape(), "ds3231-module", ds3231_module_anchors(), Path(sys.argv[1]))
