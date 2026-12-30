# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Avia Semiconductor HX711 24-bit load cell ADC, SOP-16L package.

Part frame: standing on z = 0, centred on the origin, lead 1 (VSUP) at the -X end of the -Y row
and leads 1..16 counting counter-clockwise (`cad.ic.gullwing`). Each anchor is the middle of a
foot's underside. Dimensions from Avia Semiconductor HX711 V2.0, page 8: body 9.90 x 3.90 mm,
height 1.40 mm over 0.20 mm standoff, 6.00 mm across leads, 1.27 mm pitch, 0.42 mm lead width.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

BODY = (9.90, 3.90, 1.40)
STANDOFF = 0.20
TOP = STANDOFF + BODY[2]


def _parts():
    children, anchors = ic.gullwing(BODY, STANDOFF, 6.00, ic.dual_row(16, 1.27), (0.42, 0.20), dot=False)
    children += [ic.label(("HX711",), 0.3, 0.4, TOP, 5.4, 1.15), ic.dimple(-4.1, -1.2, TOP, 0.38)]
    return children, anchors


def hx711_shape():
    return bd.Compound(children=_parts()[0], label="hx711")


def hx711_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hx711_shape(), "hx711", hx711_anchors(), Path(sys.argv[1]))
