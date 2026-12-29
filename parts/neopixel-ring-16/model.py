# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Adafruit NeoPixel Ring 16 (product 1463): the bare ring PCB with a 4-pin right-angle header.

Part frame: the ring lies flat on z = 0, centred on the origin, LEDs facing +Z.
From Adafruit NeoPixel Ring 16 rev C Eagle board: outer radius 22.225 mm
(44.45 mm OD), inner radius 15.875 mm (31.75 mm ID), PCB thickness 1.6 mm.
A small tab at -X carries a 1x4 right-angle 2.54 mm pin header whose pins point
along -X at z = 2.87 mm (GND, 5V, DIN, DOUT from +Y to -Y), clear of all 16
5050 LEDs so jumpers run flat along the bench to a breadboard.

The names, the wire pads, the capacitors and the resistor sit where the rev C board file has
them: IN, out, V+ and G on the LED side, and Data Input, Data Out, 5V DC Power, Ground and the
ring's name underneath. The real board has no header, so the four tops of its plastic carry the
board's short names for the pads each pin stands in for.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import gold, plastic, tin
from cad.geom import box, cyl_z, fuse

OUTER_R = 22.225  # Eagle rev C layer 20 circle radius (44.45 mm OD)
INNER_R = 15.875  # Eagle rev C layer 20 circle radius (31.75 mm ID)
PCB_T = 1.6
BACK = 0.04  # the board's underside, so the print under it stays above the seating plane
PITCH = 2.54
PIN_W = 0.64
HDR_X_OUTER = -26.0
HDR_W = 2.54
HDR_Z0 = PCB_T
PIN_Z = HDR_Z0 + HDR_W / 2.0
PIN_TIP_X = HDR_X_OUTER - 6.0  # 6 mm proud of housing
PIN_BEND_X = HDR_X_OUTER + HDR_W + 0.8  # -22.66 mm, cleanly outside LED5 (-21.62 mm)

HEADER_NAMES = ("G", "V+", "IN", "OUT")  # leads 1 to 4
# Each wire pad's centre.
PADS = (
    (-11.63, 17.55),  # IN
    (4.11, 20.65),  # out
    (-17.55, -11.63),  # V+
    (-20.65, -3.99),  # V+
    (11.68, -17.53),  # G
    (17.53, -11.66),  # G
)
# Each name on the LED side: its centre, how tall, and which way it reads.
NAMES = (
    ("IN", -10.8, 15.7, 1.0, -56.2),
    ("out", 3.5, 17.9, 1.0, 78.7),
    ("V+", -15.8, -10.5, 1.0, 33.7),
    ("V+", -18.6, -3.7, 1.0, 33.7),
    ("G", 10.3, -15.8, 1.0, 123.8),
    ("G", 15.8, -10.3, 1.0, 123.8),
)
# The print underneath, as someone sees it with the ring turned over left to right: each word's
# angle round the ring and how far out its centre lies.
BACK_NAMES = (
    ("Data Input", 56.0, 19.0),
    ("Data Out", 101.0, 19.0),
    ("NeoPixel", 129.0, 20.2),
    ("Ring 16", 129.0, 17.8),
    ("Power", -42.0, 17.9),
    ("5V DC", -42.0, 20.2),
    ("Ground", -133.0, 19.0),
)
CAPS = (
    *((20.07, 3.81, 11.3), (3.91, -20.12, 281.3), (-11.42, -17.0, 235.3)),
    *((11.43, 16.94, 56.3), (-17.03, 11.42, 146.3)),
)
RESISTOR = (-3.84, 19.3, 281.3)

_PCB = plastic("#141414")
_HOUSING = plastic("#1A1A1A")
_WHITE = plastic("#E6E8EA")
_CERAMIC = plastic("#B58A5A")
_RESISTOR = plastic("#2A2A2E")
_GOLD = gold()
_TIN = tin()


def _pin_y(lead):
    # Lead 1 (+Y) = GND, Lead 2 = 5V, Lead 3 = DIN, Lead 4 (-Y) = DOUT
    return (2.5 - lead) * PITCH


