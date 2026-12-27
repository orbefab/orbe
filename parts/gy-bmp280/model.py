# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BMP280-3.3 pressure sensor breakout: the board, its copper, solder and print.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 15.0 x 11.5 mm, centred on the origin, 6-pin header along the -Y edge
(pin 1 VCC at -X to pin 6 SDO at +X). The BMP280, resistors, capacitors
and header are their own models, placed by part.jsonc.

The board prints its pin names on the underside only, so the top names no
pin. Seen from below with the header at the bottom, VCC is on the right.

The domoticx.net notes list the module size as 11.5 x 15 mm with 2.54 mm
pin pitch (its size photo labels the board 15.5 x 12 mm). Holes, copper,
print and part positions are measured off module photos, with the header's
2.54 mm pitch as the scale:
  top: https://www.pixelelectric.com/sensors/load-pressure-flow-vibration/
       load-pressure-force-flex-sensor/gy-bmp280-atmospheric-pressure-sensor/
  underside: https://ampere-electronics.com/product/gy-bmp280-3-3-pressure-module/
PCB thickness (1.6 mm) is dimensioned by no source.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, plastic, tin
from cad.geom import box, cyl_z, fuse
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import PRINT_T, lines, strokes, track

BOARD_W = 15.0  # domoticx.net/docs/bmp280-information/ ("Module size: 11.5mm*15mm")
BOARD_H = 11.5  # domoticx.net/docs/bmp280-information/
PCB_T = 1.6  # verify: standard FR-4, not stated in the module notes
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T

HOLE_D = 2.8  # verify: from the photos, as are the hole centres and both rings
RING_OD = 3.7
RING_T = 0.04
HOLES = ((-5.0, 2.9), (5.0, 2.9))

HEADER_Y = -4.48  # part.jsonc "layout"
PIN_X = tuple((k - 2.5) * PITCH for k in range(6))
PAD_OD = 1.75  # verify
NAMES = ("VCC", "GND", "SCL", "SDA", "CSB", "SDO")

# Where part.jsonc places the chips, for the solder under them and the print on them.
SENSOR = (0.0, 2.05)
RESISTORS = tuple((x, -1.7) for x in (-1.8, 0.0, 1.8, 3.6))
C_IO = (-3.6, -1.7)
C_VDD = (0.0, 4.5)
RESISTOR_T = 0.45  # parts/resistor-0603

# Copper that shows through the mask, seen from the top, and its vias. verify
TOP_TRACKS = (
    ((-6.55, -3.81), (-6.71, -3.34), (-6.57, -1.62), (-5.6, -0.59), (-3.84, -0.54)),
    ((-4.13, -4.13), (-4.73, -3.99), (-6.02, -2.36), (-5.97, -1.76), (-5.3, -1.07), (-3.88, -1.14)),
    ((-3.1, -0.62), (-2.86, 0.64), (-2.1, 1.62), (-1.27, 1.76)),
    ((-1.3, -4.34), (-1.68, -3.25), (-1.85, -2.78)),
    ((6.01, -4.49), (6.68, -3.8), (6.83, -2.01), (6.33, -1.51), (4.04, -1.27)),
    ((3.78, -4.49), (2.54, -3.0), (2.49, -1.11), (1.32, 0.21), (0.32, 0.54)),
    ((3.47, -1.67), (1.36, 0.81), (1.15, 1.44)),
    ((1.21, 2.26), (1.56, 2.3), (2.36, 1.31), (2.35, -0.35), (3.23, -1.26)),
    ((-0.14, 3.9), (0.21, 3.27), (1.01, 3.03), (0.85, 2.82)),
)
TOP_VIAS = (
    (-1.86, 2.87), (-1.18, -0.14), (-0.28, -0.15), (1.54, 2.98), (1.78, 0.54), (2.03, 4.21),
    (-2.15, 4.22), (-6.54, 0.41), (-3.83, 0.29), (3.71, 0.42), (6.36, 0.45), (5.03, -3.26),
)  # fmt: skip

# The underside's copper, vias and print are in the frame seen from below, header at
# the bottom: u is -x, so VCC's pin is at the right.
UNDER_TRACKS = (
    ((1.96, 2.82), (1.29, 3.01), (-1.13, 3.23), (-1.57, 2.93)),
    ((1.26, -0.06), (1.43, -0.8), (1.39, -3.55), (1.27, -4.45)),
    ((0.41, -0.06), (0.34, -2.22), (-0.56, -3.17), (-1.27, -4.45)),
)
UNDER_VIAS = (
    (6.33, 0.39), (5.11, -3.14), (3.85, 0.42), (2.24, 4.22), (-1.85, 4.34), (-3.62, 0.55),
    (-6.42, 0.56), (-5.02, -3.28), (1.96, 2.82), (-1.57, 2.93), (1.26, -0.06), (0.41, -0.06),
)  # fmt: skip
NAME_SIZE = 1.0
NAME_END = -3.1  # each pin name reads toward its pad and ends here
# "GY-BM", "E/P" and "280" are the model number, broken over three lines, upside down
# to a reader of the pin names. The squares beside "E/P" mark which sensor is fitted.
BLOCK = (("GY-BM", 0.2, 0.74), ("E/P", 0.12, 1.98), ("280", 0.18, 3.4))
BLOCK_SIZE = 0.9
TICKS = ((2.0, 1.98), (-1.75, 1.98))
TICK = 0.75

