# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BMP280-3.3 pressure sensor breakout: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 15.0 x 11.5 mm, centred on the origin, 6-pin header along the -Y edge
(pin 1 VCC at -X to pin 6 SDO at +X), matching the photos at
startingelectronics.org/pinout/GY-BMP280-pressure-sensor-module/ and
domoticx.net/docs/bmp280-information/. The BMP280, resistors, capacitors
and header are their own models.

What the board itself shows, from the module photos (the maker publishes no
drawing, so places are read off the top view at startingelectronics.org and
the three pictures at ampere-electronics.com/product/gy-bmp280-3-3-pressure-module/):
- top, the component side: purple mask with no print at all, six plated pin
  holes along the -Y edge with solder at each pin, two plated mounting holes,
  copper lines under the mask and a few small via dots;
- underside: the six pin names VCC GND SCL SDA CSB SDO, each inboard of its
  pin and read from the board's interior toward the edge, and the maker's
  legend "GY-BM", "E/P" between two small squares, and "280" in three lines.
  The underside print reads the right way round when the board is turned over
  about its Y axis.

The domoticx.net notes list the module size as 11.5 x 15 mm with 2.54 mm
pin pitch (its size photo labels the board 15.5 x 12 mm). PCB thickness
(1.6 mm), pin-hole and mounting-hole diameters, the plating's thickness and
the print's size are not dimensioned by either source and follow the photos.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, plastic
from cad.geom import box, cyl_z, fuse
from cad.header import PITCH, PLASTIC, SOLDER, solder
from cad.mark import lines, track

BOARD_W = 15.0  # domoticx.net/docs/bmp280-information/ ("Module size: 11.5mm*15mm")
BOARD_H = 11.5  # domoticx.net/docs/bmp280-information/
PCB_T = 1.6  # standard FR-4; not stated in the module notes
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T
# Two M3-sized mounting holes at the +Y corners, read off the top view at
# startingelectronics.org (hole centres 10.2 mm apart, 2.6 mm in from the +Y edge).
HOLE_D = 3.0
RING_OD = 3.8
RING_T = 0.04
HOLES = ((-5.1, 3.1), (5.1, 3.1))
PIN_Y = -4.48  # the pins' row, the same as the header's place in part.jsonc
PIN_HOLE_D = 1.0  # verify
PAD_OD = 1.8  # verify, from the photos
PLATE_T = 0.04  # verify
VIAS = ((-6.55, 0.45), (-3.97, 0.45), (-2.0, 2.87), (3.68, 0.4), (6.4, 0.37), (2.0, 4.31))
VIA_D = 0.3  # verify
TRACE_W = 0.25  # verify

NAMES = ("VCC", "GND", "SCL", "SDA", "CSB", "SDO")
NAME_SIZE = 0.9
NAME_FIT = 2.0
NAME_IN = 2.4  # a name's centre, in from its pin
# The legend between the mounting holes: three lines, read along +X from the underside, the
# first nearest the pins.
LEGEND_SIZE = 0.9
LEGEND_LINES = (("GY-BM", 0.8), ("280", 4.0))
LEGEND_MIDDLE_Y = 2.4  # "E/P" and its two squares

_PURPLE = plastic("#5A1E61")
_COPPER = plastic("#6B2C73")  # the mask over a copper line, a shade lighter
_GOLD = gold()
_WHITE = plastic("#F4F1E8")


def _pin_x(lead):
    return (lead - 3.5) * PITCH


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    plating = []

    def plated(x, y, hole, ring_od, barrel=True):
        nonlocal pcb
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, hole / 2.0)
        for lo, hi in ((z0 - RING_T, z0), (z0 + thick, z0 + thick + RING_T)):
            ring = cyl_z(x, y, lo, hi, ring_od / 2.0)
            plating.append(ring - cyl_z(x, y, lo - 0.1, hi + 0.1, hole / 2.0 - PLATE_T))
        if barrel:  # a pin hides the barrel of its own hole
            tube = cyl_z(x, y, z0, z0 + thick, hole / 2.0)
            plating.append(tube - cyl_z(x, y, z0 - 0.1, z0 + thick + 0.1, hole / 2.0 - PLATE_T))

    for x, y in HOLES:
        plated(x, y, HOLE_D, RING_OD)
    for lead in range(1, 7):
        plated(_pin_x(lead), PIN_Y, PIN_HOLE_D, PAD_OD, barrel=False)
    return pcb, fuse(plating)


