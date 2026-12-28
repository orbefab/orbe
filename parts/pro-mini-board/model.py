# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Pro Mini's bare board: the PCB, its pads, copper, solder and print on both sides.

Part frame: the seated frame. z = 0 is the underside of the side rows'
plastic, so the board's underside is at z = BOARD_Z and its top at
BOARD_Z + PCB_T. The PCB is centred on the origin, the programming header
toward -X, component side +Z. Every part on it is its own model, placed by
the board's layout. The board has no leads of its own.

SparkFun's board is 17.78 x 33.02, its side rows 15.24 apart. The places of
the holes and parts are its board file's. The names, the colours and the
underside are SparkFun's two photos of DEV-11113, one of each side. Its
logos are left out.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.board import disc, face, rect, ring, under
from cad.color import gold, plastic
from cad.geom import box
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines, strokes, track

PCB_L = 33.02
PCB_W = 17.78
PCB_T = 1.6  # verify
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T

ROW_Y = 7.62
NAME_IN = 1.6  # a side row's name, in from its hole
NAME = 0.85
NAME_FIT = 1.9
# Both side rows from the programming end.
LEFT = ("TXO", "RXI", "RST", "GND", "2", "3", "4", "5", "6", "7", "8", "9")
RIGHT = ("RAW", "GND", "RST", "VCC", "A3", "A2", "A1", "A0", "13", "12", "11", "10")
PWM = ("3", "5", "6", "9", "10", "11")  # ringed in white
PROGRAM_X = -15.24
PROGRAM = (-6.35, -3.81, -1.27, 1.27, 3.81, 6.35)  # BLK, GND, VCC, RXI, TXO, GRN
INNER = ((-3.937, 4.699), (-1.397, 4.699), (6.477, 4.699), (9.017, 4.699))  # A5, A4, A7, A6

# The two-ended parts and where part.jsonc puts them, each with its pads' half spacing and size.
CHIP_PADS = ((0.82, 0.45, 0.9), (1.55, 0.8, 1.4))  # 0603, then 3216
CHIPS = (  # x, y, turn, kind
    (-10.16, 0.0, 270, 0),
    (11.608, 4.826, 0, 0),
    (11.278, -4.343, 180, 0),
    (-3.912, -1.702, 270, 0),
    (9.271, 0.127, 270, 0),
    (14.453, -4.343, 180, 0),
    (-12.7, 3.912, 270, 0),
    (-5.359, 0.025, 0, 0),
    (14.783, 4.826, 270, 0),
    (-7.62, 4.318, 180, 1),
    (-9.525, -4.191, 0, 1),
)
VIAS = (
    (-11.4, -3.0),
    (-10.9, -2.3),
    (-6.6, -1.9),
    (-6.0, 1.9),
    (-1.3, -2.0),
    (-0.9, -5.7),
    (0.9, -5.5),
    (6.6, -4.0),
    (7.6, -2.6),
    (10.4, -2.3),
    (11.5, 2.1),
    (5.3, 5.8),
    (-8.6, 2.4),
    (12.0, -5.7),
)
# Copper that shows through the paint, between the pads it joins.
TRACES = (
    ((-10.2, -6.6), (-8.9, -5.4), (-7.3, -5.4), (-5.2, -3.3), (-3.0, -3.3)),
    ((-7.62, -6.4), (-6.4, -5.9), (-4.6, -5.9), (-2.7, -4.0)),
    ((-2.54, -6.6), (-1.6, -5.0), (-0.4, -3.8), (0.0, -2.6)),
    ((0.0, -6.6), (0.6, -5.2), (0.6, -3.6), (1.2, -3.0)),
    ((2.54, -6.6), (2.54, -4.4), (2.2, -4.0)),
    ((5.08, -6.6), (5.08, -5.0), (3.6, -3.5)),
    ((7.62, -6.6), (7.0, -5.4), (7.0, -4.0), (5.2, -2.2)),
    ((10.16, -6.6), (9.0, -5.6), (8.4, -3.4), (6.8, -1.8), (6.1, -1.8)),
    ((0.0, 6.6), (0.0, 3.6), (0.9, 2.7)),
    ((2.54, 6.6), (2.54, 4.0)),
    ((5.08, 6.6), (4.4, 5.4), (4.4, 3.4), (3.9, 2.9)),
    ((10.16, 6.6), (10.16, 3.4), (8.0, 1.2), (6.2, 1.2)),
    ((-12.7, 6.6), (-11.2, 5.4), (-11.2, 1.6), (-9.6, 0.9)),
    ((-7.62, 6.6), (-5.6, 6.2), (-4.0, 6.2), (-2.6, 5.9), (-0.8, 5.9), (0.0, 5.2)),
    ((-6.0, -1.8), (-4.6, -0.4), (-2.2, -0.4), (-1.4, 0.2)),
)