_PURPLE = plastic("#5A1E61")
_COPPER = plastic("#7E3484")  # copper under the purple mask
_VIA = plastic("#2C0E31")
_SILK = plastic("#F4F1E8")
_MARK = plastic("#E8E8E8")
_GOLD = gold()
_TIN = tin()


def _ring(x, y, z0, z1, outer, inner):
    return cyl_z(x, y, z0, z1, outer / 2.0) - cyl_z(x, y, z0 - 0.1, z1 + 0.1, inner / 2.0)


def _copper(tracks, vias, z):
    """Tracks and via dots over a face at `z`, under the print."""
    runs = [face for points in tracks for face in track(points, z - 0.012, 0.22)]
    dots = [bd.Pos(x, y, z + 0.012) * bd.Circle(0.19).face() for x, y in vias]
    return runs, dots


def _board():
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    rings = []
    for x, y in HOLES:
        pcb -= cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0)
        rings.append(_ring(x, y, TOP, TOP + RING_T, RING_OD, HOLE_D))
        rings.append(_ring(x, y, BOARD_Z - RING_T, BOARD_Z, RING_OD, HOLE_D))
        rings.append(_ring(x, y, BOARD_Z, TOP, HOLE_D, HOLE_D - 0.1))  # the plated wall
    rings += [_ring(x, HEADER_Y, TOP, TOP + RING_T, PAD_OD, 0.9) for x in PIN_X]
    return pcb, fuse(rings)


def _solder():
    """The joints on the header's pins and under each chip's ends."""
    joints = [face for x in PIN_X for face in solder(x, HEADER_Y, TOP)]
    pads = []
    for x, y in (*RESISTORS, C_IO):
        pads += [box(x, y + side * 0.72, TOP + 0.03, 0.95, 0.5, 0.06) for side in (-1, 1)]
    x, y = C_VDD
    pads += [box(x + side * 0.72, y, TOP + 0.03, 0.5, 0.95, 0.06) for side in (-1, 1)]
    x, y = SENSOR
    pads += [
        box(x + (k - 1.5) * 0.65, y + side * 1.12, TOP + 0.03, 0.32, 0.35, 0.06) for k in range(4) for side in (-1, 1)
    ]
    return joints, pads


def _values():
    """ "103", 10 kohm, along each resistor."""
    z = TOP + RESISTOR_T
    return [face for x, y in RESISTORS for face in strokes(x, y, z, "103", 0.5, 270.0, fit=0.88)]


def _underside():
    """What shows from below, drawn facing up in its own frame and then turned over."""
    names = []
    for k, name in enumerate(NAMES):
        names += lines(-PIN_X[k], NAME_END, 0.0, name, NAME_SIZE, 270.0, start=1.0)
    for word, u, v in BLOCK:
        names += lines(u, v, 0.0, word, BLOCK_SIZE, 180.0)
    names += [bd.Pos(u, v, PRINT_T) * bd.Rectangle(TICK, TICK).face() for u, v in TICKS]
    runs, dots = _copper(UNDER_TRACKS, UNDER_VIAS, 0.0)
    turn = bd.Pos(0, 0, BOARD_Z) * bd.Rot(0, 180, 0)
    return [turn * bd.Compound(faces) for faces in (names, runs, dots)]


def gy_bmp280_shape():
    pcb, rings = _board()
    joints, pads = _solder()
    runs, dots = _copper(TOP_TRACKS, TOP_VIAS, TOP)
    names, under_runs, under_dots = _underside()
    return bd.Compound(
        children=[
            paint(pcb, "pcb", _PURPLE),
            paint(rings, "rings", _GOLD),
            paint(bd.Compound(joints), "joints", SOLDER),
            paint(fuse(pads), "pads", _TIN),
            paint(bd.Compound(runs), "tracks", _COPPER),
            paint(bd.Compound(dots), "vias", _VIA),
            paint(under_runs, "tracks-under", _COPPER),
            paint(under_dots, "vias-under", _VIA),
            paint(names, "silk", _SILK),
            paint(bd.Compound(_values()), "values", _MARK),
        ],
        label="gy_bmp280",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bmp280_shape(), "gy-bmp280", None, Path(sys.argv[1]))
