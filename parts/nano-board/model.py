# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Nano clone's bare board: the PCB, its holes and pads, copper, solder, print and the codes on its parts.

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

The square pads at TX1 and VIN, the pads under the parts, the "102" on the four
resistors by the lights and the underside are Proto Supplies' two photos. The
copper's runs and the drill dots are drawn after them, not traced.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.board import disc, rect, ring, under
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines, strokes, track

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

# The two-ended parts where part.jsonc puts them: x, y, turn, the pads' half spacing and size.
_0603 = (0.82, 0.55, 1.0)
_SOD123 = (1.35, 0.9, 1.6)
_3216 = (1.5, 0.9, 1.5)
NANO_TOP_CHIPS = tuple((x, y, 0, _0603) for x in (8.5, 11.3) for y in (-3.3, -1.1, 1.1, 3.3))
NANO_UNDER_CHIPS = (
    (-18.0, 6.55, 0, _0603),
    (-18.2, -6.55, 0, _0603),
    (-2.86, 2.6, 0, _0603),
    (-2.86, 1.08, 0, _0603),
    (-2.86, -0.95, 0, _0603),
    (7.3, 5.15, 90, _0603),
    (13.6, -4.6, 0, _0603),
    (-14.6, -4.4, 0, _SOD123),
    (-14.3, 4.7, 0, _3216),
    (-6.2, -5.5, 90, _3216),
    (10.7, -3.3, 0, _3216),
)
NANO_CODE_Z = 0.49  # just proud of a 0603 resistor's top
# The ICSP block's six joints under the board, round where part.jsonc puts it.
NANO_ICSP_JOINTS = tuple((18.4 + dx, 0.9 + dy) for dx in (-1.27, 1.27) for dy in (-2.54, 0.0, 2.54))

# Copper that shows through the paint, from the chip to the pins and among the parts.
NANO_TRACES = (
    ((-9.6, -2.0), (-12.0, -4.4), (-15.2, -4.4), (-16.9, -6.1), (-17.78, -7.6)),
    ((-8.6, -3.1), (-10.6, -5.1), (-12.4, -5.1), (-12.7, -5.4), (-12.7, -7.6)),
    ((-8.0, -3.7), (-9.6, -5.3), (-10.16, -5.9), (-10.16, -7.6)),
    ((-7.4, -4.3), (-7.62, -5.0), (-7.62, -7.6)),
    ((-4.7, -4.3), (-5.08, -5.0), (-5.08, -7.6)),
    ((-4.0, -3.7), (-2.54, -5.2), (-2.54, -7.6)),
    ((-3.4, -3.1), (-1.0, -5.0), (0.0, -5.4), (0.0, -7.6)),
    ((-2.8, -2.4), (0.4, -2.4), (2.54, -4.6), (2.54, -7.6)),
    ((-2.3, -1.8), (1.6, -1.8), (5.08, -5.2), (5.08, -7.6)),
    ((-9.6, 2.0), (-11.4, 3.8), (-12.7, 5.2), (-12.7, 7.6)),
    ((-8.6, 3.1), (-9.6, 4.1), (-10.16, 5.0), (-10.16, 7.6)),
    ((-7.4, 4.3), (-7.62, 5.0), (-7.62, 7.6)),
    ((-4.7, 4.3), (-5.08, 5.0), (-5.08, 7.6)),
    ((-4.0, 3.7), (-2.54, 5.2), (-2.54, 7.6)),
    ((-3.4, 3.1), (-1.6, 4.9), (-0.4, 5.6), (0.0, 7.6)),
    ((2.0, 2.0), (2.54, 3.4), (2.54, 7.6)),
    ((3.4, 2.9), (5.08, 4.6), (5.08, 7.6)),
    ((9.4, -3.3), (10.3, -3.3)),
    ((9.4, -1.1), (10.3, -1.1)),
    ((9.4, 1.1), (10.3, 1.1)),
    ((9.4, 3.3), (10.3, 3.3)),
    ((12.2, -3.3), (13.4, -3.3), (15.24, -5.2), (15.24, -7.6)),
    ((12.2, -1.1), (14.2, -1.1), (16.0, -2.9), (17.8, -4.7), (17.78, -7.6)),
    ((7.6, 3.3), (6.8, 4.1), (6.8, 5.6), (7.62, 6.6), (7.62, 7.6)),
    ((-15.4, 1.6), (-13.4, 1.6), (-11.2, 0.6), (-9.8, 0.6)),
    ((-15.4, -0.8), (-13.0, -0.8), (-11.8, -0.4), (-9.8, -0.4)),
)
NANO_VIAS = (
    (-13.9, 2.9),
    (-13.4, -2.6),
    (-11.9, 2.2),
    (-11.6, -2.7),
    (-0.9, 3.6),
    (-1.4, -0.4),
    (0.2, 0.9),
    (1.0, -4.0),
    (1.4, -0.4),
    (6.6, -4.4),
    (6.7, 1.9),
    (7.0, -1.9),
    (13.1, 0.0),
    (13.4, 4.5),
    (13.0, -5.3),
)

_BLUE = plastic("#164E86")
_COPPER = plastic("#22639F")
_DRILL = plastic("#0B2A49")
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