_BLUE = plastic("#0F5A8C")
_COPPER = plastic("#1E73A3")
_WHITE = plastic("#F2F3EF")
_INK = plastic("#14547A")
_PAD = gold("#E0D2A4")
_DRILL = plastic("#0A2F4A")
_FLOOD = plastic("#DCE8EE")

_GND_BOX = (5.4, 8.8)  # from and to, across the board


def _turned(x, y, along, across, turn):
    """A point `along` and `across` from (x, y), turned by `turn` degrees."""
    spun = bd.Vector(along, across, 0).rotate(bd.Axis.Z, turn)
    return x + spun.X, y + spun.Y


def _solder_pads():
    z = TOP + 0.02
    pads = []
    for x, y, turn, kind in CHIPS:
        half, long, wide = CHIP_PADS[kind]
        for side in (-1.0, 1.0):
            pads.append(rect(*_turned(x, y, side * half, 0, turn), z, long, wide, turn))
    # The reset button's four legs, the regulator's five and the chip's thirty-two.
    pads += [rect(13.843 + sx * 1.1, 0.127 + sy * 2.85, z, 1.0, 1.0) for sx in (-1, 1) for sy in (-1, 1)]
    for k, side in ((-1, -1), (0, -1), (1, -1), (1, 1), (-1, 1)):
        pads.append(rect(-7.671 - k * 0.95, -side * 1.25, z, 0.5, 0.75))
    for edge in range(4):
        for k in range(8):
            pads.append(rect(*_turned(2.54, 0.0, -4.55, (k - 3.5) * 0.8, 45 + 90 * edge), z, 0.5, 0.34, 45 + 90 * edge))
    return pads


def _side_holes():
    for side, row in ((-1.0, LEFT), (1.0, RIGHT)):
        for k, name in enumerate(row):
            yield -12.7 + k * PITCH, side * ROW_Y, side, name


def _top():
    """The faces on the component side, by what they are."""
    print_z = TOP + 0.02
    box_z = print_z + 0.015  # the white boxes cover the copper, and their blue print lies over them
    pads, joints, white, names, ink, boxes = [], [], [], [], [], []
    for x, y, side, name in _side_holes():
        pads += ring(x, y, TOP + 0.05, 0.45, 0.92)
        joints += solder(x, y, TOP)
        if name in PWM:
            white += ring(x, y, print_z + 0.02, 1.05, 1.2, 12)
        at = (x, y - side * NAME_IN)
        if name == "GND":
            boxes.append(rect(x, side * sum(_GND_BOX) / 2.0, box_z, 2.3, _GND_BOX[1] - _GND_BOX[0]))
            ink += lines(*at, box_z, name, NAME, 180.0, fit=NAME_FIT)
        else:
            names += lines(*at, print_z, name, NAME, 180.0, fit=NAME_FIT)
    # The programming end, read with the board standing on it.
    for y, name in zip(PROGRAM, ("BLK", "GND", "VCC", "RXI", "TXO", "GRN"), strict=True):
        if name in ("BLK", "GRN"):
            names += lines(-15.1, y * 8.1 / 6.35, print_z, name, NAME, 180.0)
        elif name == "GND":
            boxes.append(rect(-14.65, y - 0.1, box_z, 3.4, 2.3))
            ink += lines(-13.5, y - 0.05, box_z, name, NAME, 90.0, fit=NAME_FIT)
        else:
            names += lines(-13.5, y, print_z, name, NAME, 90.0, fit=NAME_FIT)
    # The label, a rounded white patch with the board's name.
    oval = [(-12.92, -1.6), (-12.62, -2.1), (-11.42, -2.1), (-11.12, -1.6)]
    oval += [(-11.12, 1.3), (-11.42, 1.8), (-12.62, 1.8), (-12.92, 1.3)]
    boxes.append(face(oval, box_z))
    ink += lines(-12.02, -0.15, box_z, "PRO MINI", 0.6, 90.0)
    names += lines(10.8, 0.05, print_z, "RESET", 0.95, 90.0, fit=3.2)
    white.append(rect(11.5, 0.05, print_z + 0.02, 0.16, 3.3))
    names += lines(-5.95, 3.0, print_z, "SCL", 0.75, 225.0)
    names += lines(-3.2, 2.75, print_z, "SDA", 0.75, 225.0)
    names += lines(7.35, 2.75, print_z, "A7", 0.75, 135.0)
    names += lines(9.75, 2.75, print_z, "A6", 0.75, 135.0)
    # The pads of the open solder jumper in their white frame, the pin 1 dot and two fiducials.
    for x in (-6.25, -5.15):
        pads.append(rect(x, -4.19, TOP + 0.05, 0.75, 1.1))
    frame = ((-6.85, -5.1), (-4.55, -5.1), (-4.55, -3.28), (-6.85, -3.28), (-6.85, -5.1))
    white += track(frame, TOP + 0.02, 0.14)
    white.append(disc(-3.05, -0.22, TOP + 0.05, 0.3))
    pads += [disc(x, y, TOP + 0.05, 0.3) for x, y in ((-12.7, -4.95), (13.97, -6.35))]
    return pads, joints, white, names, ink, boxes


