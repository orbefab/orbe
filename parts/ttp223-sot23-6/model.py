# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""TTP223-BA6 touch detector in SOT-23-6.

Part frame: on the board's top at z = 0, upright, centred on the origin, the pin rows along X.
Leads 1 (Q), 2 (VSS) and 3 (I) sit on the -Y row from -X, and 4 (AHLB), 5 (VDD) and 6 (TOG) on the
+Y row from +X, as the TTP223-BA6 sheet's package drawing on page 2 numbers them. The dot marks
lead 1. Leads 7 (READY), 8 (FINGER) and 9 (LEVEL) are points inside the simulated chip, and their
anchors lie hidden in its body. Sizes are the usual SOT-23-6 ones (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic, paint
from cad.geom import box

BODY = (2.90, 1.60, 1.10)  # verify
STANDOFF, SPAN, PITCH = 0.08, 2.80, 0.95  # verify
LEAD = (0.40, 0.13)  # verify
INSIDE = ((7, "ready", -0.6), (8, "finger", 0.0), (9, "level", 0.6))


def _parts():
    children, anchors = ic.gullwing(BODY, STANDOFF, SPAN, ic.dual_row(6, PITCH), LEAD)
    children.append(ic.label(("223B",), 0, 0, STANDOFF + BODY[2], 2.0, 0.9))
    for lead, name, x in INSIDE:
        children.append(paint(box(x, 0, 0.5, 0.2, 0.2, 0.2), name, ic.TIN))
        anchors.append(glb.Anchor(lead, name, (x, 0.0, 0.6), axis=(0.0, 0.0, 1.0), kind="pad"))
    return children, anchors


def ttp223_sot23_6_shape():
    return bd.Compound(children=_parts()[0], label="ttp223_sot23_6")


def ttp223_sot23_6_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ttp223_sot23_6_shape(), "ttp223-sot23-6", ttp223_sot23_6_anchors(), Path(sys.argv[1]))
