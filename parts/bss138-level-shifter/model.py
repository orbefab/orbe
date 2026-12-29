# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""SparkFun BOB-12009 style BSS138 level shifter: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is the Eagle board, 15.24 x 12.7 mm, centred on the origin, length along
X. The transistors, the resistors and the two headers are their own models.

The names and lines are the Eagle board's silkscreen: each hole's name on both faces, and
"Level Converter" underneath.

The product page lists 16.05 x 13.33 mm overall. That includes the
headers past the Eagle outline.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import gold, plastic
from cad.geom import box
from cad.header import PLASTIC

BOARD_L = 15.24  # Eagle dimension, Logic_Level_Bidirectional.brd
BOARD_W = 12.7
PCB_T = 1.6
BOARD_Z = PLASTIC

PITCH = 2.54
# Each row's names from -X to +X: the high side's holes, then the low side's.
HIGH = ("HV1", "HV2", "HV", "GND", "HV3", "HV4")
LOW = ("LV1", "LV2", "LV", "GND", "LV3", "LV4")
ROW_Y = 5.08  # the holes
NAME_Y = 3.6  # the top print, between the resistors and the holes
BACK_Y = 3.2  # the print underneath, inboard of the header plastic

_MASK = plastic("#123C73")
_WHITE = plastic("#E6E8EA")
_GOLD = gold()


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_L, BOARD_W, thick)
    return paint(pcb, "pcb", _MASK)


def _print():
    top, back, rings = [], [], []
    for k in range(6):
        x = (k - 2.5) * PITCH
        for names, side in ((HIGH, 1), (LOW, -1)):
            top += mark.lines(x, side * NAME_Y, BOARD_Z + PCB_T, names[k], 0.76, fit=2.1)
            back += mark.lines(-x, side * BACK_Y, 0.0, names[k], 0.76, fit=2.1)
            rings.extend(board.ring(x, side * ROW_Y, BOARD_Z + PCB_T + mark.PRINT_T, 0.5, 0.85, 12))
    back += mark.lines(0.0, 0.6, 0.0, "Level", 0.8)
    back += mark.lines(0.0, -0.8, 0.0, "Converter", 0.8)
    for x in (-2.54, 2.54):  # the lines that part the channels
        back += [board.rect(x, 3.0, mark.PRINT_T, 0.25, 2.4), board.rect(x, -2.8, mark.PRINT_T, 0.25, 2.8)]
    return [
        paint(bd.Compound(top), "print", _WHITE),
        paint(bd.Compound(rings), "pads", _GOLD),
        paint(board.under(back, BOARD_Z), "back-print", _WHITE),
    ]


def bss138_level_shifter_shape():
    return bd.Compound(children=[_board(), *_print()], label="bss138_level_shifter")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        bss138_level_shifter_shape(),
        "bss138-level-shifter",
        None,
        Path(sys.argv[1]),
    )