def _codes():
    """The numbers on the small parts, on top of each."""
    marks = []
    numbers = (((-10.16, 0.0, 90), "103"), ((11.608, 4.826, 180), "331"), ((11.278, -4.343, 180), "103"))
    for (x, y, turn), word in numbers:
        marks += strokes(x, y, TOP + 0.46, word, 0.48, turn)
    marks += strokes(-7.671, 0.0, TOP + 1.2, "KB50", 0.5, 90.0, fit=2.4)
    return marks


def _underside():
    """The white back with its blue print, drawn as it is seen, the programming end on the right."""
    flood = [rect(0, 0, 0.02, PCB_L - 0.5, PCB_W - 0.5)]
    pads, joints = [], []
    for x, y in [(PROGRAM_X, y) for y in PROGRAM] + list(INNER):
        pads += ring(-x, y, 0.06, 0.45, 0.92)
        joints += solder(-x, y, 0.0)
    z = 0.02
    ink = []
    for word, y in (("MADE", 5.3), ("IN", 4.2), ("USA", 3.1)):
        ink += lines(-15.9, y, z, word, 0.8, start=0.0)
    for y, filled in ((-0.6, True), (-4.4, False)):
        frame = ((-15.8, y - 0.75), (-14.3, y - 0.75), (-14.3, y + 0.75), (-15.8, y + 0.75), (-15.8, y - 0.75))
        ink += track(frame, z, 0.22)
        if filled:
            ink.append(rect(-15.05, y, z + 0.02, 1.1, 1.1))
    ink += lines(-13.6, -0.1, z, "5V", 0.95, start=0.0)
    ink += lines(-13.6, -1.35, z, "16MHz", 0.7, start=0.0)
    ink += lines(-13.6, -3.9, z, "3.3V", 0.95, start=0.0)
    ink += lines(-13.6, -5.15, z, "8MHz", 0.7, start=0.0)
    ink += lines(-5.9, 1.15, z, "DESIGNED BY SPARKFUN", 0.95, start=0.0, fit=18.4)
    for y, word in ((-1.4, "BOARD MODEL:"), (-2.85, "ARDUINO"), (-4.2, "PRO MINI")):
        ink += lines(-5.9, y, z, word, 0.95, start=0.0)
    for y, end in ((2.6, 13.0), (-5.6, 1.6)):
        ink += track(((-5.9, y), (end, y)), z, 0.2)
    ink += [rect(-5.5 + k * 1.05, -0.05, z + 0.02, 0.6, 0.25) for k in range(18)]
    return pads, joints, ink, flood


def pro_mini_board_shape():
    pcb = paint(box(0, 0, BOARD_Z + PCB_T / 2.0, PCB_L, PCB_W, PCB_T), "pcb", _BLUE)
    copper = [f for run in TRACES for f in track(run, TOP, 0.32)]
    holes = []
    for x, y in VIAS:
        copper += ring(x, y, TOP + 0.02, 0.17, 0.42, 8)
        holes.append(disc(x, y, TOP + 0.02, 0.17))
    pads, joints, white, names, ink, boxes = _top()
    u_pads, u_joints, u_ink, u_flood = _underside()
    children = [
        pcb,
        paint(bd.Compound(copper), "copper", _COPPER),
        paint(bd.Compound(holes), "holes", _DRILL),
        paint(bd.Compound([*pads, under(u_pads, BOARD_Z)]), "pads", _PAD),
        paint(bd.Compound([*joints, *_solder_pads(), under(u_joints, BOARD_Z)]), "solder", SOLDER),
        paint(bd.Compound([*white, *names, *_codes()]), "silk", _WHITE),
        paint(bd.Compound(boxes), "silk-boxes", _WHITE),
        paint(bd.Compound([*ink, under(u_ink, BOARD_Z)]), "ink", _INK),
        paint(under(u_flood, BOARD_Z), "flood", _FLOOD),
    ]
    return bd.Compound(children=children, label="pro_mini_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(pro_mini_board_shape(), "pro-mini-board", None, Path(sys.argv[1]))
