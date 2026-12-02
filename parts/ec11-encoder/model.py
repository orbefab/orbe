# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Alps EC11E vertical encoder with push switch (EC11E15244G1): the contacts and the shaft.

Part frame: the seating plane is z = 0, the shaft on +Z through the origin. Sizes follow the
Alps EC11E Series catalog (update 2510), Drawing No.2 and its mounting-hole drawing, viewed
from the shaft: leads A, C and B in a row at y = -7.5 mm, 2.5 mm apart, A at -X, each 3.5 mm
below the seating plane; a 6 mm shaft with a 4.5 mm flat over its top 10 mm, ending 20 mm
above the mounting face. The switch leads D and E, the body and the bushing belong to
`ec11-switch`, drawn in the same frame, so that clicking the body presses the switch.

The node `shaft` turns about the shaft axis with the encoder's angle. Its flat faces +X at
the zero detent.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import steel, tin
from cad.geom import box, cyl_z

PITCH = 2.5  # Drawing No.2 mounting holes: A, C, B 2.5 mm apart (5 mm across)
LEAD_Y = -7.5  # Drawing No.2 mounting holes: the A-C-B row 7.5 mm from the shaft
LEAD_BELOW = 3.5  # Drawing No.2: 3.5 mm below the seating plane
LEAD_W = 0.8  # verify, fits the 1 mm holes
LEAD_T = 0.3  # verify
BODY_H = 6.5  # verify, the seating plane to the mounting face; the drawing gives no figure
SHAFT_D = 6.0  # Drawing No.2: shaft 6 mm
SHAFT_TOP = BODY_H + 20.0  # Drawing No.2: (20) from the mounting face
FLAT = 4.5  # Drawing No.2: 4.5 across the flat
FLAT_LEN = 10.0  # Drawing No.2: flat 10 mm long

_SHAFT = steel("#C9CDD2")
_TIN = tin()

LEADS = {1: ("A", -PITCH), 2: ("C", 0.0), 3: ("B", PITCH)}


def _shaft():
    # The shaft rises from inside the bushing, so it starts below the mounting face.
    shaft = cyl_z(0, 0, BODY_H - 1.0, SHAFT_TOP, SHAFT_D / 2.0)
    # The flat leaves FLAT of the 6 mm across: cut x > FLAT - 3 over the top FLAT_LEN.
    edge = FLAT - SHAFT_D / 2.0
    shaft -= box(edge + 1.0, 0, SHAFT_TOP - FLAT_LEN / 2.0 + 0.5, 2.0, SHAFT_D + 1.0, FLAT_LEN + 1.0)
    return shaft


def _lead(x):
    # Straight from inside the body to 3.5 mm below the seating plane.
    return box(x, LEAD_Y, (1.0 - LEAD_BELOW) / 2.0, LEAD_W, LEAD_T, 1.0 + LEAD_BELOW)


def ec11_encoder_shape():
    children = [paint(_shaft(), "shaft", _SHAFT)]
    for name, x in LEADS.values():
        children.append(paint(_lead(x), f"lead-{name}", _TIN))
    return bd.Compound(children=children, label="ec11_encoder")


def ec11_encoder_anchors():
    return [glb.Anchor(lead, f"lead-{name}", (x, LEAD_Y, -LEAD_BELOW)) for lead, (name, x) in LEADS.items()]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ec11_encoder_shape(), "ec11-encoder", ec11_encoder_anchors(), Path(sys.argv[1]))