def neopixel_ring_16_anchors():
    return [
        glb.Anchor(
            lead,
            f"pin-{lead}",
            (PIN_TIP_X, _pin_y(lead), PIN_Z),
            axis=(-1.0, 0.0, 0.0),
            also=(f"housing-{lead}",),
        )
        for lead in range(1, 5)
    ]


def _board():
    ring = cyl_z(0, 0, BACK, PCB_T, OUTER_R) - cyl_z(0, 0, -0.2, PCB_T + 0.2, INNER_R)
    long, mid = abs(HDR_X_OUTER - (-19.0)), (HDR_X_OUTER + (-19.0)) / 2.0
    tab = box(mid, 0, (PCB_T + BACK) / 2.0, long, 4 * PITCH + 1.6, PCB_T - BACK)
    return fuse([ring, tab]).clean()


def _ra_pin(y):
    back = PIN_BEND_X + PIN_W / 2.0
    horiz = box((PIN_TIP_X + back) / 2.0, y, PIN_Z, back - PIN_TIP_X, PIN_W, PIN_W)
    vert = box(PIN_BEND_X, y, PIN_Z / 2.0, PIN_W, PIN_W, PIN_Z)
    return fuse([horiz, vert]).clean()


def _pads(z):
    return [face for x, y in PADS for face in board.ring(x, y, z, 0.42, 0.9, 10)]


def _print():
    """The names on the LED side, and at the header's pins."""
    faces = []
    for name, x, y, size, turn in NAMES:
        faces.append(mark.print_face(x, y, PCB_T + mark.PRINT_T, name, size * 1.5, turn))
    for lead, name in enumerate(HEADER_NAMES, start=1):
        faces += mark.lines(HDR_X_OUTER + HDR_W / 2.0, _pin_y(lead), HDR_Z0 + HDR_W, name, 1.0, fit=2.0)
    return paint(bd.Compound(faces), "print", _WHITE)


def _back():
    words = []
    for name, angle, radius in BACK_NAMES:
        x, y = radius * math.cos(math.radians(angle)), radius * math.sin(math.radians(angle))
        turn = angle - 90.0 if angle > 0 else angle + 90.0
        words.append(mark.print_face(x, y, mark.PRINT_T, name, 1.6, turn))
    pads = [face for x, y in PADS for face in board.ring(-x, y, 0.0, 0.42, 0.9, 10)]
    return [
        paint(board.under(words, BACK), "back-print", _WHITE),
        paint(board.under(pads, BACK - 0.01), "back-pads", _GOLD),
    ]


def _chips():
    """The capacitors between the LEDs and the data line's resistor."""
    caps = [bd.Pos(x, y, PCB_T + 0.4) * bd.Rot(0, 0, turn) * bd.Box(1.6, 0.8, 0.8) for x, y, turn in CAPS]
    x, y, turn = RESISTOR
    resistor = bd.Pos(x, y, PCB_T + 0.23) * bd.Rot(0, 0, turn) * bd.Box(1.6, 0.8, 0.45)
    return [paint(bd.Compound(caps), "caps", _CERAMIC), paint(resistor, "r1", _RESISTOR)]


def neopixel_ring_16_shape():
    children = [
        paint(_board(), "pcb", _PCB),
        paint(bd.Compound(_pads(PCB_T + 0.01)), "pads", _GOLD),
        _print(),
        *_back(),
        *_chips(),
    ]
    for lead in range(1, 5):
        y = _pin_y(lead)
        children.append(
            paint(box(HDR_X_OUTER + HDR_W / 2.0, y, PIN_Z, HDR_W, PITCH, HDR_W), f"housing-{lead}", _HOUSING)
        )
        children.append(paint(_ra_pin(y), f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label="neopixel_ring_16")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(neopixel_ring_16_shape(), "neopixel-ring-16", neopixel_ring_16_anchors(), Path(sys.argv[1]))
