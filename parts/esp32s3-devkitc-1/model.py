# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""ESP32-S3-DevKitC-1 v1.1: the bare board, its printed names and the solder at its pins.

Part frame: centred on the origin, component side +Z, the long axis along
Y and the antenna end at +Y. z = 0 is the header plastic's underside, so
the board's underside is at z = BOARD_Z and its top at BOARD_Z + BOARD_T.
The board has no leads of its own. Every part on it is its own model,
placed by the part's layout.

DXF_ESP32-S3-DevKitC-1_V1.1_20220429: the outline polyline runs from
x = 0 to 25.40 and y = 0 to 62.865, with 0.5 mm corner arcs. The printed
callouts say 25.40 mm and 62.74 mm. This box is the polyline's bounding
rectangle, so the placed parts share that frame, and the corners are
square. The drawing does not state the PCB thickness, and 1.6 mm is not a
measurement from it. The sheet does not name a solder-mask colour. The
photos in the v1.1 user guide show a black mask, so the PCB is plastic.
Those photos, and the Espressif devkits catalog photo, show solder joints
on the component face and the header plastic under the board.

PCB_ESP32-S3-DevKitC-1_V1.1_20220429, page 3, draws the print. Each pin's name
sits on the pin's column, half a pitch toward the USB end from it. The other
names are measured off that page to 0.1 mm. UART and USB sit 3 mm further in
than drawn, beside the tails of this model's sockets, which reach further back
than the drawing's. The small parts' own numbers are left out.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines

BOARD_X = 25.40  # the outline polyline, and the printed 25.40 mm callout
BOARD_Y = 62.865  # the outline polyline. The printed callout says 62.74 mm
BOARD_T = 1.6  # the drawing does not state this
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside
ROW_X = 11.43
ROW_Y = 29.8675  # pin 1 of both rows
J1 = "3V3 3V3 RST 4 5 6 7 15 16 17 18 8 3 46 9 10 11 12 13 14 5V G".split()
J3 = "G TX RX 1 2 42 41 40 39 38 37 36 35 0 45 48 47 21 20 19 G G".split()
NAME_SIZE = 0.85
WORDS = (  # x, y, word, size
    (-5.2, -15.2, "BOOT", 1.0),
    (5.1, -15.2, "RESET", 1.0),
    (-3.4, -24.3, "UART", 1.0),
    (3.6, -24.3, "USB", 1.0),
    (-4.1, 0.7, "RGB@IO38", 0.8),
)
_MASK = plastic("#1A1A1A")
_WHITE = plastic("#F4F1E8")


def esp32s3_devkitc_1_shape():
    pcb = paint(box(0, 0, BOARD_Z + BOARD_T / 2.0, BOARD_X, BOARD_Y, BOARD_T), "pcb", _MASK)
    top = BOARD_Z + BOARD_T
    names, joints = [], []
    for x, row in ((-ROW_X, J1), (ROW_X, J3)):
        for k, name in enumerate(row):
            y = ROW_Y - k * PITCH
            joints += solder(x, y, top)
            names += lines(x, y - PITCH / 2.0, top, name, NAME_SIZE, fit=2.1)
    for x, y, word, size in WORDS:
        names += lines(x, y, top, word, size)
    children = [pcb, paint(bd.Compound(names), "names", _WHITE), paint(bd.Compound(joints), "solder", SOLDER)]
    return bd.Compound(children=children, label="esp32s3_devkitc_1")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(esp32s3_devkitc_1_shape(), "esp32s3-devkitc-1", None, Path(sys.argv[1]))
