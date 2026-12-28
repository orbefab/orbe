# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The blue 5 V microSD module's board, one shape for both of its versions.

Part frame: the board lies flat with its underside on z = 0, centred on the origin, the card's
socket at -X and the right-angle header at +X with its pins along +X. Lead 1 (GND) is at -Y and
lead 6 (CS) at +Y, the order printed on the boards. The socket with its card, the AMS1117-3.3 and
the four capacitors are their own models. The 74LVC125A and the four 3.3 kohm resistors are drawn
here. The outline is ProtoSupplies' 41 x 24 mm. The places come from photos of the board and are
not dimensioned, so each is a guess good to about 0.5 mm.
"""

import build123d as bd

from cad import glb, paint
from cad.chip import chip
from cad.color import plastic
from cad.geom import box, cyl_z, fuse
from cad.ic import BLACK, DOT, TIN, dual_row, gullwing
from cad.mark import print_face

PCB_L = 41.0  # ProtoSupplies, with a card in
PCB_W = 24.0  # ProtoSupplies
PCB_T = 1.6  # verify, standard FR-4
HOLES = ((-18.4, 9.8), (-18.4, -9.8), (18.4, 9.8), (18.4, -9.8))  # verify
HOLE_R = 1.1  # verify

NAMES = ("GND", "VCC", "MISO", "MOSI", "SCK", "CS")  # lead 1 to 6
PITCH = 2.54
PIN_W = 0.64
HDR_X = 17.6  # verify, the housing's centre
PIN_Z = PCB_T + PITCH / 2.0
PIN_TIP_X = 25.6  # verify

BUFFER_AT = (7.3, 6.9)  # verify
RESISTORS = {"r2": (1.9, 8.2), "r3": (1.9, 6.3), "r4": (13.0, 7.1), "r1": (13.0, 5.4)}  # verify

_PCB = plastic("#0B4F8F")
_INK = plastic("#F2F2EE")


def _pin_y(lead):
    return (lead - 3.5) * PITCH


def _pcb():
    pcb = box(0, 0, PCB_T / 2.0, PCB_L, PCB_W, PCB_T)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, -0.2, PCB_T + 0.2, HOLE_R)
    return pcb


def _placed(solids, name, at, turn):
    """`solids`, black but for their tin leads, on the board's top at `at`, turned about Z."""
    out = []
    for solid in solids:
        surface = {"dot": DOT, "body": BLACK}.get(solid.label, TIN)
        moved = bd.Pos(*at, PCB_T) * bd.Rot(0, 0, turn) * solid
        out.append(paint(moved, f"{name}-{solid.label}", surface))
    return out


def _buffer():
    # TSSOP-14: 5.0 x 4.4 x 1.0 mm, 0.65 mm pitch, 6.4 mm over the leads. Lead 1 at the top left.
    solids, _ = gullwing((5.0, 4.4, 1.0), 0.1, 6.4, dual_row(14, 0.65), lead=(0.25, 0.15))
    return solids


def blue_board_shape(label):
    children = [paint(_pcb(), "pcb", _PCB)]
    children += _placed(_buffer(), "buffer", BUFFER_AT, -90)
    for name, at in RESISTORS.items():
        children += _placed(chip(1.6, 0.8, 0.45, BLACK), name, at, 0)
    for lead, name in enumerate(NAMES, start=1):
        y = _pin_y(lead)
        children.append(paint(print_face(14.7, y, PCB_T + 0.02, name, 1.0), f"name-{lead}", _INK))
        children.append(paint(box(HDR_X, y, PIN_Z, PITCH, PITCH, PITCH), f"housing-{lead}", BLACK))
        out = box((HDR_X + PIN_TIP_X) / 2.0, y, PIN_Z, PIN_TIP_X - HDR_X, PIN_W, PIN_W)
        down = box(HDR_X, y, PIN_Z / 2.0, PIN_W, PIN_W, PIN_Z)
        children.append(paint(fuse([out, down]).clean(), f"pin-{lead}", TIN))
    return bd.Compound(children=children, label=label)


def blue_board_anchors():
    return [
        glb.Anchor(
            lead, f"pin-{lead}", (PIN_TIP_X, _pin_y(lead), PIN_Z), axis=(1.0, 0.0, 0.0), also=(f"housing-{lead}",)
        )
        for lead in range(1, 7)
    ]
