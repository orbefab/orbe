# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Waveshare 1.3inch LCD Module, a 240 x 240 ST7789 module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline is
the wiki's 45 x 31 mm, here 31 mm across and 45 mm down, centred on the
origin, the header edge at -Y. The panel and the header are their own models.

The wiki gives no hole positions or sizes, so the four holes are this
model's own (# verify).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import PLASTIC

BOARD_W = 31.0  # Waveshare 1.3inch LCD Module wiki, dimension 45 x 31 mm
BOARD_H = 45.0
PCB_T = 1.6  # verify
BOARD_Z = PLASTIC
HOLE_D = 2.0  # verify
HOLE_IN = 2.0  # verify
HOLES = tuple((sx * (BOARD_W / 2.0 - HOLE_IN), sy * (BOARD_H / 2.0 - HOLE_IN)) for sx in (-1, 1) for sy in (-1, 1))

_BLUE = plastic("#1D4E9E")


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
    return paint(pcb, "pcb", _BLUE)


def lcd_st7789_240x240_shape():
    return bd.Compound(children=[_board()], label="lcd_st7789_240x240")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(lcd_st7789_240x240_shape(), "lcd-st7789-240x240", None, Path(sys.argv[1]))
