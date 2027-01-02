# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""30-pin DOIT ESP32 DEVKIT V1: the PCB, mounting holes, copper, solder, chip marks and print
on both sides.

Part frame: centred on the origin, component side +Z, the long axis along Y
and the antenna end at +Y. z = 0 is the header plastic's underside, so the
board's underside is at z = BOARD_Z and its top at BOARD_Z + BOARD_T. The
board has no leads of its own. Every part on it is its own model, placed by
the part's layout.

The outline of 28.0 x 51.5 mm and the 25.4 mm between the rows follow community
KiCad footprints of this board and espboards.dev (51.45 x 28.33 mm). Pin 1 of
j2 (EN) is at (-12.7, +19.78) and pin 15 (VIN) at (-12.7, -15.78). Pin 1 of j3
(D23) is at (+12.7, +19.78) and pin 15 (3V3) at (+12.7, -15.78). Where the rows
sit along the board, the 3.0 mm corner holes, the small parts and the print are
read from photos of 30-pin boards, scaled by the header's 2.54 mm pitch. No
source gives the PCB's thickness.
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

BOARD_X = 28.0
BOARD_Y = 51.5
CORNER = 2.2  # verify
BOARD_T = 1.6  # verify
BOARD_Z = PLASTIC
TOP = BOARD_Z + BOARD_T

ROW_X = 12.7
ROW_Y = 2.0
NAME_X = 10.65  # printed name inside each header row, on top
UNDER_NAME_X = 10.55  # and on the underside, clear of the header plastic
NAME = 0.95
NAME_FIT = 2.0

# Both rows from the antenna end (+Y) to the USB end (-Y), as printed on the board.
LEFT = ("EN", "VP", "VN", "D34", "D35", "D32", "D33", "D25", "D26", "D27", "D14", "D12", "D13", "GND", "VIN")
RIGHT = ("D23", "D22", "TX0", "RX0", "D21", "D19", "D18", "D5", "TX2", "RX2", "D4", "D2", "D15", "GND", "3V3")

# Four bare corner holes, with no plated ring on the photos.
HOLES = ((-11.4, 23.1), (11.4, 23.1), (-11.4, -23.1), (11.4, -23.1))
HOLE_R = 1.5  # verify

# Small parts in layout, grouped by orientation for solder pads and marks.
STOOD_0603 = (
    (-4.6, -4.3), (-3.1, -4.3), (-1.55, -4.3), (0.0, -4.3), (1.55, -4.3), (3.1, -4.3), (4.6, -4.3),
    (-1.8, -8.6), (7.6, -8.6),
)  # fmt: skip
FLAT_0603 = (
    (-7.5, -3.5), (-7.5, -5.2), (7.5, -3.5), (7.5, -5.2),
    (-7.4, -17.9), (-0.4, -17.9), (4.4, -17.9), (7.6, -17.9),
)  # fmt: skip
RESISTOR_CODES_VERT = (
    (-3.1, -4.3, "102"), (-1.55, -4.3, "103"), (0.0, -4.3, "102"), (1.55, -4.3, "102"), (3.1, -4.3, "103"),
    (-1.8, -8.6, "103"), (7.6, -8.6, "103"),
)  # fmt: skip
RESISTOR_CODES_HORIZ = (
    (7.5, -3.5, "103"), (7.5, -5.2, "102"), (-7.4, -17.9, "103"), (4.4, -17.9, "472"), (7.6, -17.9, "103"),
)  # fmt: skip
TRANSISTORS = ((0.3, -8.6, 270.0), (5.0, -8.6, 90.0))
BUTTONS = ((-8.1, -22.4), (8.1, -22.4))

VIAS = (
    (-9.5, 19.8), (9.5, 19.8), (-9.6, -1.8), (9.6, -1.8), (-9.5, -7.2), (9.5, -7.2),
    (-1.5, -11.5), (1.2, -11.5), (0.4, -15.2), (1.6, -15.8), (-8.8, -16.4), (8.8, -16.4),
)  # fmt: skip
TRACES = (
    ((-10.5, 16.5), (-9.8, 15.5), (-9.8, 1.5), (-9.2, 0.5)),
    ((10.5, 16.5), (9.8, 15.5), (9.8, 1.5), (9.2, 0.5)),
    ((-9.5, -10.5), (-8.8, -11.2), (-8.8, -16.0), (-9.6, -16.8)),
    ((9.5, -10.5), (8.8, -11.2), (8.8, -16.0), (9.6, -16.8)),
    ((0.5, -19.2), (0.5, -21.2), (1.2, -22.0)),
    ((-0.5, -19.2), (-0.5, -21.2), (-1.2, -22.0)),
)

