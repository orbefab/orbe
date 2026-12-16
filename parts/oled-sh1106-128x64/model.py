# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The common 1.3 inch SH1106 OLED module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline is
the module PCB size in the LCDWiki MC130GX user manual, 35.40 x 33.50 mm,
centred on the origin, the header edge at +Y. The manual gives no drawing, so
the long side runs across, where the 34.5 mm panel needs it. The panel, the
header and the parts on the back are their own models.

No drawing places the holes, so each sits 2.0 mm in from its corner's edges.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import PLASTIC

BOARD_W = 35.40  # LCDWiki MC130GX user manual, module PCB size
BOARD_H = 33.50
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


def oled_sh1106_128x64_shape():
    return bd.Compound(children=[_board()], label="oled_sh1106_128x64")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(oled_sh1106_128x64_shape(), "oled-sh1106-128x64", None, Path(sys.argv[1]))
