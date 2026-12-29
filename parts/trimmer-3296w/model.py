# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""3/8 inch square multi-turn trimmer, top adjust, pins in a row (Bourns 3296W).

Part frame: standing on z = 0, centred on the origin, its long side along X. The brass screw is
on top at the -X end. Seen with the screw on the left, pin 1 is at -X, the wiper, pin 2, in the
middle and pin 3 at +X, each 2.54 from the next. Each anchor is a pin's tip.

From Bourns' 3296 sheet: body 9.53 long, 4.83 wide and 10.03 tall, screw 2.19 across and 1.52
above the top, pins 0.51 round. The pins' row and the screw's place across the body are scaled
off the drawing (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic, paint, tht
from cad.color import metal, plastic, tin
from cad.geom import box, chamfer_box, cyl_z

BODY = (9.53, 4.83, 10.03)
SCREW = (2.19, 1.52)  # across, above the top
SCREW_AT = (-3.5, 1.1)  # verify
PIN = (0.51, 3.2)  # across, below z = 0  # verify
PITCH, PIN_Y = 2.54, 0.0  # verify

_BLUE = plastic("#1F6FC4")
_BRASS = metal("#C79A45")
_TIN = tin()


def trimmer_3296w_anchors():
    return [glb.Anchor(n, f"pin-{n}", ((n - 2) * PITCH, PIN_Y, -PIN[1])) for n in (1, 2, 3)]


def trimmer_3296w_shape():
    long, wide, tall = BODY
    across, proud = SCREW
    x, y = SCREW_AT
    screw = cyl_z(x, y, tall - 0.1, tall + proud, across / 2.0)
    screw -= box(x, y, tall + proud, across + 0.4, 0.5, 1.2)
    children = [
        paint(chamfer_box(0, 0, tall / 2.0, long, wide, tall, 0.2), "body", _BLUE),
        paint(screw, "screw", _BRASS),
        ic.label(("W104",), 1.3, -0.4, tall, 5.0, 1.8),
    ]
    children += [
        paint(tht.round_lead((n - 2) * PITCH, PIN_Y, -PIN[1], 0.0, PIN[0]), f"pin-{n}", _TIN) for n in (1, 2, 3)
    ]
    return bd.Compound(children=children, label="trimmer_3296w")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(trimmer_3296w_shape(), "trimmer-3296w", trimmer_3296w_anchors(), Path(sys.argv[1]))
