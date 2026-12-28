# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The ESP32-S3 N16R8 board with two USB-C sockets: the PCB, its pads, copper, solder and print
on both sides.

Part frame: centred on the origin, component side +Z, the long axis along Y
and the antenna end at +Y. z = 0 is the header plastic's underside, so the
board's underside is at z = BOARD_Z and its top at BOARD_Z + BOARD_T. The
board has no leads of its own. Every part on it is its own model, placed by
the part's layout.

The outline, 27.94 x 57.15, and the row spacing are VCC-GND Studio's drawing,
ESP32-S3-Metric.pdf in vcc-gnd/YD-ESP32-S3. The names and marks on top are
that drawing and VCC-GND's photo YD-ESP32-S3.PNG beside it, and match the one
on Renzo Mischianti's page. The underside is 3D Go's photo of a board marked
YD-ESP32-23 2022-V1.3. The thickness is a guess. Batch codes and logos are
left out.

The two bulk capacitors are tantalums on the board. The card places 0603
parts there, so they are drawn here over those. The photo marks the upper one
22 where the sheet gives 10 uF, so neither shows a value.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.board import disc, face, rect, ring, under
from cad.color import plastic
from cad.geom import box
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines, strokes, track

BOARD_X = 27.94
BOARD_Y = 57.15
BOARD_T = 1.6  # verify
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside
TOP = BOARD_Z + BOARD_T

ROW_X = 12.7
NAME_X = 11.15  # a name's middle beside its pin, on top
UNDER_NAME_X = 10.65  # and underneath, clear of the header plastic
NAME = 0.95
NAME_FIT = 2.0
# Both rows from the antenna end.
LEFT = ("3V3", "3V3", "RST", "4", "5", "6", "7", "15", "16", "17", "18", "8", "3", "46", "9", "10", "11", "12",
        "13", "14", "5Vin", "GND")  # fmt: skip
RIGHT = ("GND", "TX", "RX", "1", "2", "42", "41", "40", "39", "38", "37", "36", "35", "0", "45", "48", "47",
         "21", "20", "19", "GND", "GND")  # fmt: skip

# Where part.jsonc puts the small parts that stand along Y, and those along X: (x, y).
STOOD = (
    (-8.2, 7.4), (0.4, -5.05), (1.5, -5.05), (-9.5, 7.4), (-9.5, 5.2), (-8.2, 5.2), (1.2, -0.3),
    (1.2, 4.9), (3.4, -12.4), (3.0, -8.6), (5.6, -8.6), (8.2, -8.6), (4.3, -8.6), (6.9, -8.6), (9.5, -8.6),
)  # fmt: skip
DIODES = ((-2.6, -15.8), (-5.3, -15.8), (-8.0, -15.8))
TRANSISTORS = ((3.0, -5.05), (7.3, -5.05))
BUTTONS = ((4.9, -0.3), (4.9, 4.9))
TANTALUM = (3.2, 1.6, 1.6)
TANTALUMS = ((-4.6, 5.4), (-4.6, -5.3))
VIAS = (
    (-1.5, 3.2), (1.05, 3.2), (-2.3, 2.0), (9.6, 2.2), (-8.4, -3.3), (-1.0, -7.0), (9.4, -12.0), (1.2, -13.9),
    (0.2, -15.0), (2.4, -17.9), (6.0, -18.6), (-1.6, -18.9), (-9.6, -12.0), (9.2, 8.4), (-9.0, 8.6), (2.0, 7.9),
)  # fmt: skip
# Copper that shows through the paint.
TRACES = (
    ((-10.4, 19.0), (-9.6, 17.5), (-9.6, 9.6), (-7.9, 8.6)),
    ((-10.4, 16.5), (-9.95, 15.4), (-9.95, 2.0), (-8.6, 0.8), (-8.6, -6.6), (-9.9, -7.8)),
    ((10.4, 19.0), (9.6, 17.5), (9.6, 7.6), (10.0, 6.4), (10.0, -2.0), (9.0, -3.2)),
    ((10.4, -10.0), (9.9, -11.0), (9.9, -13.2), (10.4, -14.4)),
    ((-2.0, 9.0), (-2.0, 7.0), (0.4, 4.6), (0.4, 1.0), (2.0, -0.6), (2.0, -3.4)),
    ((1.0, -16.4), (2.6, -15.0), (4.4, -15.0)),
    ((1.0, -17.4), (3.0, -16.0), (4.4, -16.0)),
    ((-6.6, -19.0), (-4.0, -20.4), (-1.0, -20.4), (0.6, -18.8), (0.6, -13.4), (2.2, -11.8), (6.4, -11.8)),
    ((-9.8, -19.6), (-9.8, -21.2), (-10.4, -22.0)),
)

