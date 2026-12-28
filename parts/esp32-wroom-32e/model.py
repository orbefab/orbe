# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Espressif ESP32-WROOM-32E.

Part frame: on the board's top at z = 0, centred on the origin, the antenna
toward +Y. Leads are the castellations and the ground pad.

From Figure 10 of the ESP32-WROOM-32E & ESP32-WROOM-32UE Datasheet v2.1:
18.0 x 25.5 x 3.1 mm over a 0.8 mm PCB, with a 15.8 x 17.6 mm shield
1.05 mm from the far end. That leaves 6.85 mm of bare PCB at the antenna.
Each castellation is a 0.55 mm half hole on the outline with a 0.9 by 0.45
pad on the PCB's top. The model cuts each hole square, 0.55 wide and
0.275 deep, so the mesh stays small. The sheet does not give the plating's
thickness: 0.04 mm is not a measurement.

Lead 1 is at the antenna end of the -X edge. Fourteen leads run down that
edge on a 1.27 mm pitch, 16.51 mm in all, and the last is 1.5 mm from the
far end. Leads 15 to 24 run along the far end toward +X, 11.43 mm in all
and centred. Leads 25 to 38 run back up the +X edge, so lead 38 is opposite
lead 1. The pads under them are 0.85 by 0.9. Lead 39 is the ground pad,
nine squares over 3.7 by 3.7 mm, drawn as one. Its centre is 10.29 mm from
the far end and, seen from the top, 7.5 mm from the -X edge.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, nickel, plastic
from cad.geom import box, fuse

BODY_X = 18.0
BODY_Y = 25.5
BODY_Z = 3.1
PCB_Z = 0.8
SHIELD_X = 15.8
SHIELD_Y = 17.6
SHIELD_FROM_END = 1.05
HOLE_D = 0.55
TOP_PAD_DEEP = 0.45
TOP_PAD_ALONG = 0.9
PLATE = 0.04  # the sheet gives no plating thickness
PAD_ALONG = 0.9
PAD_DEEP = 0.85
PAD_T = 0.05  # the sheet gives no copper thickness
PITCH = 1.27
LONG = 14  # leads on each long edge
SHORT = 10  # leads on the far end
LAST_FROM_END = 1.5
GROUND = 3.7
GROUND_AT = (-BODY_X / 2.0 + 7.5, -BODY_Y / 2.0 + 10.29)
PCB = plastic("#1A1A1A")
SHIELD = nickel("#C9CCD0")
PLATING = gold()


def _castellations():
    """(x, y, inward) for leads 1 to 38: the hole's centre on the outline and
    the unit vector from it into the body."""
    last = -BODY_Y / 2.0 + LAST_FROM_END
    ys = [last + index * PITCH for index in range(LONG)]
    xs = [(index - (SHORT - 1) / 2.0) * PITCH for index in range(SHORT)]
    left = [(-BODY_X / 2.0, y, (1.0, 0.0)) for y in reversed(ys)]
    end = [(x, -BODY_Y / 2.0, (0.0, 1.0)) for x in xs]
    right = [(BODY_X / 2.0, y, (-1.0, 0.0)) for y in ys]
    return left + end + right


def _slab(x, y, inward, deep, along, z0, z1):
    """A box from the outline at (x, y) `deep` into the body, `along` the edge."""
    ix, iy = inward
    sx, sy = (deep, along) if ix else (along, deep)
    return box(x + ix * deep / 2.0, y + iy * deep / 2.0, (z0 + z1) / 2.0, sx, sy, z1 - z0)


def _hole(x, y, inward):
    """The half hole, cut square, through the PCB and its top pad."""
    return _slab(x, y, inward, HOLE_D / 2.0, HOLE_D, -0.1, PCB_Z + PLATE + 0.1)


def _castellation(x, y, inward):
    """The pad underneath, the plated back of the half hole and the pad on the PCB's top."""
    ix, iy = inward
    back = HOLE_D / 2.0
    land = _slab(x, y, inward, PAD_DEEP, PAD_ALONG, 0.0, PAD_T)
    wall = _slab(x + ix * (back - PLATE), y + iy * (back - PLATE), inward, PLATE, HOLE_D, 0.0, PCB_Z)
    top = _slab(x, y, inward, TOP_PAD_DEEP, TOP_PAD_ALONG, PCB_Z, PCB_Z + PLATE) - _hole(x, y, inward)
    return fuse([land, wall, top])


def _parts():
    holes = _castellations()
    pcb = box(0, 0, PCB_Z / 2.0, BODY_X, BODY_Y, PCB_Z)
    for x, y, inward in holes:
        pcb -= _hole(x, y, inward)
    shield_y = -BODY_Y / 2.0 + SHIELD_FROM_END + SHIELD_Y / 2.0
    shield_z = BODY_Z - PCB_Z
    shield = box(0, shield_y, PCB_Z + shield_z / 2.0, SHIELD_X, SHIELD_Y, shield_z)
    children = [paint(pcb, "pcb", PCB), paint(shield, "shield", SHIELD)]
    anchors = []
    for lead, (x, y, inward) in enumerate(holes, start=1):
        ix, iy = inward
        children.append(paint(_castellation(x, y, inward), f"lead-{lead}", PLATING))
        at = (x + ix * PAD_DEEP / 2.0, y + iy * PAD_DEEP / 2.0, 0.0)
        anchors.append(glb.Anchor(lead, f"lead-{lead}", at, kind="pad"))
    ground = len(holes) + 1
    gx, gy = GROUND_AT
    children.append(paint(box(gx, gy, PAD_T / 2.0, GROUND, GROUND, PAD_T), f"lead-{ground}", PLATING))
    anchors.append(glb.Anchor(ground, f"lead-{ground}", (gx, gy, 0.0), kind="pad"))
    return children, anchors


def esp32_wroom_32e_shape():
    return bd.Compound(children=_parts()[0], label="esp32_wroom_32e")


def esp32_wroom_32e_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        esp32_wroom_32e_shape(),
        "esp32-wroom-32e",
        esp32_wroom_32e_anchors(),
        Path(sys.argv[1]),
    )
