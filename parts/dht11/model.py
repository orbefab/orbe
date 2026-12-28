# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""DHT11 temperature and humidity sensor: the blue slotted case on four leads in a row.

Part frame: the case's bottom on z = 0, the grille facing -Y, the leads in a row along X on y = 0,
lead 1 at -X as seen from the grille, each anchored at its tip. Figure 1 of Aosong's DHT11 manual
V1.3 gives the case, 12.5 x 16.0 x 6.0, the leads, 0.5 x 0.3, 7.2 long on 2.54, and their plane,
2.55 in front of the back. The openings' places are read off that figure (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin
from cad.geom import box, fuse

WIDE, DEEP, TALL = 12.5, 6.0, 16.0
BACK = 2.55
FRONT = BACK - DEEP
MID_Y = (BACK + FRONT) / 2.0
LEAD, BELOW, PITCH = (0.5, 0.3), 7.2, 2.54
OPEN, SLOT_D = 1.55, 1.2  # verify
COLUMNS = (-2.3, 0.0, 2.3)  # verify
ROWS = (2.9, 5.45, 8.0, 10.4, 12.9, 15.3)  # verify
SIDES = (2.9, 8.0, 10.4)  # the rows whose openings run round the edge  # verify

_BLUE = plastic("#3E97D1", roughness=0.5)
_DARK = plastic("#16324A")
_TIN = tin()


def _x(lead):
    return (lead - 2.5) * PITCH


def dht11_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (_x(lead), 0.0, -BELOW)) for lead in (1, 2, 3, 4)]


def dht11_shape():
    case = box(0, MID_Y, TALL / 2.0, WIDE, DEEP, TALL)
    case = bd.fillet(case.edges().filter_by(bd.Axis.Z), 0.4)
    y = FRONT + SLOT_D / 2.0
    slots = [box(x, y, z, OPEN, SLOT_D, OPEN) for x in COLUMNS for z in ROWS]
    slots += [box(s * (WIDE / 2.0 - 1.0), y, z, 2.2, SLOT_D, OPEN) for s in (-1, 1) for z in SIDES]
    floor = box(0, FRONT + SLOT_D + 0.05, 8.8, WIDE - 1.4, 0.1, 13.8)
    children = [paint((case - fuse(slots)).clean(), "case", _BLUE), paint(floor, "grille", _DARK)]
    for lead in (1, 2, 3, 4):
        children.append(paint(tht.square_lead(_x(lead), 0, -BELOW, 0.0, *LEAD), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="dht11")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(dht11_shape(), "dht11", dht11_anchors(), Path(sys.argv[1]))