# Meandering PCB antenna under black solder mask on the WROOM-32 overhang (y in [19.4, 25.2], z = TOP + 0.8).
ANTENNA_RUN = (
    (-6.8, 19.6), (-6.8, 24.4), (-3.8, 24.4), (-3.8, 20.8), (-0.8, 20.8), (-0.8, 24.4),
    (2.2, 24.4), (2.2, 20.8), (5.2, 20.8), (5.2, 24.4), (7.4, 24.4), (7.4, 20.8),
)  # fmt: skip
ANTENNA_FEED = ((-4.8, 19.6), (-4.8, 24.4))

_MASK = plastic("#1A1A1A")
_COPPER = plastic("#2B2D30")
_DRILL = plastic("#08090A")
_WHITE = plastic("#F4F1E8")
_CHIP_INK = plastic("#A9ADB3")
_SHIELD_INK = plastic("#585C62")


def _row_y(k):
    return ROW_Y + (7.0 - k) * PITCH


def _frame(x, y, wide, high, z, stroke=0.14):
    a, b = wide / 2.0, high / 2.0
    corners = [(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)]
    return track(corners, z, stroke)


def _pads_under_parts():
    z = TOP + 0.02
    pads = [rect(x, y + side * 0.85, z, 0.9, 0.5) for x, y in STOOD_0603 for side in (-1, 1)]
    pads += [rect(x + side * 0.85, y, z, 0.5, 0.9) for x, y in FLAT_0603 for side in (-1, 1)]
    pads += [rect(-6.2 + side * 1.55, -8.6, z, 0.8, 1.5) for side in (-1, 1)]  # tantalum c_out
    pads += [rect(-4.0 + side * 1.2, -17.9, z, 0.7, 0.9) for side in (-1, 1)]  # diode d1
    pads += [rect(-10.3, -19.2, z, 0.6, 0.6)]  # c_en's outer end, the other is on the button's leg
    for x, y, rot in TRANSISTORS:
        s = 1.0 if rot == 270.0 else -1.0
        offsets = ((-0.92 * s, -0.475), (-0.92 * s, 0.475), (0.92 * s, 0.0))
        pads += [rect(x + dx, y + dy, z, 0.7, 0.65) for dx, dy in offsets]
    pads += [rect(x, y + side * 2.1, z, 1.4, 0.8) for x, y in BUTTONS for side in (-1, 1)]
    # AMS1117-3.3 tab (-X) and three leads (+X) at (-4.5, -13.3)
    pads += [rect(-7.0, -13.3, z, 1.8, 3.6)]
    pads += [rect(-2.3, -13.3 + k * 2.3, z, 1.3, 1.0) for k in (-1, 0, 1)]
    return pads


def _top():
    z = TOP + 0.02
    pads, joints, silk = [], [], []
    for side, row in ((-1.0, LEFT), (1.0, RIGHT)):
        for k, name in enumerate(row):
            x, y = side * ROW_X, _row_y(k)
            if k == 14:  # VIN and 3V3 have the square pads
                pads.append(rect(x, y, z - 0.01, 1.8, 1.8))
            joints += solder(x, y, z)
            # Both rows read upward from USB toward antenna, as printed on the DOIT board.
            silk += lines(side * NAME_X, y, z, name, NAME, 90.0, fit=NAME_FIT)
    # Button labels beside EN and BOOT
    silk += lines(-5.5, -22.4, z, "EN", 1.1, 90.0)
    silk += lines(5.5, -22.4, z, "BOOT", 1.05, 90.0, fit=3.4)
    # White silkscreen boxes around component groups, matching the DOIT PCB
    silk += _frame(-7.5, -4.35, 2.8, 3.4, TOP)
    silk += _frame(0.0, -4.3, 11.0, 2.8, TOP)
    silk += _frame(7.5, -4.35, 2.8, 3.4, TOP)
    silk += _frame(-6.2, -8.6, 4.4, 2.5, TOP)
    silk += _frame(-1.8, -8.6, 1.5, 2.6, TOP)
    silk += _frame(7.6, -8.6, 1.5, 2.6, TOP)
    silk += _frame(-3.95, -17.9, 9.9, 1.8, TOP)
    silk += _frame(6.0, -17.9, 6.0, 1.8, TOP)
    return pads, joints, silk


