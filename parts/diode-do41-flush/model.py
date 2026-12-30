# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""1N4007 rectifier diode (DO-41), leads trimmed flush for a 1.6 mm board.

Part frame: the seating plane on z = 0, the body lying on it along X,
centred on the origin; the cathode band toward +X. The leads bend down at
x = ±5.08 (0.4") and stop 1.6 below z = 0, the thickness of the board they
pass through. The anode at -X is lead 1, the cathode at +X lead 2.

From the DO-41 outline (Diodes Inc. and onsemi 1N4001 to 1N4007 datasheets):
body up to 5.2 long and Φ2.7, leads up to Φ0.86; drawn at those maxima.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, tht
from cad.color import plastic

D_LENGTH = 5.2
D_DIA = 2.7
D_LEAD_D = 0.8
D_BAND = (0.8, 0.4)  # wide, in from the +X end  # verify
D_BELOW = 1.6

_BODY = plastic("#1A1A1A")
_BAND = plastic("#C9CCD1")
_INK = plastic("#C9CCD1")


def diode_do41_flush_anchors():
    x = tht.AXIAL_PITCH / 2.0
    return [glb.Anchor(lead, f"lead-{lead}", (s * x, 0.0, -D_BELOW)) for lead, s in ((1, -1), (2, 1))]


def diode_do41_flush_shape():
    children = tht.diode(D_LENGTH, D_DIA, D_LEAD_D, D_BAND, _BODY, _BAND, "1N4007", 0.8, _INK, D_BELOW)
    return bd.Compound(children=children, label="diode_do41_flush")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(diode_do41_flush_shape(), "diode-do41-flush", diode_do41_flush_anchors(), Path(sys.argv[1]))
