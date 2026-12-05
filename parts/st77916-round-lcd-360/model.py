# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A 1.8 inch round 360 x 360 TFT touch panel with an ST77916 driver and a 20-pin FPC.

Part frame: the panel lies glass up +Z, centred on the origin, with its FPC
folded flat under its back, so the FPC's contacts face down on z = 0. The
image's row 0 is toward +Y and column 0 toward -X, as the viewer maps the
`glass` node's top face.

`glass` is the active area, a disc 45.68 mm across: the Guition JC3636K718
instructions give the effective display area as 45.68 x 45.68 mm, and the
viewer maps the 360 x 360 image onto the disc's bounding square, so the
image's inscribed circle fills it. No panel drawing was in hand, so the
outline, the thickness and the FPC are this model's own (# verify).

The FPC's 20 contacts sit in one row along X on a 0.5 mm pitch, contact 1
at the -X end, as FPC2 numbers them on the board's schematic (# verify:
the schematic does not say which end of the row is contact 1).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, plastic
from cad.geom import box, cyl_z

ACTIVE_D = 45.68  # instructions, effective display area
OUTLINE_D = 49.6  # verify
PANEL_T = 2.2  # verify
BEZEL_T = 0.3  # the glass sits this far into the black mask, verify
FPC_T = 0.12  # verify
FPC_W = 12.0  # verify
FPC_Y = (-20.0, -8.0)  # the folded tail under the panel's back, verify
PAD = (0.3, 1.2)  # verify
PAD_T = 0.04
PITCH = 0.5  # verify
PAD_Y = -18.6  # verify
CONTACTS = 20

_FRAME = plastic("#151517")
_MASK = plastic("#0B0B0C")
_GLASS = plastic("#050506", roughness=0.1)
_FPC = plastic("#B5651D")
_GOLD = gold()


def _pad_x(n):
    return (n - 1 - (CONTACTS - 1) / 2.0) * PITCH


def st77916_round_lcd_360_shape():
    base = FPC_T + PAD_T
    top = base + PANEL_T
    ylo, yhi = FPC_Y
    children = [
        paint(cyl_z(0, 0, base, top - BEZEL_T, OUTLINE_D / 2.0), "body", _FRAME),
        paint(
            cyl_z(0, 0, top - BEZEL_T, top, OUTLINE_D / 2.0) - cyl_z(0, 0, top - BEZEL_T, top, ACTIVE_D / 2.0),
            "mask",
            _MASK,
        ),
        paint(cyl_z(0, 0, top - BEZEL_T, top, ACTIVE_D / 2.0), "glass", _GLASS),
        paint(box(0, (ylo + yhi) / 2.0, PAD_T + FPC_T / 2.0, FPC_W, yhi - ylo, FPC_T), "fpc", _FPC),
    ]
    px, py = PAD
    for n in range(1, CONTACTS + 1):
        children.append(paint(box(_pad_x(n), PAD_Y, PAD_T / 2.0, px, py, PAD_T), f"lead-{n}", _GOLD))
    return bd.Compound(children=children, label="st77916_round_lcd_360")


def st77916_round_lcd_360_anchors():
    return [glb.Anchor(n, f"lead-{n}", (_pad_x(n), PAD_Y, 0.0), kind="pad") for n in range(1, CONTACTS + 1)]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        st77916_round_lcd_360_shape(),
        "st77916-round-lcd-360",
        st77916_round_lcd_360_anchors(),
        Path(sys.argv[1]),
    )
