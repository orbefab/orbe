# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""u-blox NEO-6M, a GPS receiver under a metal can on its own small board.

Part frame: standing on z = 0, centred on the origin, pad 1 at the -X end of the -Y row and the pads
counting counter-clockwise. Pads 1 to 7 and 8 to 12 sit 1.1 mm apart with 3.0 mm between 7 and 8, and
the row across mirrors them. Each anchor is the middle of a pad's underside. The board is
16.0 x 12.2 mm and the part 2.4 high, as the sheet's mechanical drawing has it. The can and the label
are read off a straight-down photo.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import gold, nickel, plastic
from cad.geom import box, chamfer_box

LONG, WIDE, HIGH, BASE = 16.0, 12.2, 2.4, 0.8
ROW = [-7.0 + 1.1 * k for k in range(7)] + [2.6 + 1.1 * k for k in range(5)]
CAN = (15.2, 11.2)  # verify
LABEL = (14.6, 9.9)  # verify

_PCB = plastic("#2F6B3A", roughness=0.5)
_PAD = gold("#C9A65A")
_CAN = nickel("#C4BFAE")
_PAPER = plastic("#F4F4F1")
_INK = plastic("#1C1C1E")
_RED = plastic("#D8372A")

# Dark cells of the label's square code, one row a string.
_CODE = (
    "1010101010",
    "1101100111",
    "1010011010",
    "1110100101",
    "1001110110",
    "1100101011",
    "1011010010",
    "1101001101",
    "1010110110",
    "1111111111",
)


def _pads():
    return [(k + 1, x, -1) for k, x in enumerate(ROW)] + [(24 - k, x, 1) for k, x in enumerate(ROW)]


def _code(x, y, z, size):
    cell = size / len(_CODE)
    faces = []
    for r, row in enumerate(_CODE):
        for c, dark in enumerate(row):
            if dark == "1":
                faces.append(board.rect(x + (c - 4.5) * cell, y + (4.5 - r) * cell, z, cell, cell))
    return faces


def _label():
    z = HIGH + 0.02
    ink = [*board.disc(-5.95, -3.6, z + mark.PRINT_T, 0.62, 14).faces()]
    for y, word, size in (
        (1.75, "NEO-6M-0-001", 1.1),
        (0.4, "24221838061", 0.95),
        (-0.95, "1510", 0.95),
        (-2.25, "0300 22", 0.95),
    ):
        ink += mark.strokes(-6.7, y, z, word, size, start=0)
    ink += mark.strokes(-4.4, -3.6, z, "u-blox AG", 0.95, start=0)
    ink += mark.strokes(-4.3, 3.6, z, "blox", 1.4, start=0)
    ink += _code(3.9, -1.0, z + mark.PRINT_T, 4.0)
    logo = board.disc(-5.85, 3.55, z + mark.PRINT_T, 0.85, 16)
    return [
        paint(board.rect(0, 0, z, *LABEL), "paper", _PAPER),
        paint(bd.Compound(ink), "ink", _INK),
        paint(logo, "logo", _RED),
    ]


def neo_6m_anchors():
    return [glb.Anchor(n, f"pad-{n}", (x, side * 5.85, 0.0), kind="pad") for n, x, side in _pads()]


def neo_6m_shape():
    children = [
        paint(box(0, 0, BASE / 2.0 + 0.02, LONG, WIDE - 0.3, BASE - 0.04), "board", _PCB),
        paint(chamfer_box(0, 0, (BASE + HIGH) / 2.0, *CAN, HIGH - BASE, 0.25), "can", _CAN),
        *_label(),
    ]
    for n, x, side in _pads():
        children.append(paint(box(x, side * 5.85, BASE / 2.0, 0.7, 0.75, BASE), f"pad-{n}", _PAD))
    return bd.Compound(children=children, label="neo_6m")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(neo_6m_shape(), "neo-6m", neo_6m_anchors(), Path(sys.argv[1]))
