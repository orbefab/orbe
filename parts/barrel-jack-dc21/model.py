# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""2.1 mm DC barrel jack, through-hole: the Uno's power jack.

Part frame: the jack's underside (the seating plane) on z = 0, centred on
the origin in X and Y, the plug's opening on the -X face. Leads are
numbered as on the Same Sky PJ-102AH drawing, page 2: 1 at the back is the
centre pin, 2 in front of it the sleeve, and 3 at the -Y side the sleeve's
switch. Each leg is anchored at its tip, 3.0 below the seat.

The body, 14.4 × 9.0 × 11.0, the 6.5 opening, 9.5 deep, and its 2.0 pin are
that drawing's too. The front 3.5 is square, and behind it the body is round over the plug's
axis, the drawing's back view.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box

BODY = (14.4, 9.0, 11.0)  # long, wide, tall
OPENING = (6.5, 9.5, 6.5)  # diameter, deep, axis height  # verify, axis height
PIN = 2.0
FRONT = -6.955  # 13.70 in front of lead 1
COLLAR = 3.5  # the square front
LEGS = {1: (6.745, 0.509), 2: (0.751, 0.509), 3: (3.748, -4.495)}  # lead: x, y
LEG = (0.6, 2.4)  # thick, wide (blades across X)  # verify
BELOW = 3.0

_BLACK = plastic("#1A1A1A")
_TIN = tin()


def _along_x(x, y, z, r, length):
    return bd.Pos(x, y, z) * bd.Rot(0, 90, 0) * bd.Cylinder(r, length)


def barrel_jack_dc21_shape():
    length, width, height = BODY
    diameter, deep, axis_z = OPENING
    x0 = FRONT
    behind = x0 + (COLLAR + length) / 2.0
    body = (
        box(x0 + COLLAR / 2.0, 0, height / 2.0, COLLAR, width, height)
        + box(behind, 0, axis_z / 2.0, length - COLLAR, width, axis_z)
        + _along_x(behind, 0, axis_z, height - axis_z, length - COLLAR)
    ) - _along_x(x0 + deep / 2.0 - 0.05, 0, axis_z, diameter / 2.0, deep + 0.1)
    pin = _along_x(x0 + deep / 2.0 + 1.0, 0, axis_z, PIN / 2.0, deep - 2.0)
    children = [paint(body, "body", _BLACK), paint(pin, "pin", _TIN)]
    thick, wide = LEG
    for lead, (x, y) in LEGS.items():
        children.append(paint(box(x, y, -BELOW / 2.0, thick, wide, BELOW), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="barrel_jack")


def barrel_jack_dc21_anchors():
    return [glb.Anchor(n, f"lead-{n}", (x, y, -BELOW)) for n, (x, y) in LEGS.items()]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        barrel_jack_dc21_shape(),
        "barrel-jack-dc21",
        barrel_jack_dc21_anchors(),
        Path(sys.argv[1]),
    )
