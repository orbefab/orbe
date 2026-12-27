# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Pro Mini's bare board: the PCB and the legend at its programming end.

Part frame: the seated frame. z = 0 is the underside of the side rows'
plastic, so the board's underside is at z = BOARD_Z and its top at
BOARD_Z + PCB_T. The PCB is centred on the origin, the programming header
toward -X, component side +Z. Every part on it is its own model, placed by
the board's layout. The board has no leads of its own.

SparkFun's board is 17.78 x 33.02, its side rows 15.24 apart.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box
from cad.header import PLASTIC
from cad.mark import text

PCB_L = 33.02
PCB_W = 17.78
PCB_T = 1.6  # verify
BOARD_Z = PLASTIC
SILK_T = 0.06
LEGEND_SIZE = 1.0
# The colours of the adapter's end wires, which say which way round it plugs in.
LEGEND = (("GRN", -12.0, 7.0), ("BLK", -12.0, -5.9))

_RED = plastic("#A8231F")
_WHITE = plastic("#F4F1E8")


def _silk(word, x, y):
    mark = text(x, y, BOARD_Z + PCB_T - 0.01, word, LEGEND_SIZE, rotation=0, thickness=SILK_T)
    return paint(mark, "silk-" + word.lower(), _WHITE)


def pro_mini_board_shape():
    pcb = paint(box(0, 0, BOARD_Z + PCB_T / 2.0, PCB_L, PCB_W, PCB_T), "pcb", _RED)
    return bd.Compound(children=[pcb, *(_silk(*row) for row in LEGEND)], label="pro_mini_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(pro_mini_board_shape(), "pro-mini-board", None, Path(sys.argv[1]))
