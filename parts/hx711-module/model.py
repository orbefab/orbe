# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The green 34 x 21 mm HX711 load cell amplifier breakout board.

Part frame: z = 0 is the board's underside, the PCB rising to z = 1.6 mm, parts facing +Z.
Left edge (-X): 6 plated through-hole pads (P2), top to bottom (+Y to -Y): E+, E-, A-, A+, B-, B+
(leads 1 to 6). Right edge (+X): 4-pin upright header (P1), top to bottom (+Y to -Y): GND, DT,
SCK, VCC (leads 7 to 10), pins standing along +Z so the printed names stay readable beside them.

Board outline (~34 x 21 mm), mounting holes, silkscreen and component positions read from photos
of the common green HX711 breakout (`# verify`). The chip, SOT-23 stand-in, resistors and
capacitors are their own models.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, mark, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, THICK = 34.0, 21.0, 1.6  # verify
TOP = THICK
LEFT_X = -12.6  # P2 pads  # verify
RIGHT_X = 11.2  # P1 header  # verify
PIN_TOP = TOP + header.PLASTIC + 6.0  # upright header pin tip  # verify
HOLES = ((11.2, 7.6), (11.2, -7.6))  # verify
HOLE_R = 1.5  # verify

LEFT_NAMES = ("E+", "E-", "A-", "A+", "B-", "B+")
RIGHT_NAMES = ("GND", "DT", "SCK", "VCC")

_PCB = plastic("#187D3E", roughness=0.4)
_COPPER = plastic("#136531", roughness=0.35)
_WHITE = plastic("#F0EFEC")
_BLACK = plastic("#1A1A1A")
_TIN = tin()


def _left_y(lead):
    return (3.5 - lead) * header.PITCH


def _right_y(idx):
    return (1.5 - idx) * header.PITCH


def _frame(x, y, a, b, wide=0.14):
    return mark.track(
        [(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], TOP + 0.03, wide
    )


def _board():
    solid = box(0.0, 0.0, THICK / 2.0, LONG, WIDE, THICK)
    for x, y in HOLES:
        solid -= cyl_z(x, y, -0.2, TOP + 0.2, HOLE_R)
    for lead in range(1, 7):
        solid -= cyl_z(LEFT_X, _left_y(lead), -0.2, TOP + 0.2, 0.5)
    for idx in range(4):
        solid -= cyl_z(RIGHT_X, _right_y(idx), -0.2, TOP + 0.2, 0.5)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((-12.6, 6.35), (-11.0, 7.6), (-9.2, 7.6)),
        ((-12.6, 3.81), (-11.0, 3.81), (-10.0, 1.2)),
        ((-12.6, 1.27), (-6.0, 1.27), (-4.5, -1.6)),
        ((-12.6, -1.27), (-10.5, -1.27), (-9.2, -3.8)),
        ((-12.6, -3.81), (-11.0, -7.8), (3.5, -7.8), (4.5, -3.8)),
        ((-12.6, -6.35), (-10.5, -8.8), (5.5, -8.8), (6.5, -3.8)),
        ((1.5, 1.27), (8.0, 1.27), (11.2, 1.27)),
        ((1.5, -1.27), (8.0, -1.27), (11.2, -1.27)),
        ((1.5, 5.8), (5.0, 5.8), (7.5, -3.81), (11.2, -3.81)),
    ):  # verify
        faces += mark.track(run, TOP + 0.01, 0.32)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _pads_and_solder():
    faces = []
    anchors = []
    for x, y in HOLES:
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.4, 16)
    for lead in range(1, 7):
        y = _left_y(lead)
        faces += board.ring(LEFT_X, y, TOP + 0.02, 0.5, 0.95, 14)
        under = board.ring(-LEFT_X, y, 0.02, 0.5, 0.95, 14)
        faces += list(board.under(under, 0.0).faces())
        anchors.append(glb.Anchor(lead, "pads", (LEFT_X, y, TOP + 0.02), axis=(0.0, 0.0, 1.0), kind="pad"))
    for idx in range(4):
        y = _right_y(idx)
        faces += header.solder(RIGHT_X, y, TOP)
        under = header.solder(-RIGHT_X, y, 0.0)
        faces += list(board.under(under, 0.0).faces())
    return paint(bd.Compound(faces), "pads", SOLDER), anchors


def _header():
    children, anchors = [], []
    base = TOP
    plastic_z = base + header.PLASTIC / 2.0
    pin_len = PIN_TOP - base
    for idx in range(4):
        lead = 7 + idx
        y = _right_y(idx)
        plastic_box = box(RIGHT_X, y, plastic_z, header.PITCH, header.PITCH, header.PLASTIC)
        pin = box(RIGHT_X, y, base + pin_len / 2.0, header.PIN, header.PIN, pin_len)
        children.append(paint(plastic_box, f"housing-{lead}", _BLACK))
        children.append(paint(pin, f"pin-{lead}", _TIN))
        anchors.append(
            glb.Anchor(
                lead,
                f"pin-{lead}",
                (RIGHT_X, y, PIN_TOP),
                axis=(0.0, 0.0, 1.0),
                also=(f"housing-{lead}",),
            )
        )
    return children, anchors


def _print():
    ink = TOP + 0.03
    faces = []
    # P2 left header box and labels
    faces += _frame(LEFT_X, 0.0, 1.25, 7.6)
    faces += mark.lines(LEFT_X, 8.6, ink, "P2", 1.1)
    for lead, name in enumerate(LEFT_NAMES, 1):
        faces += mark.lines(-15.3, _left_y(lead), ink, name, 1.15)
    # P1 right header box and labels
    faces += _frame(RIGHT_X, 0.0, 1.25, 5.1)
    faces += mark.lines(RIGHT_X - 2.4, 3.8, ink, "P1", 1.1)
    for idx, name in enumerate(RIGHT_NAMES):
        faces += mark.lines(14.7, _right_y(idx), ink, name, 1.1)
    # Component designators
    faces += mark.lines(-1.5, 7.6, ink, "U1", 1.1)
    faces += mark.lines(-6.5, 7.6, ink, "Q1", 1.0)
    faces += mark.lines(-9.2, 5.0, ink, "R1", 1.0)
    faces += mark.lines(-9.2, -0.2, ink, "R2", 1.0)
    faces += mark.lines(-9.4, -2.0, ink, "R3", 0.95)
    faces += mark.lines(-7.1, -1.9, ink, "C1", 0.95)
    faces += mark.lines(-3.0, -7.6, ink, "C4", 0.95)
    faces += mark.lines(0.0, -7.6, ink, "C3", 0.95)
    faces += mark.lines(4.4, -1.9, ink, "C2", 0.95)
    faces += mark.lines(6.6, -1.9, ink, "R4", 0.95)
    faces += mark.lines(5.0, 9.2, ink, "C5", 0.95)
    return paint(bd.Compound(faces), "print", _WHITE)


def hx711_module_anchors():
    _, left_anchors = _pads_and_solder()
    _, right_anchors = _header()
    return left_anchors + right_anchors


def hx711_module_shape():
    pads, _ = _pads_and_solder()
    hdr, _ = _header()
    children = [_board(), _copper(), pads, _print(), *hdr]
    return bd.Compound(children=children, label="hx711_module")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hx711_module_shape(), "hx711-module", hx711_module_anchors(), Path(sys.argv[1]))
