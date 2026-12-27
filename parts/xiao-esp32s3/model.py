# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Seeed Studio XIAO ESP32S3, the bare board with its can, antenna socket and camera connector.

Part frame: centred on the origin, component side +Z, the USB-C socket's edge
at +Y. z = 0 is the header plastic's underside, so the board's underside is at
z = BOARD_Z and its top at BOARD_Z + BOARD_T. The board has no leads of its
own. Every other part on it is its own model, placed by the part's layout.

The outline, 17.78 x 21.14 with 1.9 corners, the thickness and the places of
the antenna socket and the camera connector are Seeed's board file, v1.4. The
can's size is read off Seeed's pinout picture, and its height is a guess.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, nickel, plastic
from cad.geom import box, cyl_z
from cad.header import PLASTIC
from cad.mark import text

BOARD_X = 17.78
BOARD_Y = 21.135
BOARD_T = 1.6
CORNER = 1.9
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside
TOP = BOARD_Z + BOARD_T
CAN = (12.3, 10.4, 1.6)  # verify the height
CAN_Y = -1.6
WALL = 0.15  # verify
ANTENNA = (-4.85, -8.84)
CAMERA = (2.16, -8.84)
CHARGE_LED = (-5.84, 6.71)
SILK_T = 0.06
LEGEND = (("R", -8.0, 9.0), ("B", 7.25, 9.0))

_MASK = plastic("#1A1A1A")
_WHITE = plastic("#F4F1E8")
_CAN = nickel("#C9CCD0")
_GOLD = gold()


def _board():
    outline = bd.RectangleRounded(BOARD_X, BOARD_Y, CORNER)
    return bd.extrude(bd.Pos(0, 0, BOARD_Z) * outline, amount=BOARD_T)


def _can():
    x, y, z = CAN
    outside = box(0, CAN_Y, TOP + z / 2.0, x, y, z)
    return outside - box(0, CAN_Y, TOP + (z - WALL) / 2.0, x - 2 * WALL, y - 2 * WALL, z - WALL)


def _silk(word, x, y):
    return paint(text(x, y, TOP - 0.01, word, 1.0, thickness=SILK_T), "silk-" + word.lower(), _WHITE)


def xiao_esp32s3_shape():
    ax, ay = ANTENNA
    cx, cy = CAMERA
    lx, ly = CHARGE_LED
    ring = cyl_z(ax, ay, TOP + 0.35, TOP + 1.25, 1.0) - cyl_z(ax, ay, TOP + 0.5, TOP + 1.3, 0.8)
    children = [
        paint(_board(), "pcb", _MASK),
        paint(_can(), "can", _CAN),
        paint(box(ax, ay, TOP + 0.175, 2.6, 2.6, 0.35), "antenna-base", _WHITE),
        paint(ring, "antenna-ring", _GOLD),
        paint(cyl_z(ax, ay, TOP + 0.35, TOP + 1.0, 0.2), "antenna-pin", _GOLD),
        paint(box(cx, cy, TOP + 0.4, 7.5, 2.4, 0.8), "camera-connector", _MASK),
        paint(box(lx, ly, TOP + 0.25, 1.0, 0.5, 0.5), "charge-led", _WHITE),
        *(_silk(*row) for row in LEGEND),
    ]
    return bd.Compound(children=children, label="xiao_esp32s3")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(xiao_esp32s3_shape(), "xiao-esp32s3", None, Path(sys.argv[1]))