def _top_print():
    """The copper under the mask and the via dots, flat on the board's top."""
    bus = [(_pin_x(1), PIN_Y), (_pin_x(1), -2.6), (1.9, -2.6)]
    lines_ = [bus]
    lines_ += [[(x, -2.6), (x, -1.74)] for x in (-3.8, -1.9, 0.0, 1.9)]  # VCC to each pull-up and C2
    lines_ += [[(_pin_x(6), PIN_Y), (_pin_x(6), -0.46), (3.8, -0.46)]]  # SDO to its pull-down
    lines_ += [  # each pull-up's far end to its BMP280 pad
        [(-1.9, -0.46), (-1.9, 0.5), (-0.975, 0.5), (-0.975, 1.575)],
        [(0.0, -0.46), (0.0, 0.2), (-0.325, 0.2), (-0.325, 1.575)],
        [(1.9, -0.46), (1.9, 0.8), (0.325, 0.8), (0.325, 1.575)],
    ]
    faces = [face for points in lines_ for face in track(points, TOP, TRACE_W)]
    return paint(bd.Compound(faces), "copper-lines", _COPPER)


def _vias():
    dots = [track([(x - 0.01, y), (x + 0.01, y)], TOP, VIA_D) for x, y in VIAS]
    return paint(bd.Compound([face for dot in dots for face in dot]), "vias", SOLDER)


def _underside():
    """The pin names and the maker's legend, printed on the underside.

    They are drawn on the top as a viewer from above would read them, then the board's print
    is turned over about Y, which keeps each letter right when the board is seen from below.
    A name reads along -Y from the inside of the board toward its pin, and the legend along +X.
    """
    bottom = -BOARD_Z  # turned over, the underside lies at this z
    words = []
    for lead, name in enumerate(NAMES, start=1):
        words += lines(-_pin_x(lead), PIN_Y + NAME_IN, bottom, name, NAME_SIZE, -90.0, fit=NAME_FIT)
    for name, y in LEGEND_LINES:
        words += lines(0.0, y, bottom, name, LEGEND_SIZE, 180.0)
    # "E/P" between two squares, one letter a time, since the slash is not in the font.
    cell = LEGEND_SIZE / 6.0 * 4.0  # a letter's width, and a square's
    gap = LEGEND_SIZE / 6.0 * 1.7
    first = -(5 * cell + 4 * gap) / 2.0

    def at(k):  # a cell's middle, as x before the turn
        return -(first + k * (cell + gap) + cell / 2.0)

    for k, letter in ((1, "E"), (3, "P")):
        words += lines(at(k), LEGEND_MIDDLE_Y, bottom, letter, LEGEND_SIZE, 180.0)
    slash = [(at(2) + cell / 2.0, LEGEND_MIDDLE_Y + 0.45), (at(2) - cell / 2.0, LEGEND_MIDDLE_Y - 0.45)]
    words += track(slash, bottom, LEGEND_SIZE * 0.15)
    for k in (0, 4):
        words += track([(at(k) - 0.15 * cell, LEGEND_MIDDLE_Y), (at(k) + 0.15 * cell, LEGEND_MIDDLE_Y)], bottom, cell)
    turned = bd.Rotation(0, 180, 0) * bd.Compound(words)
    return paint(turned, "underside-print", _WHITE)


def gy_bmp280_shape():
    pcb, plating = _board()
    joints = [face for lead in range(1, 7) for face in solder(_pin_x(lead), PIN_Y, TOP)]
    children = [
        paint(pcb, "pcb", _PURPLE),
        paint(plating, "plating", _GOLD),
        _top_print(),
        _vias(),
        paint(bd.Compound(joints), "solder", SOLDER),
        _underside(),
    ]
    return bd.Compound(children=children, label="gy_bmp280")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bmp280_shape(), "gy-bmp280", None, Path(sys.argv[1]))
