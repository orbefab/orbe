# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Nano clone's bare board: the PCB, its mounting holes, the printed names and the solder.

Part frame: the Nano's seated frame. z = 0 is the header plastic's
underside, so the board's underside is at z = NANO_BOARD_Z and its top at
NANO_BOARD_Z + NANO_PCB_T. The PCB is centred on the origin, USB toward -X,
component side +Z. Every part on it is its own model, placed by the board's
layout. The board has no leads of its own.

Sizes from the Arduino Nano A000005 datasheet, page 11 (2020/11/19): the
board 18 × 43.2 × 1.6, the header rows 15.24 apart. The mini-USB shell
makes the outline 45 mm overall; that shell is the usb-mini-b part.

The names and their places are read off two photos of this clone from the top:
Proto Supplies' Nano V3.0 page, and "Clone-Arduino-nano.jpg" on Wikimedia
Commons. Both print the names inside the pin rows. The +Y row reads from the
board's other side, as on the Proto Supplies board, whose wording this uses.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines

NANO_PCB_W = 18.0  # A000005, page 11
NANO_PCB_L = 43.2  # A000005, page 11
NANO_PCB_T = 1.6  # A000005, page 11
NANO_BOARD_Z = PLASTIC
NANO_HOLE_D = 1.52  # verify
NANO_HOLE_INSET = 1.29  # verify
NANO_ROW_Y = 7.62
# Both rows from the USB end.
NANO_NAMES = {
    -1.0: ("D13", "3V3", "REF", "A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7", "5V", "RST", "GND", "VIN"),
    1.0: ("D12", "D11", "D10", "D9", "D8", "D7", "D6", "D5", "D4", "D3", "D2", "GND", "RST", "RX0", "TX1"),
}
NANO_NAME_IN = 1.5  # a name's centre, in from its pin
NANO_NAME_SIZE = 0.9
NANO_NAME_FIT = 1.95  # leaves a gap between two names of three letters
NANO_LEDS = (("L", -3.3), ("POW", -1.1), ("TX", 1.1), ("RX", 3.3))
NANO_LED_NAME_X = 14.0
NANO_ICSP_1 = (19.67, -3.5)  # the 1 beside the ICSP header's pin 1, read from the board's other end

_BLUE = plastic("#164E86")
_WHITE = plastic("#F4F1E8")


def _board():
    z0, thick = NANO_BOARD_Z, NANO_PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, NANO_PCB_L, NANO_PCB_W, thick)
    hx = NANO_PCB_L / 2.0 - NANO_HOLE_INSET
    hy = NANO_PCB_W / 2.0 - NANO_HOLE_INSET
    for sx in (-1.0, 1.0):
        for sy in (-1.0, 1.0):
            pcb -= cyl_z(sx * hx, sy * hy, z0 - 0.4, z0 + thick + 0.4, NANO_HOLE_D / 2.0)
    return paint(pcb, "pcb", _BLUE)


def nano_board_shape():
    top = NANO_BOARD_Z + NANO_PCB_T
    names, joints = [], []
    for side, row in NANO_NAMES.items():
        for k, name in enumerate(row):
            x, y = (k - 7) * PITCH, side * NANO_ROW_Y
            joints += solder(x, y, top)
            turn = 180.0 if side > 0 else 0.0
            names += lines(x, y - side * NANO_NAME_IN, top, name, NANO_NAME_SIZE, turn, fit=NANO_NAME_FIT)
    for name, y in NANO_LEDS:
        names += lines(NANO_LED_NAME_X, y, top, name, NANO_NAME_SIZE)
    names += lines(*NANO_ICSP_1, top, "1", NANO_NAME_SIZE, 90.0)
    children = [_board(), paint(bd.Compound(names), "names", _WHITE), paint(bd.Compound(joints), "solder", SOLDER)]
    return bd.Compound(children=children, label="nano_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(nano_board_shape(), "nano-board", None, Path(sys.argv[1]))
