# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Seeed Studio XIAO ESP32S3: the bare board with its can, antenna socket, camera connector,
pads, solder and print on both sides.

Part frame: centred on the origin, component side +Z, the USB-C socket's edge
at +Y. z = 0 is the header plastic's underside, so the board's underside is at
z = BOARD_Z and its top at BOARD_Z + BOARD_T. The board has no leads of its
own. Every other part on it is its own model, placed by the part's layout.

The outline, 17.78 x 21.14 with 1.9 corners, the thickness and the places of
the antenna socket and the camera connector are Seeed's board file, v1.4. The
pads, the names and the print on the can and the underside are Seeed's front
and back pinout pictures, XIAO_ESP32-S3_front_pinout.png and _back_pinout.png
in Seeed-Studio/OSHW-XIAO-Series. The can's height is a guess. The radio
marks' artwork is drawn as plain letters.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.board import disc, face, rect, under
from cad.color import gold, nickel, plastic
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines, track

BOARD_X = 17.78
BOARD_Y = 21.135
BOARD_T = 1.6
CORNER = 1.9
BOARD_Z = PLASTIC  # the header plastic, so its top meets the board's underside
TOP = BOARD_Z + BOARD_T
CAN = (12.3, 10.4, 1.6)  # verify the height
CAN_Y = -1.6
CAN_TOP = TOP + CAN[2]
WALL = 0.15  # verify
ANTENNA = (-4.85, -8.84)
CAMERA = (2.16, -8.84)
CHARGE_LED = (-5.84, 6.71)
USER_LED = (5.89, 6.71)

ROW_X = 7.62
PAD_END = 6.82  # where a castellated pad's round end is centred, in from its pin
PAD_HALF = 0.83
NOTCH = 0.45  # the half hole in the board's edge

_MASK = plastic("#1A1A1A")
_WHITE = plastic("#F4F1E8")
_INK = plastic("#2E2723")
_CAN = nickel("#D2D4D8")
_GOLD = gold("#D2AE5C")
_DARK = plastic("#111111")


def _pin_y(k):
    return (3 - k) * PITCH


def _board():
    outline = bd.RectangleRounded(BOARD_X, BOARD_Y, CORNER)
    pcb = bd.extrude(bd.Pos(0, 0, BOARD_Z) * outline, amount=BOARD_T)
    for side in (-1.0, 1.0):
        for k in range(7):
            pcb -= cyl_z(side * BOARD_X / 2.0, _pin_y(k), BOARD_Z - 0.5, TOP + 0.5, NOTCH)
    return pcb


def _can():
    x, y, z = CAN
    outside = box(0, CAN_Y, TOP + z / 2.0, x, y, z)
    return outside - box(0, CAN_Y, TOP + (z - WALL) / 2.0, x - 2 * WALL, y - 2 * WALL, z - WALL)


def _castellation(side, y, z):
    """The pad from the board's edge to past its pin, with the half hole left open."""
    edge = BOARD_X / 2.0
    points = [(edge, y + PAD_HALF)]
    for k in range(7):  # the round end, inboard
        t = math.radians(90 + 30 * k)
        points.append((PAD_END + PAD_HALF * math.cos(t), y + PAD_HALF * math.sin(t)))
    points.append((edge, y - PAD_HALF))
    for k in range(5):  # the half hole
        t = math.radians(270 - 45 * k)
        points.append((edge + NOTCH * math.cos(t), y + NOTCH * math.sin(t)))
    if side < 0:
        points = [(-x, py) for x, py in reversed(points)]
    return face(points, z)


def _oval(x, y, z, long, wide):
    """A pad with round ends, `long` along Y."""
    half, r = (long - wide) / 2.0, wide / 2.0
    arc = [(r * math.cos(math.radians(30 * k)), r * math.sin(math.radians(30 * k))) for k in range(7)]
    points = [(x + dx, y + half + dy) for dx, dy in arc] + [(x - dx, y - half - dy) for dx, dy in arc]
    return face(points, z)


def _top():
    z = TOP + 0.02
    pads, joints, silk = [], [], []
    for side in (-1.0, 1.0):
        for k in range(7):
            pads.append(_castellation(side, _pin_y(k), z))
            joints += solder(side * ROW_X, _pin_y(k), TOP + 0.02)
    silk += lines(-8.0, 9.0, z, "R", 1.0)
    silk += lines(7.35, 9.0, z, "B", 1.0)
    for x, y in (CHARGE_LED, USER_LED):
        frame = ((x - 0.95, y - 0.45), (x + 0.95, y - 0.45), (x + 0.95, y + 0.45), (x - 0.95, y + 0.45))
        silk += track((*frame, frame[0]), TOP, 0.12)
    silk += track(((-4.6, 6.4), (-4.6, 8.4)), TOP, 0.14)
    silk += [disc(x, y, z, 0.22) for x, y in ((-5.9, 3.75), (6.05, 3.75), (-1.75, -9.9))]
    # The socket's solder feet and data contacts, and the camera connector's two rows.
    pads += [rect(x, y, z, 0.7, 1.6) for x in (-4.55, 4.55) for y in (6.9, 9.7)]
    pads += [rect(-2.75 + k * 0.5, 4.35, z, 0.28, 0.75) for k in range(12)]
    pads += [rect(CAMERA[0] - 2.85 + k * 0.38, y, z, 0.22, 0.55) for k in range(16) for y in (-7.4, -10.2)]
    return pads, joints, silk


