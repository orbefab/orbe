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
edge. Heights and positions the sheet does not dimension follow the photo
and are marked `# verify`.

The underside follows the Makerguides, Handson Technology and SunFounder
pictures: the distance pot nearer the jumper (at +X), the time delay pot
beside it, H and L at the jumper, and a can near each corner. VCC, OUT, GND,
delay and distance are printed where SunFounder's drawing of the underside
writes them. Photos of real boards show no print there, since theirs names
the pins under the lens.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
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
POT_X = (1.8, -6.6)  # distance, then time delay  # verify
POT_Y = -8.2  # verify
CAN_D = 4.0  # verify
CANS = ((13.0, 9.6), (-13.0, 9.6), (9.2, -8.8), (-13.2, -8.8))  # verify
SOIC = (4.0, 10.0, 1.6)  # BISS0001, SOIC-16 body  # verify
SOIC_AT = (8.0, 1.0)  # verify
REGULATOR = (3.6, 6.4, 1.6)  # verify
REGULATOR_AT = (-9.5, 1.0)  # verify
JUMPER = (14.2, -7.2)  # verify, its 3 pins along Y
SMALL = (
    *((3.2, 5.6), (-3.2, 3.0), (0.0, 3.0), (3.2, 3.0), (-3.2, 0.0)),
    *((0.0, 0.0), (-3.2, -2.6), (0.0, -2.6), (3.2, -2.6)),
)

_PCB = plastic("#1F6B3B")
_LENS = plastic("#F1F0EA", roughness=0.6)
_BLACK = plastic("#1A1A1A")
_POT = plastic("#E9A23B")
_CAN = metal("#C9CCD1")
_SLEEVE = plastic("#242428")
_CAP = plastic("#E2C53B")
_CERAMIC = plastic("#B58A5A")
_WHITE = plastic("#E6E8EA")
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


def _pots():
    """Each trim pot stands at the edge with its screwdriver slot facing out."""
    wide, deep, tall = POT
    front = POT_Y - deep / 2.0
    bodies = [box(x, POT_Y, UNDER - tall / 2.0, wide, deep, tall) for x in POT_X]
    cross = [
        box(x, front - 0.02, UNDER - tall / 2.0, long, 0.04, high)
        for x in POT_X
        for long, high in ((2.6, 0.6), (0.6, 2.6))
    ]
    return [paint(fuse(bodies), "pots", _POT), paint(bd.Compound(cross), "slots", _BLACK)]


def _cans():
    sleeves = [cyl_z(x, y, 0.2, UNDER, CAN_D / 2.0) for x, y in CANS]
    tops = [cyl_z(x, y, 0.0, 0.2, CAN_D / 2.0 - 0.25) for x, y in CANS]
    return [paint(fuse(sleeves), "cans", _SLEEVE), paint(fuse(tops), "can-tops", _CAN)]


def _parts():
    x, y = SOIC_AT
    sx, sy, sz = SOIC
    black = [box(x, y, UNDER - sz / 2.0, sx, sy, sz)]
    reach = sx / 2.0 + 0.45
    legs = [
        box(x + side * reach, y + (k - 3.5) * 1.27, UNDER - 0.15, 0.9, 0.42, 0.3) for side in (-1, 1) for k in range(8)
    ]
    x, y = REGULATOR_AT
    black.append(box(x, y, UNDER - REGULATOR[2] / 2.0, *REGULATOR))
    legs += [box(x + REGULATOR[0] / 2.0 + 0.6, y + k * 2.3, UNDER - 0.15, 1.2, 0.8, 0.3) for k in (-1, 0, 1)]
    jx, jy = JUMPER
    black.append(box(jx, jy, UNDER - 1.25, PITCH, 3 * PITCH, 2.5))
    small = [box(x, y, UNDER - 0.3, 1.6, 0.8, 0.6) for x, y in SMALL]
    cap = box(jx, jy - PITCH / 2.0, UNDER - 3.6, PITCH, 2 * PITCH, 2.4)
    return [
        paint(bd.Compound(black), "parts", _BLACK),
        paint(bd.Compound(legs), "legs", _TIN),
        paint(bd.Compound(small), "ceramics", _CERAMIC),
        paint(cap, "jumper-cap", _CAP),
    ]


def _back():
    """The print underneath, as someone sees it with the board turned over left to right."""
    words = []
    for lead, name in enumerate(PINS, start=1):
        words += mark.lines(-_x(lead), HEADER_Y - 2.6, 0.0, name, 1.1, fit=1.8)
    far, near = POT_X
    z = mark.PRINT_T
    words.append(mark.print_face(-far, -3.6, z, "distance", 1.5))
    words.append(mark.print_face(-near, -3.6, z, "delay", 1.5))
    for dy, name in ((1.8, "H"), (-1.8, "L")):
        words += mark.lines(-JUMPER[0] + 2.6, JUMPER[1] + dy, 0.0, name, 1.4)
    return paint(board.under(words, UNDER), "back-print", _WHITE)


def _joints():
    """The joints on the lens side, at the pins and the cans' leads."""
    top = UNDER + PCB_T + 0.01
    spots = [(_x(lead), HEADER_Y) for lead in (1, 2, 3)] + [(x, y) for x, y in CANS]
    return paint(bd.Compound([board.disc(x, y, top, 0.8, 8) for x, y in spots]), "joints", _TIN)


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
    children = [*_board(), *_pots(), *_cans(), *_parts(), _back(), _joints(), *_header()]
    return bd.Compound(children=children, label="hc_sr501")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hc_sr501_shape(), "hc-sr501", hc_sr501_anchors(), Path(sys.argv[1]))
