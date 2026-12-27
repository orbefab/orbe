# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Alps Alpine SKTAAAE010 tact switch, 2.6 x 1.6 x 0.53.

Part frame: on its pads, the body on z = 0, centred on the origin, the button
up +Z. Leads 1 and 3 are at -X and are one contact, 2 and 4 at +X the other,
odd to even left to right, 1 and 2 at +Y.

The body, the 3.0 over its terminals and the 0.53 height are the SKTA sheet's.
The land drawing gives lands from 2.1 to 3.2 and 0.2 apart in a 1.3 span.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z

BODY = (2.6, 1.6, 0.42)  # the 0.53 height less the button's 0.11 travel
TOP = 0.53
BUTTON_R = 0.45  # the drawing's 0.9
LEAD = (0.45, 0.45, 0.1)  # verify
LEAD_X = 3.0 / 2.0 - LEAD[0] / 2.0
LEAD_Y = 0.375  # the land drawing, 1.3 span with 0.2 between

_BLACK = plastic("#2A2B2E")
_GREY = plastic("#8A8D92")
_TIN = tin()


def _lead_xy(lead):
    return LEAD_X * (1 if lead % 2 == 0 else -1), LEAD_Y * (1 if lead <= 2 else -1)


def tactile_switch_skta_shape():
    bx, by, bz = BODY
    children = [
        paint(box(0, 0, bz / 2.0, bx, by, bz), "body", _BLACK),
        paint(cyl_z(0, 0, bz, TOP, BUTTON_R), "button", _GREY),
    ]
    lx, ly, lt = LEAD
    for lead in range(1, 5):
        children.append(paint(box(*_lead_xy(lead), lt / 2.0, lx, ly, lt), f"leg-{lead}", _TIN))
    return bd.Compound(children=children, label="tactile_switch_skta")


def tactile_switch_skta_anchors():
    return [glb.Anchor(n, f"leg-{n}", (*_lead_xy(n), 0.0), kind="pad") for n in range(1, 5)]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(tactile_switch_skta_shape(), "tactile-switch-skta", tactile_switch_skta_anchors(), Path(sys.argv[1]))
