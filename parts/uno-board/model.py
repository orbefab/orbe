# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Uno R3 compatible board's bare PCB: the outline, its holes and the printed names.

Part frame: the board's underside on z = 0 and its top at z = UNO_PCB_T, the
outline's bounding box centred on the origin, seen from the top with the
USB and power jacks at -X and the digital header along +Y. Every part on it
is its own model, placed by the board's layout. The board has no leads of
its own.

Lengths below are (u, w): u from the jack edge toward the notched edge, w
from the power and analog edge toward the digital edge. RobotDyn's UNO R3
CH340G dimension diagram (14 Jun 2017) gives the board, 68.58 x 53.34, the
four Φ3.2 holes, and the header rows: NC at u = 27.95, A0 to A5 from
50.81 to 63.51, SCL at 18.76, a 4.10 gap between D8 and D7, D0 at 63.50.
The diagram prints the header rows 2.55 from the long edges. This model
places them 2.54 mm in, one pitch. It dimensions the w of the two holes at
the notched end, 7.63 and 35.57, and `MOUNTING` uses those. It does not
dimension the w of the two jack-end holes or the u of the two notched-end
holes, the notched edge, or the second row of holes inside each header.
Those are measured (`# measured`).

The names are the diagram's and those in "Noname clone of Arduino Uno - top.jpg"
on Wikimedia Commons, which also shows the tinned rings of the second row of holes.
On this board the DIP socket leaves less room at the power side, so the names there
are smaller. The board's own name and the makers' are left out.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import cyl_z
from cad.header import SOLDER
from cad.mark import PRINT_T, lines, track

UNO_L = 68.58
UNO_W = 53.34
UNO_PCB_T = 1.6
PITCH = 2.54

OUTLINE = (  # measured: the notched edge's steps and corners
    (0.0, 0.0),
    (66.04, 0.0),
    (66.04, 2.54),
    (UNO_L, 5.08),
    (UNO_L, 38.1),
    (66.7, 40.0),
    (66.7, 50.8),
    (64.16, UNO_W),
    (0.0, UNO_W),
)
MOUNTING_D = 3.2
# (u, w). The diagram dimensions the jack-end u (13.97, 15.24) and the notched-end w (7.63, 35.57).
MOUNTING = ((13.97, 2.54), (15.24, 50.8), (66.04, 7.63), (66.04, 35.57))

INNER_DIGITAL_W = 48.3  # measured
INNER_POWER_W = 6.0  # measured
VIA_D = 1.0
VIA_RING_D = 1.7  # measured
VIA_SIDES = 12

DIGITAL_HIGH = ("SCL", "SDA", "AREF", "GND", "13", "12", "~11", "~10", "~9", "8")
DIGITAL_LOW = ("7", "~6", "~5", "4", "~3", "2", "TX>1", "RX<0")
POWER = (" ", "IOREF", "RESET", "3.3V", "5V", "GND", "GND", "VIN")
ANALOG = ("A0", "A1", "A2", "A3", "A4", "A5")
NAME_IN = 1.1  # from a hole's centre to the end of its name
DIGITAL_SIZE = 1.1
POWER_SIZE = 0.85
# u, w, word, size, rotation. The words along the pins have a line between them and the names.
WORDS = (
    (44.7, 42.7, "DIGITAL (PWM~)", 1.3, 0),
    (43.2, 10.4, "POWER", 0.95, 0),
    (57.2, 10.2, "ANALOG IN", 1.1, 0),
    (12.0, 50.6, "RESET", 0.85, 90),
    (65.36, 33.0, "ICSP", 0.9, 0),
)
RULES = (((27.6, 43.9), (59.5, 43.9)), ((39.4, 9.65), (47.0, 9.65)), ((49.6, 9.1), (64.8, 9.1)))
RULE_WIDE = 0.2
LEDS = (("ON", 42.2), ("RX", 35.8), ("TX", 29.4), ("L", 23.2))  # measured, beside the LED column
LED_LEGEND_U = 27.9

_BLUE = plastic("#1458A8")
_WHITE = plastic("#F4F1E8")


def _xy(u, w):
    return u - UNO_L / 2.0, w - UNO_W / 2.0


def _row(u0, count):
    return [u0 + k * PITCH for k in range(count)]


DIGITAL_HIGH_U = _row(18.76, len(DIGITAL_HIGH))
DIGITAL_LOW_U = _row(63.50 - 7 * PITCH, len(DIGITAL_LOW))
POWER_U = _row(27.95, len(POWER))
ANALOG_U = _row(50.81, len(ANALOG))


def _board():
    with bd.BuildSketch() as sketch:
        bd.Polygon(*[_xy(u, w) for u, w in OUTLINE], align=None)
    pcb = bd.extrude(sketch.sketch, amount=UNO_PCB_T)
    for u, w in MOUNTING:
        x, y = _xy(u, w)
        pcb -= cyl_z(x, y, -0.4, UNO_PCB_T + 0.4, MOUNTING_D / 2.0)
    via = bd.extrude(bd.RegularPolygon(VIA_D / 2.0, VIA_SIDES), amount=UNO_PCB_T)
    pcb = pcb.cut(*[bd.Pos(x, y) * via for x, y in _vias()])
    return paint(pcb, "pcb", _BLUE)


def _vias():
    rows = ((INNER_DIGITAL_W, DIGITAL_HIGH_U + DIGITAL_LOW_U), (INNER_POWER_W, POWER_U + ANALOG_U))
    return [_xy(u, w) for w, us in rows for u in us]


def _names():
    faces = []

    def name(u, w, word, size, rotation, **how):
        faces.extend(lines(*_xy(u, w), UNO_PCB_T, word, size, rotation, **how))

    for u, word in zip(DIGITAL_HIGH_U + DIGITAL_LOW_U, DIGITAL_HIGH + DIGITAL_LOW, strict=True):
        name(u, INNER_DIGITAL_W - NAME_IN, word, DIGITAL_SIZE, 90, start=1.0)
    for u, word in zip(POWER_U + ANALOG_U, POWER + ANALOG, strict=True):
        name(u, INNER_POWER_W + NAME_IN, word, POWER_SIZE, 90, start=0.0, fit=3.2)
    for word, w in LEDS:
        name(LED_LEGEND_U, w, word, 0.9, 0)
    for word in WORDS:
        name(*word)
    for ends in RULES:
        faces.extend(track([_xy(*end) for end in ends], UNO_PCB_T, RULE_WIDE))
    return paint(bd.Compound(faces), "names", _WHITE)


def _rings():
    ring = bd.RegularPolygon(VIA_RING_D / 2.0, VIA_SIDES).face() - bd.RegularPolygon(VIA_D / 2.0, VIA_SIDES).face()
    faces = [bd.Pos(x, y, UNO_PCB_T + PRINT_T) * ring for x, y in _vias()]
    return paint(bd.Compound(faces), "rings", SOLDER)


def uno_board_shape():
    return bd.Compound(children=[_board(), _names(), _rings()], label="uno_board")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(uno_board_shape(), "uno-board", None, Path(sys.argv[1]))
