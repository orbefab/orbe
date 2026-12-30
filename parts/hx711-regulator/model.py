# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""SOT-23 S8550 (marked 2TY) stand-in regulator for the HX711 breakout board.

Part frame: on the board's top at z = 0, upright, centred on the origin, pin rows along X.
Leads 1 (IN) and 2 (OUT) sit on the -Y row (1 at -X), lead 3 (GND) centred on the +Y row.
Standard SOT-23 body dimensions (2.90 x 1.30 x 0.95 mm, span 2.37 mm, pitch 0.95 mm).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

SOT_BODY = (2.90, 1.30, 0.95)
SOT_STANDOFF = 0.055
SOT_SPAN = 2.37
SOT_LEAD = (0.40, 0.10)
SOT_LEADS = ((1, -0.475, -1), (2, 0.475, -1), (3, 0.0, 1))
TOP = SOT_STANDOFF + SOT_BODY[2]


def _parts():
    children, anchors = ic.gullwing(SOT_BODY, SOT_STANDOFF, SOT_SPAN, SOT_LEADS, SOT_LEAD, dot=False)
    children.append(ic.label(("2TY",), 0.0, 0.0, TOP, 1.8, 0.65))
    return children, anchors


def hx711_regulator_shape():
    return bd.Compound(children=_parts()[0], label="hx711_regulator")


def hx711_regulator_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hx711_regulator_shape(), "hx711-regulator", hx711_regulator_anchors(), Path(sys.argv[1]))