def _marks_on_parts():
    """Printed codes on the regulator, transistors and resistors."""
    marks = []
    # AMS1117-3.3 on top of its SOT-223 body (body top at TOP + 1.65)
    marks += strokes(-4.0, -13.3, TOP + 1.68, "AMS1117", 0.72, 90.0, fit=5.4)
    marks += strokes(-5.2, -13.3, TOP + 1.68, "3.3", 0.8, 90.0)
    for x, y, rot in TRANSISTORS:
        marks += strokes(x, y, TOP + 1.03, "J3Y", 0.5, rot)
    for x, y, code in RESISTOR_CODES_VERT:
        marks += strokes(x, y, TOP + 0.50, code, 0.42, 90.0, fit=0.95)
    for x, y, code in RESISTOR_CODES_HORIZ:
        marks += strokes(x, y, TOP + 0.50, code, 0.42, 0.0, fit=0.95)
    return marks


def _module_detail():
    """Masked PCB antenna meander on the module's overhang and label on its metal shield."""
    ant_z = TOP + 0.82
    antenna = list(track(ANTENNA_RUN, ant_z, 0.65)) + list(track(ANTENNA_FEED, ant_z, 0.65))
    sh_z = TOP + 3.12
    shield_marks = []
    shield_marks += strokes(0.0, 14.4, sh_z, "ESP-WROOM-32", 1.25, 0.0, fit=12.6)
    shield_marks += strokes(0.0, 11.4, sh_z, "Wi-Fi", 1.15, 0.0, fit=6.0)
    shield_marks += strokes(0.0, 7.8, sh_z, "CE", 1.2, 0.0, fit=4.0)
    shield_marks += [disc(-6.0, 3.2, sh_z, 0.55)]
    return antenna, shield_marks


def _underside():
    """Drawn as the underside is seen (facing the viewer, +X right), then turned under."""
    z = 0.02
    pads, silk = [], []
    # Looking at the underside, the left-hand header is the right row (j3, D23..3V3).
    for side, row in ((-1.0, RIGHT), (1.0, LEFT)):
        for k, name in enumerate(row):
            silk += lines(side * UNDER_NAME_X, _row_y(k), z, name, NAME, 90.0, fit=NAME_FIT)
    silk += lines(0.0, 7.5, z, "ESP32", 2.0, fit=11.0)
    silk += lines(0.0, 4.5, z, "DEVKIT V1", 1.5, fit=12.0)
    silk += lines(0.0, 1.8, z, "DOIT", 1.3, fit=7.0)
    # USB micro-B shell anchor solder pads on the underside
    for x in (-3.2, 3.2):
        pads += [rect(x, -21.9, z, 1.4, 2.0), rect(x, -24.7, z, 1.4, 1.6)]
    return pads, silk


def esp32_devkit_v1_shape():
    pcb = box(0, 0, BOARD_Z + BOARD_T / 2.0, BOARD_X, BOARD_Y, BOARD_T)
    pcb = bd.fillet(pcb.edges().filter_by(bd.Axis.Z), CORNER)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, BOARD_Z - 0.1, TOP + 0.1, HOLE_R)
    pcb = paint(pcb, "pcb", _MASK)

    copper = [f for run in TRACES for f in track(run, TOP, 0.34)]
    drills = []
    for x, y in VIAS:
        copper += ring(x, y, TOP + 0.02, 0.18, 0.44, 8)
        drills.append(disc(x, y, TOP + 0.02, 0.18))

    pads, joints, silk = _top()
    u_pads, u_silk = _underside()
    antenna, shield_marks = _module_detail()

    children = [
        pcb,
        paint(bd.Compound([*copper, *antenna]), "copper", _COPPER),
        paint(bd.Compound(drills), "holes", _DRILL),
        paint(bd.Compound([*pads, *joints, *_pads_under_parts(), under(u_pads, BOARD_Z)]), "solder", SOLDER),
        paint(bd.Compound([*silk, under(u_silk, BOARD_Z)]), "silk", _WHITE),
        paint(bd.Compound(_marks_on_parts()), "marks", _CHIP_INK),
        paint(bd.Compound(shield_marks), "shield-print", _SHIELD_INK),
    ]
    return bd.Compound(children=children, label="esp32_devkit_v1")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(esp32_devkit_v1_shape(), "esp32-devkit-v1", None, Path(sys.argv[1]))
