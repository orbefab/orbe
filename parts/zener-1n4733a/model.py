# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""1N4733A 5.1 V zener diode (DO-41), leads bent for a breadboard.

Part frame: the seating plane on z = 0, the body lying on it along X,
centred on the origin; the cathode band toward +X. The leads bend down at
x = ±5.08 (0.4") and run 8 below z = 0: the anode at -X is lead 1, the
cathode at +X lead 2.

From Vishay's DO-41 outline for the 1N4728A to 1N4761A series: body up to
4.1 long and Φ2.6, leads up to Φ0.86; drawn at the body's maxima and at a
0.8 lead, inside that maximum.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, tht
from cad.color import plastic

Z_LENGTH = 4.1
Z_DIA = 2.6
Z_LEAD_D = 0.8
Z_BAND = (0.6, 0.3)  # wide, in from the +X end
Z_BELOW = 8.0

_BODY = plastic("#C4622D")
_BAND = plastic("#1A1A1A")
_INK = plastic("#1A1A1A")


def zener_1n4733a_anchors():
    x = tht.AXIAL_PITCH / 2.0
    return [glb.Anchor(lead, f"lead-{lead}", (s * x, 0.0, -Z_BELOW)) for lead, s in ((1, -1), (2, 1))]


def zener_1n4733a_shape():
    children = tht.diode(Z_LENGTH, Z_DIA, Z_LEAD_D, Z_BAND, _BODY, _BAND, "1N4733A", 0.65, _INK, Z_BELOW)
    return bd.Compound(children=children, label="zener_1n4733a")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(zener_1n4733a_shape(), "zener-1n4733a", zener_1n4733a_anchors(), Path(sys.argv[1]))
