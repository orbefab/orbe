# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Ceramic disc capacitor, 100 nF ("104"), leads as bought.

Part frame: the seating plane on z = 0; the disc stands in the X-Z plane
above it, its faces toward ±Y, "104" printed on the -Y face. The leads
run down on 5.0 along X from the disc's edge to below z = 0. The part is
not polarised; lead 1 is the one at -X, lead 2 the one at +X.

From the common 50 V disc (Vishay K-series and resellers' "104"
assortments): disc about Φ5.5 × 2.5, leads Φ0.5 on 5.0. The disc's height
above the seat and the lead lengths are estimates (`# verify`).
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin
from cad.mark import strokes

CC_DISC = (5.5, 2.5)  # Φ, thick  # verify
CC_LIFT = 2.0  # the disc's lowest point above the seat  # verify
CC_LEAD_D = 0.5
CC_PITCH = 5.0
CC_BELOW = 20.0  # verify
CC_EDGE = (0.6, 0.35)  # how far the rounded edge comes in from the rim and from a face  # verify
CC_RUN = 1.2  # how far the coating runs down each lead  # verify

_DISC = plastic("#C8742B")
_TIN = tin()
_PRINT = plastic("#111111")


def cap_ceramic_104_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (s * CC_PITCH / 2.0, 0.0, -CC_BELOW)) for lead, s in ((1, -1), (2, 1))]


def _disc(zc):
    """The dipped disc: flat faces and an edge rounded in two steps."""
    d, t = CC_DISC
    r, h = d / 2.0, t / 2.0
    across, deep = CC_EDGE
    half = ((0.0, h), (r - across, h), (r - across / 4.0, h - deep), (r, 0.0))
    points = [(x, y) for x, y in half] + [(x, -y) for x, y in reversed(half[:-1])]
    face = bd.Face(bd.Wire.make_polygon([bd.Vector(x, y, 0) for x, y in points], close=True))
    return bd.Pos(0, 0, zc) * bd.revolve(face, axis=bd.Axis.Y)


def cap_ceramic_104_shape():
    d, t = CC_DISC
    r = d / 2.0
    zc = CC_LIFT + r
    disc = _disc(zc)
    wires = []
    for lead, s in ((1, -1), (2, 1)):
        x = s * CC_PITCH / 2.0
        under = zc - math.sqrt(r * r - x * x)
        wire = tht.round_lead(x, 0, -CC_BELOW, under + 0.3, CC_LEAD_D) - disc
        wires.append(paint(wire, f"lead-{lead}", _TIN))
        run = bd.Solid.make_cone(CC_LEAD_D / 2.0 + 0.02, 0.65, CC_RUN + 0.4, bd.Plane(origin=(x, 0, under - CC_RUN)))
        disc += run
    face = bd.Pos(0, -t / 2.0, 0) * bd.Rot(90, 0, 0)
    number = bd.Compound([face * f for f in strokes(0.0, zc, 0.0, "104", 1.9)])
    children = [paint(disc, "disc", _DISC), *wires, paint(number, "mark", _PRINT)]
    return bd.Compound(children=children, label="cap_ceramic_104")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        cap_ceramic_104_shape(),
        "capacitor-ceramic-disc",
        cap_ceramic_104_anchors(),
        Path(sys.argv[1]),
    )
