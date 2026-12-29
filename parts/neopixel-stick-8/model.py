# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Adafruit NeoPixel Stick, product 1426: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is the published Eagle board, 50.80 x 10.16 mm, centred on the origin,
length along X. The pixels and the 1x3 header are their own models.

The product page gives 51.10 x 10.22 x 3.19 mm overall. That height is
the board and its LEDs, with no through-hole header. The Eagle outline
is the board itself. Two 2.0 mm holes sit on the drawing, at Eagle
(12.700, 8.128) and (38.100, 8.128) with the origin at a corner.

The capacitors and the resistor on the LED side, the four solder pads at each end and the names
underneath sit where the same board file has them. The real board prints no name on the LED
side. The chip in each LED's window is drawn here, over the pixel's lens, and placed by eye
(`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import gold, plastic
from cad.geom import box, cyl_z
from cad.header import PLASTIC, SOLDER, solder

BOARD_L = 50.800  # Eagle outline, Adafruit NeoPixel 8 Stick v2
BOARD_W = 10.160
PCB_T = 1.6
BOARD_Z = PLASTIC
# Eagle coordinates minus the board centre (25.4, 5.08).
HOLES = ((-12.7, 3.048), (12.7, 3.048))
HOLE_D = 2.0

PIXELS_X = tuple(-22.225 + 6.35 * k for k in range(8))  # as part.jsonc places them
PIXEL_Y, PIXEL_TOP = -1.27, PLASTIC + PCB_T + 1.95
CAPS_X = (-17.02, -8.51, -3.18, 3.18, 8.26, 16.64, 22.86)
CHIPS_Y = 3.3  # the capacitors' and the resistor's row
RESISTOR_X = -22.99
PAD_X = 24.3  # each end's four pads
ROWS = (-3.81, -1.27, 1.27, 3.81)
# Each end's names, pad by pad toward +Y.
IN_NAMES = ("GND", "5VDC", "DIN", "GND")
OUT_NAMES = ("GND", "5VDC", "DOUT", "GND")
HEADER_PINS = tuple((-24.003, -1.27 + k * 2.54) for k in (-1, 0, 1))

_BLACK = plastic("#141414")
_WHITE = plastic("#E6E8EA")
_CERAMIC = plastic("#B58A5A")
_RESISTOR = plastic("#2A2A2E")
_CHIP = plastic("#4A4238")
_GOLD = gold()


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_L, BOARD_W, thick)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
    return paint(pcb, "pcb", _BLACK)


def _chips():
    top = BOARD_Z + PCB_T
    caps = [box(x, CHIPS_Y, top + 0.4, 2.0, 1.25, 0.8) for x in CAPS_X]
    windows = [board.rect(x - 0.45, PIXEL_Y, PIXEL_TOP + 0.01, 0.75, 1.0) for x in PIXELS_X]
    dots = [(x + 0.55, PIXEL_Y + dy) for x in PIXELS_X for dy in (-0.42, 0.0, 0.42)]
    windows += [board.disc(x, y, PIXEL_TOP + 0.01, 0.14, 6) for x, y in dots]
    return [
        paint(bd.Compound(caps), "caps", _CERAMIC),
        paint(box(RESISTOR_X, CHIPS_Y, top + 0.25, 2.0, 1.25, 0.5), "r1", _RESISTOR),
        paint(bd.Compound(windows), "led-chips", _CHIP),
    ]


def _joints():
    top = BOARD_Z + PCB_T
    cones = [face for x, y in HEADER_PINS for face in solder(x, y, top)]
    return paint(bd.Compound(cones), "solder", SOLDER)


def _back():
    """The underside, drawn as someone sees it with the stick turned over left to right."""
    words = []
    for names, edge, start in ((IN_NAMES, 22.5, 1.0), (OUT_NAMES, -22.5, 0.0)):
        for y, name in zip(ROWS, names, strict=True):
            words += mark.lines(edge, y, 0.0, name, 1.3, start=start)
    title = mark.print_face(-5.0, -3.6, mark.PRINT_T, "High Density NeoPixel", 1.6)
    pads = [board.rect(x, y, 0.0, 1.8, 1.6) for x in (-PAD_X, PAD_X) for y in ROWS]
    rings = [face for x, y in HOLES for face in board.ring(x, y, 0.0, HOLE_D / 2.0, HOLE_D / 2.0 + 0.6, 10)]
    return [
        paint(board.under([*words, title], BOARD_Z), "back-print", _WHITE),
        paint(board.under(pads + rings, BOARD_Z - 0.01), "back-pads", _GOLD),
    ]


def neopixel_stick_8_shape():
    return bd.Compound(children=[_board(), *_chips(), _joints(), *_back()], label="neopixel_stick_8")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(neopixel_stick_8_shape(), "neopixel-stick-8", None, Path(sys.argv[1]))
