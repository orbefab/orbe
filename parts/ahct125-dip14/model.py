# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""TI SN74AHCT125N, PDIP-14 (300 mil).

Part frame: the seating plane (the leads' shoulders) on z = 0, upright,
centred on the origin, the notch at -X. Seen from the top, lead 1 is the
-X end of the -Y row; leads count counter-clockwise, 1 to 7 along -Y
toward +X and 8 to 14 back along +Y (`cad.ic.dip`). Each leg is anchored at
its tip.

SCLS264R names the N package (table 4-1) but prints no outline for it, so
the body is TI's 300-mil N body as `hc595-dip16` draws it, 19.31 mm by
6.35 mm, which TI's N outline gives for both 14 and 16 leads (`# verify`).
The body's thickness and the standoff are estimates (`# verify`). Rows are
7.62 mm apart on a 2.54 mm pitch, and the legs run 3.3 mm below the seating
plane.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

DIP_BODY = (19.31, 6.35, 3.3)  # long, wide, thick  # verify, long and thick
DIP_STANDOFF = 0.381  # verify
DIP_BELOW = 3.3


def _parts():
    return ic.dip(14, DIP_BODY, DIP_STANDOFF, below=DIP_BELOW)


def ahct125_dip14_shape():
    return bd.Compound(children=_parts()[0], label="ahct125-dip14")


def ahct125_dip14_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ahct125_dip14_shape(), "ahct125-dip14", ahct125_dip14_anchors(), Path(sys.argv[1]))