_MASK = plastic("#1A1A1A")
_COPPER = plastic("#2B2D30")
_DRILL = plastic("#08090A")
_WHITE = plastic("#F4F1E8")
_YELLOW = plastic("#D99A2B")
_BROWN = plastic("#7A4A12")
_CHIP_INK = plastic("#A9ADB3")


def _row_y(k):
    return (10.5 - k) * PITCH


def _frame(x, y, wide, high, z, stroke=0.14):
    a, b = wide / 2.0, high / 2.0
    corners = [(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)]
    return track(corners, z, stroke)


def _oval(x, y, z, long, wide):
    """A pad with flattened round ends, `long` along Y."""
    a, b, c = wide / 2.0, long / 2.0, wide * 0.3
    return face(
        [(x + a, y - b + c), (x + a, y + b - c), (x + a - c, y + b), (x - a + c, y + b),
         (x - a, y + b - c), (x - a, y - b + c), (x - a + c, y - b), (x + a - c, y - b)], z
    )  # fmt: skip


def _pads_under_parts():
    z = TOP + 0.02
    pads = [rect(x, y + side * 0.85, z, 0.95, 0.5) for x, y in STOOD for side in (-1, 1)]
    pads += [rect(x, y + side * 1.45, z, 1.3, 0.7) for x, y in DIODES for side in (-1, 1)]
    for x, y in TRANSISTORS:
        pads += [rect(x + dx, y + dy, z, 0.7, 0.8) for dx, dy in ((-0.475, -1.15), (0.475, -1.15), (0.0, 1.15))]
    pads += [rect(x + side * 2.75, y, z, 0.8, 1.3) for x, y in BUTTONS for side in (-1, 1)]
    pads += [rect(x + side * 1.55, y, z, 0.8, 1.5) for x, y in TANTALUMS for side in (-1, 1)]
    pads += [rect(-2.3, 0.0, z, 0.9, 3.4)]  # the regulator's tab
    pads += [rect(-7.0, k * 2.3, z, 1.2, 1.0) for k in (-1, 0, 1)]
    return pads


def _top():
    z = TOP + 0.02
    pads, joints, silk = [], [], []
    for side, row in ((-1.0, LEFT), (1.0, RIGHT)):
        for k, name in enumerate(row):
            x, y = side * ROW_X, _row_y(k)
            if k == 0:  # pin 1's pad is square, and the others are under their solder
                pads.append(rect(x, y, z - 0.01, 1.8, 1.8))
            joints += solder(x, y, z)
            silk += lines(side * NAME_X, y, z, name, NAME, 270.0 if side < 0 else 90.0, fit=NAME_FIT)
    silk += lines(8.65, 4.95, z, "RST", 1.2, 270.0)
    silk += lines(8.65, -0.45, z, "BOOT", 1.2, 270.0, fit=3.5)
    silk += lines(-0.5, -8.35, z, "RGB", 0.95)
    silk += lines(-9.8, -13.0, z, "IN-OUT", 0.85, 90.0, fit=3.0)
    silk += lines(-9.15, -8.8, z, "+", 1.2)
    for x, y in TANTALUMS:
        silk += _frame(x, y, 5.4, 3.2, TOP)
    for x in (3.0, 5.6, 8.2):
        silk += _frame(x, -8.6, 1.4, 3.2, TOP)
    silk += _frame(-0.5, -10.2, 1.4, 2.8, TOP)
    silk += _frame(-9.7, -15.95, 1.3, 2.7, TOP)
    silk += [disc(x, y, z, 0.42) for x, y in ((-7.8, 7.15), (-7.8, -18.6))]
    silk += [disc(x, y, z, 0.36) for x, y in ((-1.5, 4.0), (1.05, 4.0))]
    return pads, joints, silk


