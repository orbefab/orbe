# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue NEO-6M GPS board sold as GY-NEO6MV2, printed GY-GPS6MV2, and its antenna on a cable.

Part frame: z = 0 is the table under the solder of the header, the parts facing +Z, the header toward
+Y. VCC is at -X, then RX, TX and GND, leads 1 to 4, each anchored at its pin's tip. The antenna lies
at +X with its white face up, at the end of a grey cable from the gold plug.

The size, the holes, the print and the parts' places are read off a straight-down photo by its 2.54 mm
pin pitch (`# verify`). The receiver, the regulator, the LED, the resistors and the capacitors are
their own models. The cell, the memory chip, the diode, the coil, the plug and the antenna are drawn
here.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, ic, mark, paint
from cad.color import gold, nickel, plastic, tin
from cad.geom import box, cyl_z, fillet_polyline
from cad.header import SOLDER

LONG, WIDE, THICK = 26.0, 35.5, 1.2  # verify
UNDER = 1.2  # room for the header's solder  # verify
TOP = UNDER + THICK
HOLES = ((-10.4, 15.3), (10.0, 15.3), (-10.4, -15.3), (10.0, -15.3))  # verify
HOLE_R = 1.6  # verify
PLAIN = (-1.9, -14.6, 2.1)  # verify
PIN_X = (-4.16, -1.62, 0.92, 3.46)  # verify
PIN_Y, TIP_Y = 16.2, 25.0
NAMES = ("VCC", "RX", "TX", "GND")
CELL = (-10.25, 9.9)  # verify
MEMORY = (-11.1, -2.6)  # verify
DIODE = (-4.75, 10.5)  # verify
COIL = (4.5, -10.9)  # verify
PLUG = (5.4, -14.7)  # verify
ANTENNA = (33.0, 1.0)
CABLE_Z = TOP + 1.2

_PCB = plastic("#0F5FA6", roughness=0.4)
_COPPER = plastic("#0B4C88", roughness=0.35)  # copper under the blue paint
_WHITE = plastic("#F0EFEC")
_BLACK = plastic("#1A1A1A")
_TIN = tin()
_GOLD = gold()
_STEEL = nickel("#C9CBCD")
_MARK = plastic("#7C7E80")
_CERAMIC = plastic("#E3B49C", roughness=0.6)
_SILVER = plastic("#F1F0EA", roughness=0.5)
_GREEN = plastic("#2C7A45", roughness=0.5)
_CABLE = plastic("#9A9C9E")


def _board():
    solid = box(0, 0, UNDER + THICK / 2.0, LONG, WIDE, THICK)
    for x, y in HOLES:
        solid -= cyl_z(x, y, UNDER - 0.2, TOP + 0.2, HOLE_R)
    solid -= cyl_z(PLAIN[0], PLAIN[1], UNDER - 0.2, TOP + 0.2, PLAIN[2])
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((-4.16, 15.0), (-3.4, 12.6), (-1.9, 11.6)),
        ((-1.62, 15.0), (-1.2, 13.1), (3.3, 13.1), (4.3, 12.2), (4.3, 9.0), (3.4, 8.0), (-3.9, 8.0), (-3.9, 5.2)),
        ((0.92, 15.0), (1.3, 13.8), (3.9, 13.8), (5.0, 12.6), (5.0, 8.6), (3.7, 7.3), (-2.8, 7.3), (-2.8, 5.2)),
        ((-7.0, 9.3), (-7.0, 7.0), (-6.1, 6.2), (-6.1, 5.2)),
        ((-5.2, -8.7), (-5.2, -9.4), (-6.0, -10.2), (-9.4, -10.2)),
        ((5.6, -8.7), (5.6, -13.0)),
    ):  # verify
        faces += mark.track(run, TOP, 0.3)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _solder():
    faces = []
    for x, y in HOLES:
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.5, 16)
    for x in PIN_X:
        faces += header.solder(x, PIN_Y, TOP)
    under = [face for x in PIN_X for face in header.solder(-x, PIN_Y, 0.0)]
    for x, y in HOLES:
        under += board.ring(-x, y, 0.02, HOLE_R, HOLE_R + 0.5, 16)
    faces += board.under(under, UNDER).faces()
    return paint(bd.Compound(faces), "solder", SOLDER)


def _print():
    ink = TOP + 0.03
    faces = []
    for x, name in zip((-4.85, -1.62, 0.92, 3.9), NAMES, strict=True):  # verify
        faces += mark.lines(x, 14.2, ink, name, 1.0)
    faces += mark.lines(10.2, -0.5, ink, "GY-GPS6MV2", 1.3, -90)
    return paint(bd.Compound(faces), "print", _WHITE)


def _cell():
    x, y = CELL
    ink = mark.strokes(x, y + 0.2, TOP + 2.0, "+", 1.4)
    return [
        paint(box(x + 0.4, y - 0.1, TOP + 0.08, 4.8, 5.0, 0.16), "cell-tabs", _TIN),
        paint(cyl_z(x, y, TOP + 0.3, TOP + 2.0, 2.4), "cell", _STEEL),
        paint(bd.Compound(ink), "cell-print", _MARK),
    ]


