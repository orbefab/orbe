# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue 32 x 20 mm MQ-2 gas sensor board, "Flying-Fish" on top and "MH MQ Sensor" below.

Part frame: z = 0 is where the trimmer under the board ends, the board above it, the sensor on
top, the header toward +X. VCC is at -Y, then GND, DO and AO at +Y, leads 1 to 4, as the print on
the underside says. The header hangs under the board and its pins point past the end. Each lead is
anchored at its pin's tip.

The size is SunFounder's. The holes, the print and the parts' places are read off photos of both
sides (`# verify`). The sensor, the chip, the trimmer, the LEDs, the resistors and the capacitors
are their own models. The small parts are all on the underside.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, mark, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, THICK = 32.0, 20.0, 1.6
UNDER = 5.0  # the board's underside, over the trimmer's 4.88
TOP = UNDER + THICK
HOLES = [(x, y) for x in (-13.5, 13.7) for y in (-7.8, 7.8)]  # verify
HOLE_R = 1.5  # verify
SENSOR_X = -3.4  # verify
PADS = [(x, side * y) for x, y in ((-3.3, 3.4), (0.0, 4.9), (3.3, 3.4)) for side in (-1, 1)]  # as the sensor's pins
LEG_X, TIP_X = 14.2, 22.5  # verify
NAMES = (("VCC", -1), ("GND", 0), ("DO", 1), ("AO", 2))
VIAS = ((7.4, -3.1), (7.4, -8.2), (9.95, -5.65))  # where the trimmer's legs come through
# What the underside prints a frame round: x, y, half long, half wide.
FRAMES = (
    (-12.5, 3.1, 1.4, 0.8),
    (-12.5, 0.05, 1.4, 0.8),
    (-12.5, -3.0, 1.4, 0.8),
    (-5.3, 8.6, 1.4, 0.8),
    (-0.3, 8.6, 1.9, 0.95),
    (5.3, 8.6, 1.4, 0.8),
    (-5.3, -8.3, 1.4, 0.8),
    (-0.3, -8.3, 1.9, 0.95),
    (9.5, -0.5, 1.4, 0.8),
)  # verify

_PCB = plastic("#1B4F9C", roughness=0.4)
_COPPER = plastic("#143E7C", roughness=0.35)  # copper under the blue paint
_WHITE = plastic("#F0EFEC")
_BLACK = plastic("#1A1A1A")
_TIN = tin()


def _y(k):
    return (k - 0.5) * header.PITCH


def _frame(x, y, a, b, z, wide=0.15):
    return mark.track([(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], z, wide)


def _below(faces):
    """`faces` drawn from above at z = 0, turned to face down on the underside, each where it was."""
    return bd.Pos(0, 0, UNDER) * (bd.Rot(180, 0, 0) * bd.Compound(list(faces)))


def _board():
    solid = box(0, 0, UNDER + THICK / 2.0, LONG, WIDE, THICK)
    for x, y in HOLES:
        solid -= cyl_z(x, y, UNDER - 0.2, TOP + 0.2, HOLE_R)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((13.4, -1.27), (11.6, -2.4), (8.6, -2.4), (7.4, -3.1)),
        ((13.4, -3.81), (11.8, -7.0), (10.4, -8.6), (7.4, -8.2)),
        ((13.4, 1.27), (11.6, 1.27), (10.6, 0.4), (8.0, 0.4)),
        ((13.4, 3.81), (11.8, 5.6), (9.0, 8.4), (2.0, 9.4)),
    ):
        faces += mark.track(run, TOP, 0.4)
    # The underside, seen from above. `_below` keeps x and turns y over.
    for run in (
        ((-11.4, 3.1), (-9.4, 3.1), (-7.4, 3.4)),
        ((-11.4, 0.05), (-9.0, 0.05), (-6.0, 4.2), (-4.0, 4.9)),
        ((-4.2, 8.6), (-2.2, 8.6)),
        ((1.6, 8.6), (4.0, 8.6)),
        ((-4.2, -8.3), (-2.2, -8.3)),
        ((6.4, 8.6), (8.6, 7.4), (10.6, 5.0), (12.8, 3.81)),
        ((10.6, -0.5), (12.8, -1.27)),
    ):
        faces += _below(mark.track([(x, -y) for x, y in run], 0.0, 0.4)).faces()
    return paint(bd.Compound(faces), "copper", _COPPER)


def _pads():
    faces = []
    for x, y in HOLES:
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.35, 14)
    for x, y in VIAS:
        faces += header.solder(x, y, TOP)
    for k in (-1, 0, 1, 2):
        faces += header.solder(LEG_X, _y(k), TOP)
    under = []
    for x, y in PADS:
        under += header.solder(SENSOR_X + x, -y, 0.0)
    faces += _below(under).faces()
    return paint(bd.Compound(faces), "solder", SOLDER)


def _top_print():
    return paint(bd.Compound(mark.lines(9.4, 3.4, TOP + 0.03, "Flying-Fish", 1.3, 90)), "print", _WHITE)


def _under_print():
    faces = []
    for name, k in NAMES:
        faces += mark.lines(12.05, -_y(k), 0.03, name, 1.0, 90, fit=1.95)
    faces += mark.lines(SENSOR_X, 1.9, 0.03, "MH", 1.5)
    faces += mark.lines(SENSOR_X, -0.3, 0.03, "MQ Sensor", 1.35)
    faces += mark.lines(-0.3, -6.9, 0.03, "DOUT LED", 1.0)
    faces += mark.lines(-0.8, 6.6, 0.03, "POWER LED", 1.0)
    for x, y, a, b in FRAMES:
        faces += _frame(x, -y, a, b, 0.03)
    return paint(_below(faces), "print-below", _WHITE)


def _header():
    """The row under the board: its plastic, and the legs that come down through the board."""
    children, anchors = [], []
    low = UNDER - header.PITCH
    axis = low - header.BEND
    for lead, k in enumerate((-1, 0, 1, 2), 1):
        y = _y(k)
        plastic_box = box(LEG_X, y, (low + UNDER) / 2.0, header.PITCH, header.PITCH, header.PITCH)
        leg = box(LEG_X, y, (axis + TOP + 0.6) / 2.0, header.PIN, header.PIN, TOP + 0.6 - axis)
        run = box((LEG_X + TIP_X) / 2.0, y, axis, TIP_X - LEG_X + header.PIN, header.PIN, header.PIN)
        children.append(paint(plastic_box, f"housing-{lead}", _BLACK))
        children.append(paint((leg + run).clean(), f"pin-{lead}", _TIN))
        end = (TIP_X + header.PIN / 2.0, y, axis)
        anchors.append(glb.Anchor(lead, f"pin-{lead}", end, axis=(1.0, 0.0, 0.0), also=(f"housing-{lead}",)))
    return children, anchors


def gas_sensor_mq2_anchors():
    return _header()[1]


def gas_sensor_mq2_shape():
    children = [_board(), _copper(), _pads(), _top_print(), _under_print(), *_header()[0]]
    return bd.Compound(children=children, label="gas_sensor_mq2")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gas_sensor_mq2_shape(), "gas-sensor-mq2", gas_sensor_mq2_anchors(), Path(sys.argv[1]))
