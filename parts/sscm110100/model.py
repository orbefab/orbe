# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Alps Alpine SSCM110100, a 1.5 mm two-way detector switch with a lever.

Part frame: on its lands at z = 0, centred on the body, the lever toward +Y
and swinging along X. From the Alps Alpine SSCM Series catalog, update 2510,
Drawing No. 1: body 5.0 x 3.6, 1.5 tall, the lever 1.8 wide reaching 3.89
from the body's -Y edge. Four lands, 0.8 square, two each side; the land
drawing gives 4.35 between the inner edges and 6.05 between the outer edges
along X, so their centres are 2.6 either side, and the rows are 1.6 apart
(# verify: read from the land drawing's 0.8 callouts).

Terminal 1 is the land at -X +Y, where the dimension drawing marks it.
Terminals 2, 3 and 4 follow at -X -Y, +X -Y and +X +Y (# verify: the
catalog numbers only terminal 1 on its drawing). 1 and 4 are the common;
the lever swung one way closes 2, the other way 3 (Circuit Diagram).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import metal, plastic, tin
from cad.geom import box

BODY = (5.0, 3.6, 1.5)
LAND = 0.8
LAND_T = 0.05
LAND_X = 2.6
LAND_Y = 0.8  # verify
LEVER_W = 1.8
LEVER_REACH = 3.89  # from the body's -Y edge to the lever's tip
LEVER_Z = (0.61, 1.42)  # verify: the side view's 0.61 and 1.42 callouts
LANDS = ((1, -LAND_X, LAND_Y), (2, -LAND_X, -LAND_Y), (3, LAND_X, -LAND_Y), (4, LAND_X, LAND_Y))

_BODY = plastic("#2B2B2E")
_FRAME = metal("#A9ACB2")
_LEVER = plastic("#E9E6DE")
_TIN = tin()


def sscm110100_shape():
    bx, by, bh = BODY
    z0, z1 = LEVER_Z
    tip = -by / 2.0 + LEVER_REACH
    children = [
        paint(box(0, 0, LAND_T + (bh - 0.1 - LAND_T) / 2.0, bx - 0.3, by - 0.3, bh - 0.1 - LAND_T), "body", _BODY),
        paint(box(0, 0, bh - 0.05, bx, by, 0.1), "frame", _FRAME),
        paint(box(0, (by / 2.0 + tip) / 2.0, (z0 + z1) / 2.0, LEVER_W, tip - by / 2.0, z1 - z0), "lever", _LEVER),
    ]
    for lead, x, y in LANDS:
        children.append(paint(box(x, y, LAND_T / 2.0, LAND, LAND, LAND_T), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="sscm110100")


def sscm110100_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (x, y, 0.0), kind="pad") for lead, x, y in LANDS]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(sscm110100_shape(), "sscm110100", sscm110100_anchors(), Path(sys.argv[1]))