def _can_print():
    """The print on the can, centred as the can is."""
    z = CAN_TOP
    ink = lines(0, CAN_Y + 3.45, z, "seeed studio", 1.3, fit=10.6)
    ink += lines(-5.15, CAN_Y + 2.0, z, "Model:XIAO-ESP32-S3", 0.68, fit=8.8, start=0.0)
    ink += lines(-5.15, CAN_Y + 0.95, z, "FCC ID:Z4T-XIAOESP32S3", 0.68, fit=10.6, start=0.0)
    ink += lines(-1.75, CAN_Y - 0.85, z, "R 217-230892", 0.75, fit=5.4, start=0.0)
    frame = ((-1.95, CAN_Y - 0.3), (-0.95, CAN_Y - 0.3), (-0.95, CAN_Y - 1.4), (-1.95, CAN_Y - 1.4))
    ink += track((*frame, frame[0]), z, 0.1)
    ink += lines(-2.95, CAN_Y - 3.3, z, "FC", 1.9, fit=2.4)
    ink += lines(1.9, CAN_Y - 3.3, z, "CE", 1.9, fit=2.6)
    return ink


def _underside():
    """Drawn as the underside is seen, so the VUSB row is on the left."""
    z = 0.02
    pads, silk = [], []
    pads += [disc(x, y, z, 0.57, 12) for y in (8.65, 6.0, 3.35, 0.7) for x in (-1.23, 1.33)]
    pads += [_oval(x, y, z, 1.8, 0.95) for x in (-4.3, 4.35) for y in (9.4, 5.1)]
    pads += [_oval(x, -5.45, z, 1.55, 0.62) for x in (-6.25, 6.3)]
    pads += [rect(4.4, y, z, 1.9, 1.1) for y in (2.0, 0.0)]
    pads.append(rect(-1.05, -2.5, z, 2.7, 2.6))
    for word, x, y in (
        ("MTDO", -0.75, 7.4), ("MTDI", 3.3, 7.45), ("GND", -1.1, 4.7), ("EN", 2.75, 4.7),
        ("MTCK", -0.75, 2.05), ("MTMS", 3.3, 3.25), ("D+", -1.1, -0.55), ("D-", 1.15, -0.55),
        ("BAT", 4.15, -1.25),
    ):  # fmt: skip
        silk += lines(x, y, z, word, 0.82, fit=2.5)
    silk += lines(2.65, -0.2, z, "+", 0.9)
    silk += lines(2.65, 2.0, z, "-", 0.9)
    silk += lines(0.1, -5.6, z, "seeed studio", 1.15, fit=8.4)
    silk += lines(0.25, -7.55, z, "XIAO ESP32S3", 1.15, fit=9.4)
    for k, word in enumerate(("VUSB", "GND", "3V3", "D10", "D9", "D8", "D7")):
        x = {"3V3": -5.4, "D8": -5.3}.get(word, -5.9)
        silk += lines(x, _pin_y(k), z, word, 0.75, 0.0 if word == "3V3" else 270.0, fit=2.3)
    for k in range(7):
        silk += lines(5.3 if k == 5 else 5.9, _pin_y(k), z, f"D{k}", 0.75, 270.0, fit=2.3)
    return pads, silk


def xiao_esp32s3_shape():
    ax, ay = ANTENNA
    cx, cy = CAMERA
    lx, ly = CHARGE_LED
    ring_wall = cyl_z(ax, ay, TOP + 0.35, TOP + 1.25, 1.0) - cyl_z(ax, ay, TOP + 0.5, TOP + 1.3, 0.8)
    pads, joints, silk = _top()
    u_pads, u_silk = _underside()
    children = [
        paint(_board(), "pcb", _MASK),
        paint(_can(), "can", _CAN),
        paint(bd.Compound(_can_print()), "can-print", _INK),
        paint(box(ax, ay, TOP + 0.175, 2.6, 2.6, 0.35), "antenna-base", _WHITE),
        paint(ring_wall, "antenna-ring", _GOLD),
        paint(cyl_z(ax, ay, TOP + 0.35, TOP + 1.0, 0.2), "antenna-pin", _GOLD),
        paint(box(cx, cy, TOP + 0.4, 6.6, 2.0, 0.8), "camera-connector", _DARK),
        paint(box(lx, ly, TOP + 0.25, 1.0, 0.5, 0.5), "charge-led", _WHITE),
        paint(bd.Compound([*pads, under(u_pads, BOARD_Z)]), "pads", _GOLD),
        paint(bd.Compound(joints), "solder", SOLDER),
        paint(bd.Compound([*silk, under(u_silk, BOARD_Z)]), "silk", _WHITE),
    ]
    return bd.Compound(children=children, label="xiao_esp32s3")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(xiao_esp32s3_shape(), "xiao-esp32s3", None, Path(sys.argv[1]))
