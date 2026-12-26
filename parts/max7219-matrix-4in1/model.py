# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""4-in-1 MAX7219 32 x 8 LED dot matrix module (FC-16): the bare PCB.

Part frame: z = 0 is the 1x5 header plastic's underside, so the board's
underside is at z = PLASTIC (2.54 mm) and its top at PLASTIC + PCB_T (4.14 mm).
The headers are child parts on that underside, opposite the LED faces.
128.0 x 32.0 mm green PCB, four 32 mm FC-16 sections as long as their four matrices.
Each matrix plugs into two 8-way socket strips and covers its section's four 3.0 mm
mounting holes. The FC-16 photo in the MD_MAX72XX library's documentation, scaled
on the matrix pads (24.0 x 17.78 mm),
gives the holes, to about 0.5 mm. Sellers give the module 13 to 15 mm of height,
which leaves about 3.4 mm for the strips.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z, fuse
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

_GREEN = plastic("#1E6B3A")
_BLACK = plastic("#1A1A1A")


def _strips():
    top = BOARD_Z + PCB_T
    long, wide, tall = STRIP
    strips = [box(c, y, top + tall / 2.0, long, wide, tall) for c in MODULES for y in (-STRIP_Y, STRIP_Y)]
    return paint(fuse(strips), "strips", _BLACK)


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
    return paint(pcb, "pcb", _GREEN)


def max7219_matrix_4in1_shape():
    return bd.Compound(children=[_board(), _strips()], label="max7219_matrix_4in1")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(max7219_matrix_4in1_shape(), "max7219-matrix-4in1", None, Path(sys.argv[1]))
