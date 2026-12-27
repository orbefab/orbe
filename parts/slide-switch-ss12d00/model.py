# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""SS12D00-G3 slide switch, three legs in a row.

Part frame: body centre on the Z axis, body underside (the leg side) on z = 0, knob toward +Z.
Lead 1 is at -X, 2 in the middle and 3 at +X, as the sheet's front view draws them from left to
right.

The knob is its own node, `knob`, drawn halfway. It slides 1 mm along X to each end, toward the
leg that the middle one joins.

Sizes are the drawing's in the Gangyuan SS-12D00 sheet. The G3 has the 3 mm knob.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel
from cad.geom import box

BODY_X = 8.5
BODY_Y = 3.7
BODY_H = 3.5
BASE_H = 0.9  # verify, the grey insert under the cover
SLOT_X = 3.5
SLOT_Y = 1.6
SLOT_DEEP = 1.0  # verify
KNOB = 1.5  # square
KNOB_H = 3.0  # over the cover, the 3 of G3
KNOB_TAPER = 0.2  # verify
LEG_PITCH = 2.5
LEG_L = 3.7  # 7.2 from the cover's top to the tips, less the body
LEG_X = 0.5
LEG_Y = 0.3
LEGS = ((1, -LEG_PITCH), (2, 0.0), (3, LEG_PITCH))  # lead, x

_COVER = plastic("#1F1F22")
_BASE = plastic("#8E9196")
_KNOB = plastic("#EEEDE6")
_LEG = steel("#C9CCD0")


def slide_switch_ss12d00_anchors():
    return [glb.Anchor(lead, f"leg-{lead}", (x, 0.0, -LEG_L)) for lead, x in LEGS]


def slide_switch_ss12d00_shape():
    base = box(0, 0, BASE_H / 2.0, BODY_X, BODY_Y, BASE_H)
    cover = box(0, 0, (BASE_H + BODY_H) / 2.0, BODY_X, BODY_Y, BODY_H - BASE_H)
    cover = bd.fillet(cover.edges().filter_by(bd.Axis.Y).group_by(bd.Axis.Z)[-1], 0.4)
    cover -= box(0, 0, BODY_H, SLOT_X, SLOT_Y, 2.0 * SLOT_DEEP)
    foot = BODY_H - SLOT_DEEP
    knob = box(0, 0, (foot + BODY_H + KNOB_H) / 2.0, KNOB, KNOB, SLOT_DEEP + KNOB_H)
    knob = bd.chamfer(knob.edges().group_by(bd.Axis.Z)[-1], KNOB_TAPER)
    legs = [paint(box(x, 0, (0.5 - LEG_L) / 2.0, LEG_X, LEG_Y, LEG_L + 0.5), f"leg-{lead}", _LEG) for lead, x in LEGS]
    return bd.Compound(
        children=[
            paint(base, "body", _BASE),
            paint(cover, "cover", _COVER),
            paint(knob, "knob", _KNOB),
            *legs,
        ],
        label="slide_switch",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        slide_switch_ss12d00_shape(),
        "slide-switch-ss12d00",
        slide_switch_ss12d00_anchors(),
        Path(sys.argv[1]),
    )
