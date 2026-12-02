# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""HC-SR501 PIR motion sensor module, lens up, header pins down.

Part frame: the module rests on its tallest underside parts at z = 0, the
board's underside at z = UNDER and its top at UNDER + PCB_T, with the
Fresnel lens dome on top. The 32 x 24 mm board is centred on the origin,
its long side along X. The 3-pin header stands down from the underside
near the +Y edge, its pins along X, so the pins reach below z = 0 into a
breadboard while the parts beside them rest on it.

From the HC-SR501 PIR Motion Detector product description: board 32 x 24
mm, M2 holes 28 mm apart and a 23 mm lens (page 1, Specification), and on
page 2 the photo of the underside with the header at the top edge, GND,
OUT and +Power from the left. Seen from the lens side with that edge at +Y
the order mirrors: lead 1 VCC at -X, lead 2 OUT, lead 3 GND at +X. The
photo also places the two trim pots and the trigger jumper along the -Y
edge and the BISS0001 in the middle. Heights and positions the sheet does
not dimension follow the photo and are marked `# verify`.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import metal, plastic, tin
from cad.geom import box, cyl_z, fuse

PINS = ("VCC", "OUT", "GND")  # from -X, seen from the lens side
PITCH = 2.54

BOARD_W = 32.0  # page 1, Dimension 32*24 mm
BOARD_H = 24.0
PCB_T = 1.2  # verify
UNDER = 5.0  # verify, the electrolytic cans' height under the board
HOLE_D = 2.2  # M2, page 1
HOLE_X = 14.0  # page 1, 28 mm between the screws

LENS_D = 23.0  # page 1, lens dimension in diameter 23 mm
LENS_SKIRT = (24.0, 24.0, 1.5)  # verify, the square flange the dome sits on

HEADER_Y = 9.8  # verify, from the board's centre to the pins
PLASTIC = 2.54  # verify, the header's spacer under the board
PIN = 0.64
PIN_BELOW = 6.0  # verify, below the spacer

POT = (6.0, 6.5, 4.2)  # verify, each trim pot
POT_X = (-6.5, 6.5)  # verify
POT_Y = -7.5  # verify
CAN_D = 4.0  # verify
CANS = ((-11.0, 4.0), (11.0, 4.0), (11.0, -3.0))  # verify
SOIC = (10.0, 4.0, 1.6)  # BISS0001, SOIC-16 body  # verify
JUMPER = (-13.0, -7.5)  # verify, its 3 pins along Y

_PCB = plastic("#1F6B3B")
_LENS = plastic("#F1F0EA", roughness=0.6)
_BLACK = plastic("#1A1A1A")
_POT = plastic("#E9A23B")
_CAN = metal("#C9CCD1")
_TIN = tin()


def _x(lead):
    return (lead - 2) * PITCH


def _board():
    top = UNDER + PCB_T
    pcb = box(0, 0, UNDER + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    for x in (-HOLE_X, HOLE_X):
        pcb -= cyl_z(x, 0, UNDER - 0.5, top + 0.5, HOLE_D / 2.0)
    sx, sy, sz = LENS_SKIRT
    skirt = box(0, 0, top + sz / 2.0, sx, sy, sz)
    dome = bd.Pos(0, 0, top + sz) * bd.Sphere(LENS_D / 2.0)
    dome -= box(0, 0, top + sz - LENS_D / 4.0, LENS_D + 1.0, LENS_D + 1.0, LENS_D / 2.0)
    return [paint(pcb, "pcb", _PCB), paint(fuse([skirt, dome]), "lens", _LENS)]


def _underside():
    children = []
    pots = [box(x, POT_Y, UNDER - POT[2] / 2.0, *POT) for x in POT_X]
    children.append(paint(fuse(pots), "pots", _POT))
    cans = [cyl_z(x, y, 0.0, UNDER, CAN_D / 2.0) for x, y in CANS]
    children.append(paint(fuse(cans), "cans", _CAN))
    chip = box(0, 0, UNDER - SOIC[2] / 2.0, *SOIC)
    jumper = box(*JUMPER, UNDER - 1.25, PITCH, 3 * PITCH, 2.5)
    children.append(paint(fuse([chip, jumper]), "parts", _BLACK))
    return children


def _header():
    children = []
    bottom = UNDER - PLASTIC
    for lead in range(1, len(PINS) + 1):
        x = _x(lead)
        children.append(
            paint(box(x, HEADER_Y, bottom + PLASTIC / 2.0, PITCH, PITCH, PLASTIC), f"housing-{lead}", _BLACK)
        )
        length = UNDER + PCB_T - (bottom - PIN_BELOW)
        children.append(
            paint(box(x, HEADER_Y, bottom - PIN_BELOW + length / 2.0, PIN, PIN, length), f"pin-{lead}", _TIN)
        )
    return children


def hc_sr501_anchors():
    tip = UNDER - PLASTIC - PIN_BELOW
    return [
        glb.Anchor(lead, f"pin-{lead}", (_x(lead), HEADER_Y, tip), also=(f"housing-{lead}",))
        for lead in range(1, len(PINS) + 1)
    ]


def hc_sr501_shape():
    return bd.Compound(children=_board() + _underside() + _header(), label="hc_sr501")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hc_sr501_shape(), "hc-sr501", hc_sr501_anchors(), Path(sys.argv[1]))
