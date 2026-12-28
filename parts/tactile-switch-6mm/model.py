# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""6 × 6 mm through-hole tact switch with a tall round stem.

Part frame: body centre on the Z axis, body underside (the leg side) on
z = 0, stem toward +Z. Legs leave the two ±X faces and point down.

The 6 × 6 family comes in stem heights from 4.3 to 13 mm. This is the
7 mm one. The body size is the common outline.

The stem is its own node, `stem`, and presses 0.25 down -Z. Legs are
numbered as in the B3F top view: 1 and 2 along -Y, 3 and 4 along +Y, odd
numbers at +X. Legs 1 and 2 are joined, and so are 3 and 4. Pressing the
stem joins the pairs.

The steel cap held by four melted plastic posts, and the legs' kink that
grips a board, are photos of the common 6 × 6 switch.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel
from cad.geom import box, cyl_z

SWITCH_BODY = 6.0  # verify, square body
SWITCH_BODY_H = 3.5  # verify, underside to the top of the metal frame
SWITCH_FRAME_T = 0.3  # verify
SWITCH_POST = (2.15, 0.55, 0.35)  # in from the centre each way, radius, above the frame  # verify
SWITCH_H = 7.0  # verify, underside to the stem tip
SWITCH_STEM_D = 3.5  # verify
SWITCH_TRAVEL = 0.25
SWITCH_LEG_PITCH = 4.5  # verify, leg pairs along Y
SWITCH_LEG_X = 3.25  # verify, legs just outside the ±X faces
SWITCH_LEG_L = 3.5  # verify
SWITCH_LEG_W = 0.7
SWITCH_LEG_T = 0.3
# A leg from the body to its tip: how far out from SWITCH_LEG_X, and at what height. It steps in to a
# kink in the board's hole.  # verify
SWITCH_LEG_RUN = ((0.0, 1.2), (0.0, -0.6), (-0.4, -1.3), (-0.4, -1.8), (0.0, -2.5))
SWITCH_LEGS = ((1, 1, -1), (2, -1, -1), (3, 1, 1), (4, -1, 1))  # lead, side in x, side in y

_BLACK = plastic("#1F1F22")
_STEEL = steel("#B9BEC4")
_STEM = plastic("#2B2B2E")


def _leg_xy(sx, sy):
    return sx * SWITCH_LEG_X, sy * SWITCH_LEG_PITCH / 2.0


def tactile_switch_6mm_anchors():
    return [glb.Anchor(lead, f"leg-{lead}", (*_leg_xy(sx, sy), -SWITCH_LEG_L)) for lead, sx, sy in SWITCH_LEGS]


def _leg(sx, sy):
    """A leg as one strip of steel: out of the body's side, down, kinked, down to the tip."""
    half = SWITCH_LEG_T / 2.0
    run = [*SWITCH_LEG_RUN, (0.0, -SWITCH_LEG_L)]
    outer = [(SWITCH_BODY / 2.0, run[0][1]), *((SWITCH_LEG_X + out + half, z) for out, z in run)]
    inner = [(SWITCH_LEG_X + out - half, z) for out, z in run[1:]][::-1]
    inner += [(SWITCH_BODY / 2.0, run[0][1] - SWITCH_LEG_T)]
    inner.insert(-1, (SWITCH_LEG_X - half, run[0][1] - SWITCH_LEG_T))
    y = _leg_xy(sx, sy)[1]
    points = [bd.Vector(sx * x, y - SWITCH_LEG_W / 2.0, z) for x, z in outer + inner]
    face = bd.Face(bd.Wire.make_polygon(points, close=True))
    return bd.extrude(face, amount=SWITCH_LEG_W, dir=(0, 1, 0))


def _post(x, y, radius, z0, z1):
    turns = [math.radians(22.5 + 45.0 * k) for k in range(8)]
    corners = [bd.Vector(x + radius * math.cos(t), y + radius * math.sin(t), z0) for t in turns]
    face = bd.Face(bd.Wire.make_polygon(corners, close=True))
    return bd.extrude(face, amount=z1 - z0, dir=(0, 0, 1))


def tactile_switch_6mm_shape():
    under = SWITCH_BODY_H - SWITCH_FRAME_T
    hole = SWITCH_STEM_D / 2.0 + 0.2
    at, radius, proud = SWITCH_POST
    base = box(0, 0, under / 2.0, SWITCH_BODY, SWITCH_BODY, under) - cyl_z(0, 0, 2.5, SWITCH_BODY_H, hole)
    frame = box(0, 0, under + SWITCH_FRAME_T / 2.0, SWITCH_BODY, SWITCH_BODY, SWITCH_FRAME_T)
    frame -= cyl_z(0, 0, under - 0.1, SWITCH_BODY_H + 0.1, hole)
    # Eight sides are enough for a post this small, and it passes through the cap unseen.
    posts = [_post(sx * at, sy * at, radius, under, SWITCH_BODY_H + proud) for sx in (-1, 1) for sy in (-1, 1)]
    stem = cyl_z(0, 0, 2.5 + SWITCH_TRAVEL, SWITCH_H, SWITCH_STEM_D / 2.0)
    legs = [paint(_leg(sx, sy), f"leg-{lead}", _STEEL) for lead, sx, sy in SWITCH_LEGS]
    return bd.Compound(
        children=[
            paint(base, "body", _BLACK),
            *(paint(post, f"post-{k}", _BLACK) for k, post in enumerate(posts)),
            paint(frame, "frame", _STEEL),
            paint(stem, "stem", _STEM),
            *legs,
        ],
        label="tact_switch",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        tactile_switch_6mm_shape(),
        "tactile-switch-6mm",
        tactile_switch_6mm_anchors(),
        Path(sys.argv[1]),
    )
