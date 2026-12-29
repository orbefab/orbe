# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""4-in-1 MAX7219 32 x 8 LED dot matrix module (FC-16): the bare PCB.

Part frame: z = 0 is the 1x5 header plastic's underside, so the board's
underside is at z = PLASTIC (2.54 mm) and its top at PLASTIC + PCB_T (4.14 mm).
The headers are child parts on that underside, opposite the LED faces.
128.0 x 32.0 mm blue PCB, four 32 mm FC-16 sections as long as their four matrices.
Each matrix plugs into two 8-way socket strips and covers its section's four 3.0 mm
mounting holes. The FC-16 photo in the MD_MAX72XX library's documentation, scaled
on the matrix pads (24.0 x 17.78 mm),
gives the holes, to about 0.5 mm. Sellers give the module 13 to 15 mm of height,
which leaves about 3.4 mm for the strips.

The back's print follows the photos in Handson Technology's guide DSP-1172: the pin names inboard
of each header, IN and OUT with their arrows along one edge, the board's blue and, on the 4-in-1,
the links between two sections, without the names the board repeats beside them.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import Finish, plastic, srgb
from cad.geom import box, fuse
from cad.header import PLASTIC

BOARD_W = 128.0
BOARD_H = 32.0
PCB_T = 1.6
BOARD_Z = PLASTIC
HOLE_D = 3.0
MODULES = (48.0, 16.0, -16.0, -48.0)  # each matrix's centre in x
HOLES = tuple((c + x, y) for c in MODULES for x in (-12.8, 12.8) for y in (-9.95, 9.95))
STRIP = (20.32, 2.54, 3.4)  # the socket strip under each matrix row  # verify, tall
STRIP_Y = 12.0

HEADER_X = 14.65  # each header's centre from its section's, as part.jsonc places them
NAME_IN = 3.6  # a name's centre, inboard of its header
PITCH = 2.54
IN_NAMES = ("VCC", "GND", "DIN", "CS", "CLK")  # leads 1 to 5, VCC toward -Y
OUT_NAMES = ("VCC", "GND", "DOUT", "CS", "CLK")

_MASK = plastic("#1B4F93")
_WHITE = plastic("#E6E8EA")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)
_BLACK = plastic("#1A1A1A")


def _strips():
    top = BOARD_Z + PCB_T
    long, wide, tall = STRIP
    strips = [box(c, y, top + tall / 2.0, long, wide, tall) for c in MODULES for y in (-STRIP_Y, STRIP_Y)]
    return paint(fuse(strips), "strips", _BLACK)


def _hole(x, y):
    """A ten-sided drill, at a quarter of a round one's triangles."""
    with bd.BuildSketch() as face:
        bd.RegularPolygon(HOLE_D / 2.0, 10)
    return bd.Pos(x, y, BOARD_Z - 0.4) * bd.extrude(face.sketch, amount=PCB_T + 0.8)


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    for x, y in HOLES:
        pcb -= _hole(x, y)
    return paint(pcb, "pcb", _MASK)


def _back():
    """The back, in the view the photos show: the board turned over top to bottom, IN at +X and
    VCC on top. `board.under` turns it over left to right, so each point is turned half round."""
    right, left = max(MODULES) + HEADER_X, min(MODULES) - HEADER_X
    ink, pads = [], []

    def word(x, y, text, size, fit):
        return mark.lines(-x, -y, 0.0, text, size, 180.0, fit=fit)

    def row(lead):
        return (3 - lead) * PITCH

    for lead in range(1, 6):
        ink += word(right - NAME_IN, row(lead), IN_NAMES[lead - 1], 1.2, 3.6)
        ink += word(left + NAME_IN, row(lead), OUT_NAMES[lead - 1], 1.2, 3.6)
        pads += [board.disc(-x, -row(lead), 0.01, 0.8, 8) for x in (right, left)]
    for centre in MODULES:
        ink += word(centre + 7.4, -14.3, "IN <", 1.7, 7.0)
        ink += word(centre - 7.4, -14.3, "< OUT", 1.7, 8.0)
        for k in range(8):
            x = centre + (k - 3.5) * PITCH
            pads += [board.disc(-x, -y, 0.01, 0.6, 6) for y in (-STRIP_Y, STRIP_Y)]
    for x, y in HOLES:
        ink += board.ring(-x, -y, mark.PRINT_T, HOLE_D / 2.0 + 0.25, HOLE_D / 2.0 + 0.5, 12)
    # The links between two sections: the DOUT of the one upstream feeds the DIN of the next.
    for one, other in zip(MODULES, MODULES[1:], strict=False):
        x = (one + other) / 2.0
        for lead in range(1, 6):
            y = row(lead)
            pads += [board.disc(-x - dx, -y, 0.01, 0.6, 6) for dx in (-1.4, 1.4)]
            ink += mark.track([(-x - 0.8, -y), (-x + 0.8, -y)], 0.0, 0.3)
    return [
        paint(board.under(ink, BOARD_Z), "back-print", _WHITE),
        paint(board.under(pads, BOARD_Z), "back-pads", _SOLDER),
    ]


def max7219_matrix_4in1_shape():
    return bd.Compound(children=[_board(), _strips(), *_back()], label="max7219_matrix_4in1")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(max7219_matrix_4in1_shape(), "max7219-matrix-4in1", None, Path(sys.argv[1]))
