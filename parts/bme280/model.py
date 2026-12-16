# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Bosch Sensortec BME280 humidity, pressure and temperature sensor, 8-pad metal-lid LGA.

Part frame: on the board's top at z = 0, upright (metal lid toward +Z), centred
on the origin, matching the top view in BST-BME280-DS001-24 Figure 20. Seen from
the top, leads count clockwise (Figure 16 and Figure 20): 1 to 4 along the +Y row
from -X to +X, 5 to 8 along the -Y row from +X to -X. Lead 1 sits at the -X, +Y
corner, where the top view marks PIN1, and the vent hole sits toward +X.

From BST-BME280-DS001-24 section 7.5, Figure 20 (nominals, mm):
- outline 2.50 x 2.50, height 0.93, substrate 0.130
- metal lid 2.30 x 2.30, top edge radius 0.25
- vent hole diameter 0.30, centred 0.625 from the +X edge and 1.238 from the +Y edge
- eight 0.35 x 0.35 pads, 0.65 pitch along X, 1.95 between the rows across Y

Pad thickness (0.03) and vent bore depth (0.20) are not dimensioned in Figure 20.
The top edge radius is drawn as a 0.25 mm chamfer.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, nickel, plastic
from cad.geom import box, cyl_z, fuse

BODY = 2.50  # BST-BME280-DS001-24 Figure 20, body X and Y
HEIGHT = 0.93  # Figure 20, side view
SUBSTRATE_T = 0.130  # Figure 20, side view
LID = 2.30  # Figure 20, top view
LID_EDGE = 0.25  # Figure 20, side view R0.25
VENT_D = 0.30  # Figure 20
VENT_FROM_X_EDGE = 0.625  # Figure 20, from the +X edge
VENT_FROM_Y_EDGE = 1.238  # Figure 20, from the +Y edge
PAD_SIZE = 0.35  # Figure 20, bottom view
PAD_PITCH = 0.65  # Figure 20, bottom view
PAD_ROW = 1.95  # Figure 20, bottom view

# Not dimensioned in Figure 20.
PAD_T = 0.03
VENT_DEPTH = 0.20

_SUBSTRATE = plastic("#232528")
_LID = nickel("#C9CCD0")
_CAVITY = plastic("#121212")
_PAD = gold()


def _pads():
    """(lead, x, y) clockwise from the top view, matching Figure 16 and Figure 20."""
    y_row = PAD_ROW / 2.0
    out = []
    for k in range(4):
        out.append((k + 1, (k - 1.5) * PAD_PITCH, y_row))
    for k in range(4):
        out.append((5 + k, (1.5 - k) * PAD_PITCH, -y_row))
    return out


def _metal_lid():
    shoulder = HEIGHT - LID_EDGE
    wall = box(0, 0, (SUBSTRATE_T + shoulder) / 2.0, LID, LID, shoulder - SUBSTRATE_T)
    crown = bd.loft(
        [
            bd.Plane.XY.offset(shoulder) * bd.Rectangle(LID, LID),
            bd.Plane.XY.offset(HEIGHT) * bd.Rectangle(LID - 2 * LID_EDGE, LID - 2 * LID_EDGE),
        ]
    )
    vent_x = BODY / 2.0 - VENT_FROM_X_EDGE
    vent_y = BODY / 2.0 - VENT_FROM_Y_EDGE
    vent_cut = cyl_z(vent_x, vent_y, HEIGHT - VENT_DEPTH, HEIGHT + 0.05, VENT_D / 2.0)
    lid = fuse([wall, crown]) - vent_cut
    cavity = cyl_z(vent_x, vent_y, HEIGHT - VENT_DEPTH - 0.02, HEIGHT - VENT_DEPTH + 0.02, VENT_D / 2.0 - 0.01)
    return paint(lid, "lid", _LID), paint(cavity, "vent", _CAVITY)


def _parts():
    sub_h = SUBSTRATE_T - PAD_T
    substrate = paint(box(0, 0, PAD_T + sub_h / 2.0, BODY, BODY, sub_h), "body", _SUBSTRATE)
    lid, cavity = _metal_lid()
    children = [substrate, lid, cavity]
    anchors = []
    for lead, x, y in _pads():
        children.append(paint(box(x, y, PAD_T / 2.0, PAD_SIZE, PAD_SIZE, PAD_T), f"lead-{lead}", _PAD))
        anchors.append(glb.Anchor(lead, f"lead-{lead}", (x, y, 0.0), kind="pad"))
    return children, anchors


def bme280_shape():
    return bd.Compound(children=_parts()[0], label="bme280")


def bme280_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(bme280_shape(), "bme280", bme280_anchors(), Path(sys.argv[1]))
