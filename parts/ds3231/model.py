# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Maxim DS3231SN real-time clock, 300 mil SO-16.

Part frame: standing on z = 0, centred on the origin, lead 1 at the -X end of the -Y row and the
leads counting counter-clockwise (`cad.ic.gullwing`). Each anchor is the middle of a foot's
underside. The body is 10.3 x 7.5 mm, 2.35 high over its standoff, 10.3 across the leads, pitch
1.27, as JEDEC MS-013 AA has it.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

BODY = (10.3, 7.5, 2.35)
STANDOFF = 0.2
TOP = STANDOFF + BODY[2]


def _parts():
    children, anchors = ic.gullwing(BODY, STANDOFF, 10.3, ic.dual_row(16, 1.27), (0.42, 0.27), dot=False)
    children += [ic.label(("DS3231SN",), 0.3, 1.3, TOP, 6.8, 1.3), ic.dimple(-4.2, -2.7, TOP, 0.45)]
    return children, anchors


def ds3231_shape():
    return bd.Compound(children=_parts()[0], label="ds3231")


def ds3231_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ds3231_shape(), "ds3231", ds3231_anchors(), Path(sys.argv[1]))
