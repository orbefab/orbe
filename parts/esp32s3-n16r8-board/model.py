# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The ESP32-S3 N16R8 board with two USB-C sockets, the bare board and its printed names.

Part frame: centred on the origin, component side +Z, the long axis along Y
and the antenna end at +Y. z = 0 is the header plastic's underside, so the
board's underside is at z = BOARD_Z and its top at BOARD_Z + BOARD_T. The
board has no leads of its own. Every part on it is its own model, placed by
the part's layout.

espboards.dev gives the board as 57.15 x 27.94 mm. Its thickness and the
places of the printed names are not from a drawing.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box
from cad.header import PLASTIC
from cad.mark import text

BOARD_X = 27.94
BOARD_Y = 57.15
BOARD_T = 1.6  # verify
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside
SILK_T = 0.06
LEGEND = (  # word, x, y, size, rotation
    ("RST", 8.6, 4.9, 1.2, 270),
    ("BOOT", 8.6, -0.3, 1.2, 270),
    ("RGB", -0.3, -8.4, 0.9, 0),
    ("IN-OUT", -10.0, -12.4, 0.8, 90),
)

_MASK = plastic("#1A1A1A")
_WHITE = plastic("#F4F1E8")


def _silk(word, x, y, size, rotation):
    mark = text(x, y, BOARD_Z + BOARD_T - 0.01, word, size, rotation=rotation, thickness=SILK_T)
    return paint(mark, "silk-" + word.lower(), _WHITE)


def esp32s3_n16r8_board_shape():
    pcb = paint(box(0, 0, BOARD_Z + BOARD_T / 2.0, BOARD_X, BOARD_Y, BOARD_T), "pcb", _MASK)
    return bd.Compound(children=[pcb, *(_silk(*row) for row in LEGEND)], label="esp32s3_n16r8_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(esp32s3_n16r8_board_shape(), "esp32s3-n16r8-board", None, Path(sys.argv[1]))
