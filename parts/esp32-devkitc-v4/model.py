# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""ESP32-DevKitC V4, the bare board and its printed labels.

Part frame: centred on the origin, component side +Z, the long axis along
Y and the antenna end at +Y. z = 0 is the header plastic's underside, so
the board's underside is at z = BOARD_Z and its top at BOARD_Z + BOARD_T.
The board has no leads of its own. Every part on it is its own model,
placed by the part's layout.

The V4 dimension drawing gives the outline, 27.94 x 48.26 with its corners
cut 1.0 mm, and the header rows. It does not state the PCB's thickness, and
1.6 mm is not a measurement from it. The user guide's photo shows a black
mask, white print, solder joints on the component face, and each pin's name
beside it on the inside of its row. The names read from the board's sides,
J2's toward the USB end and J3's toward the antenna.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.header import PITCH, PLASTIC
from cad.mark import print_face

BOARD_X = 27.94
BOARD_Y = 48.26
CORNER = 1.0
BOARD_T = 1.6  # the drawing does not state this
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside

# The header rows of the part's layout: x, and the middle of the 19 pins along y.
J2_X, J3_X, ROW_Y = -12.725, 12.675, 0.02
J2 = "3V3 EN VP VN 34 35 32 33 25 26 27 14 12 GND 13 D2 D3 CMD 5V".split()
J3 = "GND 23 22 TX RX 21 GND 19 18 5 17 16 4 0 2 15 D1 D0 CLK".split()
LABEL_IN = 1.75  # from a pin's centre to its name's, off the photo
LABEL_SIZE = 1.1  # verify
BUTTONS = (("EN", -7.9, -16.0), ("Boot", 7.9, -16.0))  # off the photo
BUTTON_SIZE = 1.3  # verify
LIFT = 0.02

_MASK = plastic("#1A1A1A")
_SILK = plastic("#F4F1E8")


def _labels():
    top = BOARD_Z + BOARD_T + LIFT
    words = [(word, x, y, 0.0, BUTTON_SIZE) for word, x, y in BUTTONS]
    for names, x, turn in ((J2, J2_X + LABEL_IN, 270.0), (J3, J3_X - LABEL_IN, 90.0)):
        for index, word in enumerate(names):
            y = ROW_Y + ((len(names) - 1) / 2.0 - index) * PITCH
            words.append((word, x, y, turn, LABEL_SIZE))
    return [
        paint(print_face(x, y, top, word, size, rotation=turn), f"silk-{n}", _SILK)
        for n, (word, x, y, turn, size) in enumerate(words)
    ]


def esp32_devkitc_v4_shape():
    pcb = bd.Pos(0, 0, BOARD_Z + BOARD_T / 2.0) * bd.Box(BOARD_X, BOARD_Y, BOARD_T)
    pcb = bd.chamfer(pcb.edges().filter_by(bd.Axis.Z), CORNER)
    return bd.Compound(children=[paint(pcb, "pcb", _MASK), *_labels()], label="esp32_devkitc_v4")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(esp32_devkitc_v4_shape(), "esp32-devkitc-v4", None, Path(sys.argv[1]))