def _pads(chips, z, mirror=1.0):
    """The tin pads of `chips`, seen from the side they are on."""
    pads = []
    for x, y, turn, (half, long, wide) in chips:
        dx, dy = (0.0, half) if turn else (half, 0.0)
        pads += [rect(mirror * x + side * dx, y + side * dy, z, long, wide, turn) for side in (-1.0, 1.0)]
    return pads


def _top():
    """The faces on the component side, by what they are."""
    top = NANO_BOARD_Z + NANO_PCB_T
    pad_z, print_z = top + 0.03, top + 0.04
    names, joints, pads = [], [], _pads(NANO_TOP_CHIPS, pad_z)
    for side, row in NANO_NAMES.items():
        for k, name in enumerate(row):
            x, y = (k - 7) * PITCH, side * NANO_ROW_Y
            joints += solder(x, y, top)
            pads += [rect(x, y, pad_z, 1.75, 1.75)] if name in ("TX1", "VIN") else ring(x, y, pad_z, 0.6, 0.95)
            turn = 180.0 if side > 0 else 0.0
            names += lines(x, y - side * NANO_NAME_IN, print_z, name, NANO_NAME_SIZE, turn, fit=NANO_NAME_FIT)
    for name, y in NANO_LEDS:
        names += lines(NANO_LED_NAME_X, y, print_z, name, NANO_NAME_SIZE)
    names += lines(*NANO_ICSP_1, print_z, "1", NANO_NAME_SIZE, 90.0)
    for y in (-3.3, -1.1, 1.1, 3.3):
        names += strokes(8.5, y, top + NANO_CODE_Z, "102", 0.48)
    # The USB socket's four tabs, the reset button's four legs and the chip's thirty-two.
    pads += [rect(x, side * 4.45, pad_z, 2.6, 1.5) for x in (-21.6, -16.4) for side in (-1.0, 1.0)]
    pads += [rect(4.76 + sx * 1.1, sy * 2.75, pad_z, 1.0, 1.1) for sx in (-1, 1) for sy in (-1, 1)]
    for edge in range(4):
        turn = 45.0 + 90.0 * edge
        for k in range(8):
            spot = bd.Vector(-4.55, (k - 3.5) * 0.8, 0).rotate(bd.Axis.Z, turn)
            pads.append(rect(-6.03 + spot.X, spot.Y, pad_z, 0.7, 0.42, turn))
    hx = NANO_PCB_L / 2.0 - NANO_HOLE_INSET
    hy = NANO_PCB_W / 2.0 - NANO_HOLE_INSET
    for sx in (-1.0, 1.0):
        for sy in (-1.0, 1.0):
            pads += ring(sx * hx, sy * hy, pad_z, NANO_HOLE_D / 2.0, NANO_HOLE_D / 2.0 + 0.3)
    return names, joints, pads


def _underside():
    """The pads, joints and codes underneath, drawn as they are seen, the USB socket on the right."""
    pads = _pads(NANO_UNDER_CHIPS, 0.03, -1.0)
    # The USB serial chip's sixteen legs and the regulator's four.
    pads += [rect(10.48 + (k - 3.5) * 1.27, side * 2.9, 0.03, 0.6, 1.1) for side in (-1, 1) for k in range(8)]
    pads += [rect(-11.4 + 2.45, 2.3, 0.03, 2.4, 3.7)]
    pads += [rect(-11.4 - 2.15, 2.3 + dy, 0.03, 1.4, 0.95) for dy in (-2.3, 0.0, 2.3)]
    joints = []
    for x, y in NANO_ICSP_JOINTS:
        pads += ring(-x, y, 0.03, 0.6, 0.95)
        joints += solder(-x, y, 0.0)
    codes = []
    for x, y, turn, word in ((-2.86, 2.6, 0, "102"), (-2.86, 1.08, 0, "102"), (7.3, 5.15, 90, "103")):
        codes += strokes(-x, y, NANO_CODE_Z, word, 0.48, turn)
    return pads, joints, codes


def nano_board_shape():
    top = NANO_BOARD_Z + NANO_PCB_T
    names, joints, pads = _top()
    under_pads, under_joints, under_codes = _underside()
    copper = [f for run in NANO_TRACES for f in track(run, top, 0.3)]
    drills = []
    for x, y in NANO_VIAS:
        copper += ring(x, y, top + 0.02, 0.17, 0.42, 8)
        drills.append(disc(x, y, top + 0.02, 0.17))
    for run in NANO_TRACES[:17]:  # the same runs show underneath, mirrored by the turn
        copper.append(under(track([(-x, y) for x, y in run], 0.0, 0.3), NANO_BOARD_Z))
    children = [
        _board(),
        paint(bd.Compound(copper), "copper", _COPPER),
        paint(bd.Compound(drills), "drills", _DRILL),
        paint(bd.Compound([*names, under(under_codes, NANO_BOARD_Z)]), "names", _WHITE),
        paint(bd.Compound([*joints, *pads, under([*under_pads, *under_joints], NANO_BOARD_Z)]), "solder", SOLDER),
    ]
    return bd.Compound(children=children, label="nano_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(nano_board_shape(), "nano-board", None, Path(sys.argv[1]))
