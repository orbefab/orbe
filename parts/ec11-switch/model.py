# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Alps EC11E vertical encoder with push switch (EC11E15244G1): the body and the push switch.

Part frame: the same as `ec11-encoder`, which holds the contacts and the shaft. The seating
plane is z = 0 and the shaft axis is +Z through the origin. Sizes follow the Alps EC11E
Series catalog (update 2510), Drawing No.2 and its mounting-hole drawing, viewed from the
shaft: a body 11.7 mm across X and 12 mm across Y, switch leads D and E at y = +7 mm, 5 mm
apart, D at -X, each 3.5 mm below the seating plane, mounting lugs 12.5 mm apart on X, and a
bushing 7 mm long. The body height and the bushing's diameter are not dimensioned there.

The whole body is this part's, so clicking it presses the switch. The node `plunger` is the
switch's dome inside the body, under the shaft, which moves down by the switch travel.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel, tin
from cad.geom import box, cyl_z, fuse

BODY_X = 11.7  # Drawing No.2
BODY_Y = 12.0  # Drawing No.2, 6 + 6
BODY_H = 6.5  # verify, the seating plane to the mounting face; the drawing gives no figure
BASE_H = 2.5  # verify, the resin base with the switch, under the metal frame
BUSHING_D = 7.0  # verify, an M7 thread
BUSHING_H = 7.0  # Drawing No.2
LEAD_Y = 7.0  # Drawing No.2 mounting holes: D and E 7 mm from the shaft
LEAD_X = 2.5  # Drawing No.2 mounting holes: D and E 5 mm apart
LEAD_BELOW = 3.5  # Drawing No.2
LEAD_W = 0.8  # verify
LEAD_T = 0.3  # verify
LUG_X = 6.25  # Drawing No.2 mounting holes: lugs 12.5 mm apart
LUG_W = 2.2  # verify, fits the 2.6 mm slot
LUG_T = 0.4  # verify

_FRAME = steel("#B9BEC5")
_BASE = plastic("#2A2B2E", roughness=0.7)
_BRASS = steel("#C7C2B5")
_DOME = plastic("#3B3D42")
_TIN = tin()

LEADS = {1: ("D", -LEAD_X), 2: ("E", LEAD_X)}


def _body():
    base = box(0, 0, BASE_H / 2.0, BODY_X - 0.6, BODY_Y - 0.6, BASE_H)
    frame = box(0, 0, (BASE_H + BODY_H) / 2.0, BODY_X, BODY_Y, BODY_H - BASE_H)
    # The frame is a shell open at the sides; a hollow shows that at a glance.
    frame -= box(0, 0, (BASE_H + BODY_H) / 2.0 - 0.4, BODY_X + 1.0, BODY_Y - 3.0, BODY_H - BASE_H - 0.8)
    lugs = [box(sx * LUG_X, 0, BASE_H / 2.0 + 0.2, LUG_T, LUG_W, BASE_H + 0.4) for sx in (-1.0, 1.0)]
    return base, fuse([frame, *lugs]).clean()


def _bushing():
    outer = cyl_z(0, 0, BODY_H - 0.01, BODY_H + BUSHING_H, BUSHING_D / 2.0)
    return outer - cyl_z(0, 0, BODY_H - 0.1, BODY_H + BUSHING_H + 0.1, 3.05)


def _lead(x):
    return box(x, LEAD_Y, (1.0 - LEAD_BELOW) / 2.0, LEAD_W, LEAD_T, 1.0 + LEAD_BELOW)


def ec11_switch_shape():
    base, frame = _body()
    children = [
        paint(base, "base", _BASE),
        paint(frame, "frame", _FRAME),
        paint(_bushing(), "bushing", _BRASS),
        paint(cyl_z(0, 0, BASE_H, BASE_H + 0.6, 2.0), "plunger", _DOME),
    ]
    for name, x in LEADS.values():
        children.append(paint(_lead(x), f"lead-{name}", _TIN))
    return bd.Compound(children=children, label="ec11_switch")


def ec11_switch_anchors():
    return [glb.Anchor(lead, f"lead-{name}", (x, LEAD_Y, -LEAD_BELOW)) for lead, (name, x) in LEADS.items()]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ec11_switch_shape(), "ec11-switch", ec11_switch_anchors(), Path(sys.argv[1]))
