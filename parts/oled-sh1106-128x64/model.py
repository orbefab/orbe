# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Waveshare 1.3inch OLED (B), an SH1106 module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline is
the Waveshare size drawing, 40.50 x 37.50 mm, centred on the origin, the
header edge at +Y. The panel and the header are their own models.

The drawing puts the four holes 2.50 mm in from each edge, 35.50 mm apart
across and 32.50 mm apart down, and rounds the corners to 1.5 mm. It gives
no hole size.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import PLASTIC

BOARD_W = 40.50  # Waveshare 1.3inch OLED (B) size drawing
BOARD_H = 37.50
PCB_T = 1.6  # verify
BOARD_Z = PLASTIC
HOLE_D = 3.0  # verify
HOLE_IN = 2.50
HOLES = tuple((sx * (BOARD_W / 2.0 - HOLE_IN), sy * (BOARD_H / 2.0 - HOLE_IN)) for sx in (-1, 1) for sy in (-1, 1))

_BLUE = plastic("#1D4E9E")


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
    return paint(pcb, "pcb", _BLUE)


def oled_sh1106_128x64_shape():
    return bd.Compound(children=[_board()], label="oled_sh1106_128x64")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(oled_sh1106_128x64_shape(), "oled-sh1106-128x64", None, Path(sys.argv[1]))
