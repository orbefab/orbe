# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""STMicroelectronics L298N in a Multiwatt15 vertical power package.

Part frame: z = 0 is the seating plane where the staggered leads enter a PCB.
The black plastic body rises above z = 4.5 mm with its printed face toward -Y
and the metal heatsink tab at +Y. Lead 1 (SENSE_A) is at -X in the front (-Y)
row, lead 2 in the back (+Y) row, alternating to lead 15 (SENSE_B) at +X in
the front row on a 1.27 mm X pitch and 5.08 mm row spacing.

Dimensions from ST DS0218 Rev 5 Multiwatt15 vertical mechanical drawing.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, mark, paint
from cad.color import nickel, plastic, tin
from cad.geom import box

PITCH_X = 1.27
ROW_GAP = 5.08  # front row (odd pins) at -ROW_GAP/2, back row (even) at +ROW_GAP/2
BODY_W = 19.6
BODY_D = 5.0
BODY_H = 10.7
BODY_Z0 = 4.5  # bottom of epoxy body above PCB seating plane
TAB_W = 19.6
TAB_D = 1.3
TAB_H = 17.5  # from BODY_Z0 up above body
HOLE_R = 1.85  # Ø3.7 mm M3 mounting hole
HOLE_Z = BODY_Z0 + 14.0
LEAD_W = 0.72
LEAD_T = 0.50
LEAD_BELOW = 3.5

_BODY = plastic("#1F2024", roughness=0.45)
_TAB = nickel("#B9BEC6")
_TIN = tin()
_PRINT = plastic("#C8CBD0")


def _lead_xy(lead):
    x = (lead - 8.0) * PITCH_X
    y = -ROW_GAP / 2.0 if lead % 2 == 1 else ROW_GAP / 2.0
    return x, y


def l298_anchors():
    return [glb.Anchor(lead, "leads", (*_lead_xy(lead), -LEAD_BELOW), axis=(0.0, 0.0, -1.0)) for lead in range(1, 16)]


def l298_shape():
    body = box(0.0, 0.0, BODY_Z0 + BODY_H / 2.0, BODY_W, BODY_D, BODY_H)
    tab_y = BODY_D / 2.0 + TAB_D / 2.0 - 0.1
    tab = box(0.0, tab_y, BODY_Z0 + TAB_H / 2.0, TAB_W, TAB_D, TAB_H)
    hole = bd.Pos(0.0, tab_y, HOLE_Z) * bd.Rot(90, 0, 0) * bd.Cylinder(HOLE_R, TAB_D + 1.0)
    tab = tab - hole

    leads = []
    for lead in range(1, 16):
        x, y = _lead_xy(lead)
        # Vertical leg from -LEAD_BELOW up to knee, then angled jog into body bottom
        leg = box(x, y, (BODY_Z0 - 1.5 - LEAD_BELOW) / 2.0, LEAD_W, LEAD_T, BODY_Z0 - 1.5 + LEAD_BELOW)
        jog_y = y / 2.0
        jog = box(x, jog_y, BODY_Z0 - 1.25, LEAD_W, abs(y) + LEAD_T, LEAD_T)
        neck = box(x, 0.0, BODY_Z0 - 0.5, LEAD_W, LEAD_T, 1.5)
        leads.append((leg + jog + neck).clean())

    # Front face marking "L298N" facing -Y
    face_y = -BODY_D / 2.0 - 0.03
    txt = mark.print_face(0.0, 0.0, 0.0, "L298N", 2.6)
    txt = bd.Pos(0.0, face_y, BODY_Z0 + BODY_H * 0.55) * bd.Rot(90, 0, 0) * txt

    children = [
        paint(body, "body", _BODY),
        paint(tab, "tab", _TAB),
        paint(bd.Compound(leads), "leads", _TIN),
        paint(txt, "mark", _PRINT),
    ]
    return bd.Compound(children=children, label="l298")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        l298_shape(),
        "l298",
        l298_anchors(),
        Path(sys.argv[1]),
    )