def _memory():
    children, _ = ic.gullwing((3.0, 4.4, 1.0), 0.1, 6.4, ic.dual_row(8, 0.65), (0.25, 0.15), dot=False)
    at = bd.Pos(MEMORY[0], MEMORY[1], TOP)
    body, *feet = [at * child for child in children]
    return [
        paint(body, "memory", _BLACK),
        paint(bd.Compound(feet), "memory-leads", _TIN),
        ic.dimple(MEMORY[0] - 0.95, MEMORY[1] - 1.6, TOP + 1.1, 0.25),
    ]


def _small():
    x, y = DIODE
    feet = [box(x + a, y + b, TOP + 0.08, 0.45, 0.6, 0.16) for a, b in ((-0.4, -1.05), (0.4, -1.05), (0, 1.05))]
    cx, cy = COIL
    ends = [box(cx + side * 1.05, cy, TOP + 0.5, 0.45, 1.3, 1.0) for side in (-1, 1)]
    return [
        paint(box(x, y, TOP + 0.55, 1.3, 1.6, 0.9), "diode", _BLACK),
        paint(bd.Compound(feet), "diode-leads", _TIN),
        paint(box(cx, cy, TOP + 0.5, 1.65, 1.3, 0.98), "coil", _WHITE),
        paint(bd.Compound(ends), "coil-ends", _TIN),
    ]


def _plug():
    """The small gold plug pushed on its socket, its tail and the cable to the antenna."""
    x, y = PLUG
    socket = box(x, y, TOP + 0.2, 2.6, 2.6, 0.4)
    tabs = [box(x, y + side * 1.55, TOP + 0.06, 2.2, 0.8, 0.12) for side in (-1, 1)]
    cap = cyl_z(x, y, TOP + 0.4, TOP + 1.75, 1.4) + box(x + 1.9, y, TOP + 1.15, 2.0, 1.5, 1.1)
    ax, ay = ANTENNA
    path = fillet_polyline([(x + 2.8, y, CABLE_Z), (ax, y, CABLE_Z), (ax, ay - 11.4, CABLE_Z)], 2.4)
    start = bd.Plane(origin=(x + 2.8, y, CABLE_Z), z_dir=(1, 0, 0))
    cable = bd.sweep(start * bd.RegularPolygon(0.6, 8), path=path)
    return [
        paint(socket, "socket", _WHITE),
        paint(bd.Compound(tabs), "socket-tabs", _TIN),
        paint(cap, "plug", _GOLD),
        paint(cable, "cable", _CABLE),
    ]


def _antenna():
    """A 25 mm square of ceramic with a silver face, on a green board over a metal can."""
    x, y = ANTENNA
    can, green, top = 3.0, 3.9, 7.9  # verify
    slab = bd.extrude(bd.Plane.XY.offset(green) * (bd.Pos(x, y) * bd.RectangleRounded(25, 25, 2.5)), top - green)
    face = bd.Plane.XY.offset(top + 0.02) * (bd.Pos(x, y) * bd.RectangleRounded(20.5, 20.5, 1.5))
    return [
        paint(box(x, y, can / 2.0, 21.0, 22.4, can), "antenna-can", _STEEL),
        paint(box(x, y, (can + green) / 2.0, 25.0, 25.0, green - can), "antenna-board", _GREEN),
        paint(slab, "antenna-ceramic", _CERAMIC),
        paint(face, "antenna-face", _SILVER),
        paint(cyl_z(x + 1.6, y, top, top + 0.35, 1.1), "antenna-solder", _TIN),
    ]


def _header():
    """The row on the board's top, its plastic over the edge and its legs down through the board."""
    children, anchors = [], []
    axis = TOP + header.PITCH / 2.0
    for lead, x in enumerate(PIN_X, 1):
        housing = box(x, 18.0, axis, header.PITCH, header.PITCH, header.PITCH)
        run = box(x, (PIN_Y + TIP_Y) / 2.0, axis, header.PIN, TIP_Y - PIN_Y + header.PIN, header.PIN)
        leg = box(x, PIN_Y, (axis + UNDER) / 2.0 - 0.3, header.PIN, header.PIN, axis - UNDER + 0.6)
        children.append(paint(housing, f"housing-{lead}", _BLACK))
        children.append(paint((run + leg).clean(), f"pin-{lead}", _GOLD))
        end = (x, TIP_Y + header.PIN / 2.0, axis)
        anchors.append(glb.Anchor(lead, f"pin-{lead}", end, axis=(0.0, 1.0, 0.0), also=(f"housing-{lead}",)))
    return children, anchors


def gy_neo6mv2_anchors():
    return _header()[1]


def gy_neo6mv2_shape():
    children = [_board(), _copper(), _solder(), _print(), *_cell(), *_memory(), *_small(), *_plug(), *_antenna()]
    return bd.Compound(children=[*children, *_header()[0]], label="gy_neo6mv2")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_neo6mv2_shape(), "gy-neo6mv2", gy_neo6mv2_anchors(), Path(sys.argv[1]))