def _marks_on_parts():
    """The black parts' numbers, on top of each."""
    marks = []
    for x, y in TRANSISTORS:
        marks += strokes(x, y, TOP + 1.03, "J3Y", 0.55)
    marks += strokes(-4.0, 0.0, TOP + 1.68, "CJT1117B", 0.75, 270.0, fit=5.6)
    marks += strokes(-5.4, 0.0, TOP + 1.68, "3.3", 0.85, 270.0)
    marks += strokes(7.2, -14.6, TOP + 0.76, "343P", 0.9, 270.0)
    return marks


def _tantalums():
    """The two bulk capacitors: (yellow bodies, their tin ends, the stripe at each anode)."""
    long, wide, high = TANTALUM
    bodies, ends, stripes = [], [], []
    for x, y in TANTALUMS:
        bodies.append(box(x, y, TOP + high / 2.0, long, wide, high))
        ends += [box(x + side * 1.45, y, TOP + (high + 0.03) / 2.0, 0.34, wide * 0.92, high + 0.03) for side in (-1, 1)]
        stripes.append(rect(x - 0.75, y, TOP + high + 0.05, 0.3, wide * 0.8))
    return bodies, ends, stripes


def _underside():
    """Drawn as the underside is seen, so the GND row is on the left."""
    z = 0.02
    pads, silk = [], []
    for side, row, turn in ((-1.0, RIGHT, 270.0), (1.0, LEFT, 90.0)):
        for k, name in enumerate(row):
            silk += lines(side * UNDER_NAME_X, _row_y(k), z, name, NAME, turn, fit=NAME_FIT)
    silk += lines(0.1, 11.6, z, "YD-ESP32-23", 1.4, fit=12.4)
    silk += lines(0.1, 9.35, z, "2022-V1.3", 1.4, fit=9.6)
    silk += lines(6.4, -15.0, z, "USB-OTG", 1.0, 270.0, fit=5.6)
    silk += lines(-6.1, -26.6, z, "COM", 1.2)
    silk += lines(6.1, -26.6, z, "USB", 1.2)
    # The two sockets' solder slots, and the open pads of the USB power jumper.
    for x in (-9.4, -1.55, 1.75, 9.5):
        pads += [_oval(x, -21.4, z, 2.4, 1.25), _oval(x, -25.6, z, 1.9, 1.2)]
    pads += [face([(4.45, -14.55), (5.45, -14.55), (5.45, -15.25), (4.95, -15.75), (4.45, -15.25)], z)]
    pads += [face([(4.45, -16.9), (4.45, -15.55), (4.95, -16.05), (5.45, -15.55), (5.45, -16.9)], z)]
    return pads, silk


def esp32s3_n16r8_board_shape():
    pcb = paint(box(0, 0, BOARD_Z + BOARD_T / 2.0, BOARD_X, BOARD_Y, BOARD_T), "pcb", _MASK)
    copper = [f for run in TRACES for f in track(run, TOP, 0.34)]
    drills = []
    for x, y in VIAS:
        copper += ring(x, y, TOP + 0.02, 0.18, 0.45, 8)
        drills.append(disc(x, y, TOP + 0.02, 0.18))
    pads, joints, silk = _top()
    u_pads, u_silk = _underside()
    bodies, ends, stripes = _tantalums()
    children = [
        pcb,
        paint(bd.Compound(copper), "copper", _COPPER),
        paint(bd.Compound(drills), "holes", _DRILL),
        paint(bd.Compound([*pads, *joints, *_pads_under_parts(), *ends, under(u_pads, BOARD_Z)]), "solder", SOLDER),
        paint(bd.Compound([*silk, under(u_silk, BOARD_Z)]), "silk", _WHITE),
        paint(bd.Compound(_marks_on_parts()), "marks", _CHIP_INK),
        paint(bd.Compound(bodies), "tantalums", _YELLOW),
        paint(bd.Compound(stripes), "stripes", _BROWN),
    ]
    return bd.Compound(children=children, label="esp32s3_n16r8_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(esp32s3_n16r8_board_shape(), "esp32s3-n16r8-board", None, Path(sys.argv[1]))
