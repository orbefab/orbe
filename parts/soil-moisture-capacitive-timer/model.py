# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The TLC555 in SOIC-8 on a capacitive soil moisture sensor, marked TLC555C as on the photos.

Part frame: standing on z = 0, centred on the origin, lead 1 at the -X end of the -Y row and the
leads counting counter-clockwise (`cad.ic.gullwing`). Each anchor is the middle of a foot's
underside. TI's D (R-PDSO-G8) outline gives the body, 4.81 to 5.00 long, 3.81 to 3.98 wide and
1.75 high at most, 5.80 to 6.19 across the leads, pitch 1.27, leads 0.33 to 0.51 wide.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

BODY = (4.9, 3.9, 1.5)
STANDOFF = 0.15
TOP = STANDOFF + BODY[2]


def _parts():
    children, anchors = ic.gullwing(BODY, STANDOFF, 6.0, ic.dual_row(8, 1.27), (0.42, 0.2), dot=False)
    children += [ic.label(("TLC555C",), 0.0, 0.4, TOP, 4.0, 1.0), ic.dimple(-1.8, -1.3, TOP, 0.3)]
    return children, anchors


def soil_moisture_capacitive_timer_shape():
    return bd.Compound(children=_parts()[0], label="soil_moisture_capacitive_timer")


def soil_moisture_capacitive_timer_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        soil_moisture_capacitive_timer_shape(),
        "soil-moisture-capacitive-timer",
        soil_moisture_capacitive_timer_anchors(),
        Path(sys.argv[1]),
    )
