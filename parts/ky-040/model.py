# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""KY-040 rotary encoder module: the bare board and its right-angle header.

Part frame: the board lies flat with its underside on z = 0, centred on the origin. The
outline, 26.2 x 18.63 mm, is the components101 KY-040 dimension drawing
(KY-040-Rotary-Encoder-Dimensions). The 1x5 right-angle header on 2.54 mm sits at the +X edge
with its pins pointing along +X, lead 1 (GND) at -Y to lead 5 (CLK) at +Y, the order the
Handsontec data specs print on the board (CLK, DT, SW, +, GND from the top). The encoder,
its switch and the two 0603 pull-ups (R2, R3) are their own models; the empty R1 pads are
drawn here. Hole size and centres, the header's place and the parts' places follow that
drawing's proportions and are not dimensioned. The 1.6 mm board is standard FR-4.

The names beside the header, the "Rot SW" box round the encoder and the row of three resistor
places along the GND edge follow the photos in Joy-IT's and Handsontec's sheets. Joy-IT's photo
shows all three resistors fitted, while the circuit, after Handsontec's schematic, leaves R1 out.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import gold, plastic, tin
from cad.geom import box, cyl_z, fuse
from cad.header import SOLDER

PCB_L = 26.2  # components101 KY-040 dimension drawing
PCB_W = 18.63  # components101 KY-040 dimension drawing
PCB_T = 1.6  # verify, standard FR-4
HOLE_R = 1.25  # verify, from the drawing's proportions
HOLES = ((-9.0, -7.1), (8.5, -7.1))  # verify

PITCH = 2.54
PIN_W = 0.64
HDR_Y0 = 1.9  # verify, the header's middle pin (SW)
HDR_X = 10.7  # verify, the housing's centre
HDR_W = 2.54
PIN_Z = PCB_T + HDR_W / 2.0
PIN_TIP_X = 17.8  # verify, about 7 mm past the housing
PIN_BEND_X = HDR_X - 0.6

# The three resistor places along the GND edge, R1 to R3.
R_Y = -7.6  # verify, from the photos
R_XS = (0.6, 2.6, 4.6)  # verify
NAMES = ("GND", "+", "SW", "DT", "CLK")
NAME_END = 8.9  # each name ends beside the header

_PCB = plastic("#151A22")
_GOLD = gold("#C8A850")
_HOUSING = plastic("#1A1A1A")
_TIN = tin()
_WHITE = plastic("#F4F1E8")


def _pin_y(lead):
    # Lead 1 GND at -Y, lead 5 CLK at +Y.
    return HDR_Y0 + (lead - 3) * PITCH


def ky_040_anchors():
    return [
        glb.Anchor(
            lead, f"pin-{lead}", (PIN_TIP_X, _pin_y(lead), PIN_Z), axis=(1.0, 0.0, 0.0), also=(f"housing-{lead}",)
        )
        for lead in range(1, 6)
    ]


def _pcb():
    pcb = box(0, 0, PCB_T / 2.0, PCB_L, PCB_W, PCB_T)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, -0.2, PCB_T + 0.2, HOLE_R)
    return pcb


def _rings():
    rings = []
    for x, y in HOLES:
        ring = cyl_z(x, y, PCB_T - 0.02, PCB_T + 0.04, HOLE_R + 0.8)
        rings.append(ring - cyl_z(x, y, PCB_T - 0.1, PCB_T + 0.2, HOLE_R))
    return fuse(rings).clean()


def _print():
    z = PCB_T + 0.02
    words = []
    for lead, name in enumerate(NAMES, start=1):
        words += mark.lines(NAME_END, _pin_y(lead), z, name, 1.35, fit=3.6, start=1.0)
    words += mark.lines(-3.6, -5.6, z, "Rot SW", 1.2, fit=5.0)
    # The box round the encoder, and the outline of each resistor place.
    words += mark.track(((-6.5, -4.8), (-6.5, -6.6), (-0.6, -6.6), (-0.6, -4.8)), PCB_T, 0.15)
    for x, name in zip(R_XS, ("R1", "R2", "R3"), strict=True):
        ring = ((x - 0.75, R_Y - 1.35), (x + 0.75, R_Y - 1.35), (x + 0.75, R_Y + 1.35), (x - 0.75, R_Y + 1.35))
        words += mark.track((*ring, ring[0]), PCB_T, 0.1)
    return bd.Compound(words)


def _codes():
    """The 103 on the two fitted pull-ups."""
    faces = []
    for x in R_XS[1:]:
        faces += mark.strokes(x, R_Y, PCB_T + 0.49, "103", 0.45, 90.0, fit=0.9)
    return bd.Compound(faces)


def _pads():
    """The two pads of each resistor place."""
    return bd.Compound([board.rect(x, R_Y + dy, PCB_T + 0.03, 0.9, 0.6) for x in R_XS for dy in (-0.75, 0.75)])


def _ra_pin(y):
    horiz = box(
        (PIN_TIP_X + PIN_BEND_X - PIN_W / 2.0) / 2.0, y, PIN_Z, PIN_TIP_X - PIN_BEND_X + PIN_W / 2.0, PIN_W, PIN_W
    )
    vert = box(PIN_BEND_X, y, PIN_Z / 2.0, PIN_W, PIN_W, PIN_Z)
    return fuse([horiz, vert]).clean()


def ky_040_shape():
    children = [
        paint(_pcb(), "pcb", _PCB),
        paint(_rings(), "pads", _GOLD),
        paint(_print(), "print", _WHITE),
        paint(_codes(), "codes", _WHITE),
        paint(_pads(), "solder", SOLDER),
    ]
    for lead in range(1, 6):
        y = _pin_y(lead)
        children.append(paint(box(HDR_X, y, PIN_Z, HDR_W, PITCH, HDR_W), f"housing-{lead}", _HOUSING))
        children.append(paint(_ra_pin(y), f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label="ky_040")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ky_040_shape(), "ky-040", ky_040_anchors(), Path(sys.argv[1]))
